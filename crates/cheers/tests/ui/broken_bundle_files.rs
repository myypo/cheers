use cheers::components::{CssBundle, JsBundle};

const CSS: CssBundle = cheers::include_css!("fixtures/syntax_error.css");
const JS: JsBundle = cheers::include_js_bundle!("fixtures/syntax_error.js");
const MISSING: CssBundle = cheers::include_css!("fixtures/missing.css");

fn main() {}
