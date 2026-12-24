import { ssrStream } from "./ssr-stream";

/** Does what the inline stream scripts would, which don't run in a parsed document. */
function settleSsrStreams(root: ParentNode): void {
  for (const template of root.querySelectorAll("template[data-ssr$='-t']")) {
    ssrStream((template.getAttribute("data-ssr") ?? "").slice(0, -2), root);
  }
}

declare global {
  interface Window {
    __cheersSettleSsrStreams: typeof settleSsrStreams;
  }
}

window.__cheersSettleSsrStreams = settleSsrStreams;
