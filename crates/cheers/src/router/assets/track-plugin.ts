import { action } from "@engine";
import type { ActionContext } from "@engine/types";

type TrackConfig = {
  endpoint: string;
  service?: string;
  release?: string;
};

/** Defined by the router in front of this bundle. */
declare const __cheersTrackConfig: TrackConfig;

type TrackContext = {
  view_id: string;
  pathname: string;
  search?: string;
  hash?: string;
};

type PageViewItem = {
  kind: "page_view";
  timestamp_ms: number;
  context: TrackContext;
  referrer?: string;
  navigation_type?: NavigationTimingType;
  status?: number;
};

type AnalyticsItem = {
  kind: "analytics";
  timestamp_ms: number;
  props: unknown;
  context: TrackContext;
};

type ExceptionItem = {
  kind: "exception";
  timestamp_ms: number;
  message: string;
  stack?: string;
  context: TrackContext;
};

type TrackItem = PageViewItem | AnalyticsItem | ExceptionItem;

type NormalizedError = {
  message: string;
  stack?: string;
};

let pageViewSent = false;

function randomHex(bytes: number): string {
  const values = new Uint8Array(bytes);
  crypto.getRandomValues(values);
  return Array.from(values, (value) =>
    value.toString(16).padStart(2, "0"),
  ).join("");
}

const VIEW_ID = randomHex(16);

function context(): TrackContext {
  return {
    view_id: VIEW_ID,
    pathname: window.location.pathname,
    ...(window.location.search ? { search: window.location.search } : {}),
    ...(window.location.hash ? { hash: window.location.hash } : {}),
  };
}

const FLUSH_DELAY_MS = 500;
const MAX_RETRY_DELAY_MS = 60_000;
const MAX_RETRY_AFTER_MS = 3_600_000;
const MAX_ATTEMPTS = 10;
const MAX_PENDING_ITEMS = 1_000;
const MAX_BATCH_BYTES = 30_000;
const MAX_ENVELOPE_BYTES = 2_000;
// Browsers refuse a `keepalive` request once those the page has in flight, the app's own included,
// carry over 64 KiB together.
const MAX_KEEPALIVE_BYTES = 30_000;
const MAX_KEEPALIVE_BYTES_ON_LEAVE = 60_000;

type SerializedItem = { json: string; bytes: number };

type Batch = { items: SerializedItem[]; attempts: number; failed: boolean };

/** Sends one batch at a time. */
type Lane = {
  next: () => Batch | undefined;
  /** Failed sends since the last success. */
  failures: number;
  sending: boolean;
  timer?: number;
};

const encoder = new TextEncoder();
const queue: SerializedItem[] = [];
const splits: Batch[] = [];
const retries: Batch[] = [];
let pendingItems = 0;
let keepaliveBytesInFlight = 0;
let pausedUntil = 0;

// Batches that failed wait in a lane of their own, so one the endpoint keeps failing on does not
// hold back the others.
const freshLane: Lane = {
  next: () => splits.shift() ?? batchFromQueue(),
  failures: 0,
  sending: false,
};
const retryLane: Lane = {
  next: () => retries.shift(),
  failures: 0,
  sending: false,
};

function enqueue(item: TrackItem): void {
  if (pendingItems >= MAX_PENDING_ITEMS) return;

  const json = JSON.stringify(item);
  queue.push({ json, bytes: encoder.encode(json).length });
  pendingItems += 1;
  schedule(freshLane, FLUSH_DELAY_MS);
}

function batchFromQueue(): Batch | undefined {
  if (queue.length === 0) return undefined;

  let bytes = MAX_ENVELOPE_BYTES;
  let count = 0;
  for (const item of queue) {
    bytes += item.bytes + 1;
    if (count > 0 && bytes > MAX_BATCH_BYTES) break;
    count += 1;
  }
  return { items: queue.splice(0, count), attempts: 0, failed: false };
}

function backoff(failures: number): number {
  return Math.min(FLUSH_DELAY_MS * 2 ** failures, MAX_RETRY_DELAY_MS);
}

function pauseLeft(): number {
  return Math.max(pausedUntil - performance.now(), 0);
}

function schedule(lane: Lane, delay: number): void {
  if (lane.sending) return;
  lane.timer ??= window.setTimeout(
    () => void sendNext(lane),
    Math.max(delay, pauseLeft()),
  );
}

async function sendNext(lane: Lane): Promise<void> {
  if (lane.sending) return;
  window.clearTimeout(lane.timer);
  lane.timer = undefined;
  if (pauseLeft() > 0) {
    schedule(lane, 0);
    return;
  }
  const batch = lane.next();
  if (!batch) return;

  lane.sending = true;
  const response = await post(batch.items, MAX_KEEPALIVE_BYTES);
  lane.sending = false;

  if (shouldRetry(response)) {
    // Without an answer the network is at fault, not the batch.
    if (response) batch.attempts += 1;
    if (lane === retryLane) {
      retryLane.failures += 1;
    } else {
      schedule(freshLane, backoff(freshLane.failures));
      freshLane.failures += 1;
    }
  }
  settle(batch, response);
}

/** Sends everything at once, as the page may not get to run again. */
function flushAll(): void {
  for (const lane of [freshLane, retryLane]) {
    for (let batch = lane.next(); batch; batch = lane.next()) {
      void flush(batch);
    }
  }
}

