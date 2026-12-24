import { diagnose } from "./diagnose";

function attrSelector(name: string, value: string): string {
  return (
    "[" +
    name +
    '="' +
    String(value || "")
      .replace(/\\/g, "\\\\")
      .replace(/"/g, '\\"') +
    '"]'
  );
}

/** Replaces the fallback of the `@async` block `key` in `root` with its streamed content. */
export function ssrStream(key: string, root: ParentNode = document): void {
  const template = root.querySelector(attrSelector("data-ssr", key + "-t"));
  const target = root.querySelector(attrSelector("data-ssr", key));
  const script = root.querySelector(attrSelector("data-ssr", key + "-s"));

  if (!(template instanceof HTMLTemplateElement) || !target) {
    console.warn("Cheers async stream target missing", key);
    diagnose({ kind: "async_stream_target_missing", key });
    return;
  }

  target.replaceWith(template.content);
  template.remove();
  if (script) script.remove();
}

declare global {
  interface Window {
    __ssrStream: typeof ssrStream;
  }
}

window.__ssrStream = ssrStream;
