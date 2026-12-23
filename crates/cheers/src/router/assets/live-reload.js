/** The elements whose `attribute` is `url` with any version. */
function assetElements(selector, attribute, url) {
  return Array.from(document.querySelectorAll(selector)).filter(
    (element) => element.getAttribute(attribute).split("?")[0] === url,
  );
}

/** Swaps the stylesheet once the new one has loaded, so the page keeps its state and styles. */
function updateStylesheet(url, versionedUrl) {
  const links = assetElements('link[rel~="stylesheet"][href]', "href", url);
  const last = links.at(-1);
  if (!last || last.getAttribute("href") === versionedUrl) return;

  const next = last.cloneNode();
  next.setAttribute("href", versionedUrl);
  next.onload = () => {
    for (const link of links) link.remove();
  };
  next.onerror = async () => {
    next.remove();
    const response = await fetch(versionedUrl, { cache: "no-store" });
    console.error(
      `Cheers could not reload ${url}:`,
      response.ok ? "the stylesheet did not load" : await response.text(),
    );
  };
  last.after(next);
}

/** Whether the page has to be reloaded to run the new version of the script. */
function isOutdatedScript(url, versionedUrl) {
  const scripts = assetElements("script[src]", "src", url);
  // A page rendered once keeps its old URLs, so reloading it again would never end.
  const key = `cheers-live-reload:${url}`;
  if (scripts.every((it) => it.getAttribute("src") === versionedUrl)) {
    sessionStorage.removeItem(key);
    return false;
  }
  if (sessionStorage.getItem(key) === versionedUrl) return false;
  sessionStorage.setItem(key, versionedUrl);
  return true;
}

function updateAssets(versions) {
  const assets = Object.entries(versions).map(([url, version]) => [
    url,
    `${url}?v=${version}`,
  ]);
  const outdated = assets.filter((asset) => isOutdatedScript(...asset));
  if (outdated.length) {
    console.log("Cheers script changed, reloading page...");
    window.location.reload();
    return;
  }
  for (const asset of assets) updateStylesheet(...asset);
}

/** Updates assets itself and passes every other message to `onMessage`. */
// biome-ignore lint/correctness/noUnusedVariables: called by the scripts in `components.rs`
function connectLiveReload(name, onReconnect, onMessage) {
  let attempts = 0;
  let reconnectTimer = null;

  function connect() {
    const url = new URL("/cheers/live-reload", window.location.href);
    url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
    const socket = new WebSocket(url.href);

    socket.onopen = () => {
      if (attempts !== 0) onReconnect();
      console.log(`${name} connected`);
      attempts = 0;
    };

    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (message.kind === "assets") {
        updateAssets(message.versions);
      } else {
        onMessage(message);
      }
    };

    socket.onclose = () => {
      const delay = Math.min(50 * 1.25 ** attempts, 1000);
      attempts++;
      reconnectTimer = setTimeout(() => {
        reconnectTimer = null;
        connect();
      }, delay);
    };

    socket.onerror = (error) => {
      console.error(`${name} WebSocket error:`, error);

      if (reconnectTimer === null) {
        socket.close();
      }
    };
  }

  connect();
}