async function flush(batch: Batch): Promise<void> {
  settle(batch, await post(batch.items, MAX_KEEPALIVE_BYTES_ON_LEAVE));
}

function shouldRetry(response: Response | undefined): boolean {
  return (
    !response ||
    response.status >= 500 ||
    [408, 425, 429].includes(response.status)
  );
}

function settle(batch: Batch, response: Response | undefined): void {
  if (shouldRetry(response)) {
    pausedUntil = Math.max(
      pausedUntil,
      performance.now() + retryAfter(response),
    );
    if (batch.attempts < MAX_ATTEMPTS) {
      batch.failed = true;
      retries.push(batch);
    } else {
      pendingItems -= batch.items.length;
    }
    schedule(retryLane, backoff(retryLane.failures));
    return;
  }

  // One item the endpoint cannot take has it reject the whole batch.
  if (
    response &&
    [400, 413, 422].includes(response.status) &&
    batch.items.length > 1
  ) {
    const middle = Math.ceil(batch.items.length / 2);
    splits.push(
      { ...batch, items: batch.items.slice(0, middle), failed: false },
      { ...batch, items: batch.items.slice(middle), failed: false },
    );
  } else {
    pendingItems -= batch.items.length;
  }

  freshLane.failures = 0;
  void sendNext(freshLane);
  if (batch.failed) {
    retryLane.failures = 0;
    void sendNext(retryLane);
  }
}

function retryAfter(response: Response | undefined): number {
  const value = response?.headers.get("retry-after");
  if (!value) return 0;
  const seconds = Number(value);
  const delay = Number.isNaN(seconds)
    ? Date.parse(value) - Date.now()
    : seconds * 1_000;
  return delay > 0 ? Math.min(delay, MAX_RETRY_AFTER_MS) : 0;
}

/** Resolves to `undefined` when the endpoint could not be reached. */
async function post(
  items: SerializedItem[],
  maxKeepaliveBytes: number,
): Promise<Response | undefined> {
  const envelope = JSON.stringify({
    service: __cheersTrackConfig.service,
    release: __cheersTrackConfig.release,
    sent_at_ms: Date.now(),
  });
  const body = encoder.encode(
    `${envelope.slice(0, -1)},"items":[${items.map((item) => item.json).join(",")}]}`,
  );
  const request = (keepalive: boolean) =>
    fetch(__cheersTrackConfig.endpoint, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body,
      keepalive,
    });

  // Without `keepalive`, leaving the page cancels the request.
  if (keepaliveBytesInFlight + body.length <= maxKeepaliveBytes) {
    keepaliveBytesInFlight += body.length;
    try {
      return await request(true);
    } catch {
      // The app's own requests may have used up the quota, which a plain request is free of.
    } finally {
      keepaliveBytesInFlight -= body.length;
    }
  }
  return request(false).catch(() => undefined);
}

function getNav(): PerformanceNavigationTiming | null {
  const entry = performance.getEntriesByType("navigation")[0];
  return entry instanceof PerformanceNavigationTiming ? entry : null;
}

function pageStatus(): number | undefined {
  const content = document.querySelector<HTMLMetaElement>(
    'meta[name="cheers-status"]',
  )?.content;
  if (content === undefined) return undefined;
  const status = Number(content);
  return Number.isInteger(status) ? status : undefined;
}

function trackPageView(): void {
  if (pageViewSent) {
    return;
  }
  pageViewSent = true;

  const nav = getNav();
  const status = pageStatus();

  enqueue({
    kind: "page_view",
    timestamp_ms: Date.now(),
    context: context(),
    referrer: document.referrer,
    ...(nav?.type ? { navigation_type: nav.type } : {}),
    ...(status !== undefined ? { status } : {}),
  });
}

function normalizeError(reason: unknown): NormalizedError {
  if (reason === undefined) {
    return {
      message: "undefined",
    };
  }
  if (reason === null) {
    return {
      message: "null",
    };
  }

  if (reason instanceof Error) {
    return {
      message: reason.message || String(reason),
      ...(reason.stack ? { stack: reason.stack } : {}),
    };
  }

  if (typeof reason === "string") {
    return {
      message: reason,
    };
  }

  try {
    const message = JSON.stringify(reason);
    if (typeof message === "string") {
      return {
        message,
      };
    }

    return {
      message: String(reason),
    };
  } catch {
    return {
      message: String(reason),
    };
  }
}

function trackException(message: string, stack?: string): void {
  enqueue({
    kind: "exception",
    timestamp_ms: Date.now(),
    message,
    stack,
    context: context(),
  });
}

action({
  name: "track",
  apply(_: ActionContext, props: unknown = {}): void {
    enqueue({
      kind: "analytics",
      timestamp_ms: Date.now(),
      props,
      context: context(),
    });
  },
});

window.addEventListener("error", (event) => {
  const error = normalizeError(event.error ?? event.message ?? "Unknown error");
  trackException(error.message, error.stack);
});

window.addEventListener("unhandledrejection", (event) => {
  const error = normalizeError(event.reason);
  trackException(error.message, error.stack);
});

window.addEventListener("pagehide", flushAll);
document.addEventListener("visibilitychange", () => {
  if (document.visibilityState === "hidden" && pauseLeft() === 0) {
    flushAll();
  }
});
window.addEventListener("online", () => {
  for (const lane of [freshLane, retryLane]) {
    lane.failures = 0;
    void sendNext(lane);
  }
});

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", trackPageView, {
    once: true,
  });
} else {
  trackPageView();
}
