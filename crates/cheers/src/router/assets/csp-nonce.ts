/** Datastar compiles expressions without `eval` when it finds the page's nonce here as it loads. */
const nonce = (document.currentScript as HTMLScriptElement | null)?.nonce;
if (nonce) document.documentElement.dataset.nonce = nonce;

export {};
