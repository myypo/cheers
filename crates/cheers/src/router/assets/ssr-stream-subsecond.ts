import { createHTML } from "@engine/csp";
import { ssrStream } from "./ssr-stream";

/**
 * Parses a page and does what its inline stream scripts would, which don't run in a parsed
 * document.
 */
function parseDocument(html: string): Document {
  const root = new DOMParser().parseFromString(createHTML(html), "text/html");
  for (const template of root.querySelectorAll("template[data-ssr$='-t']")) {
    ssrStream((template.getAttribute("data-ssr") ?? "").slice(0, -2), root);
  }
  return root;
}

declare global {
  interface Window {
    __cheersParseDocument: typeof parseDocument;
  }
}

window.__cheersParseDocument = parseDocument;
