use cheers::components::CssBundle;

#[macro_use]
#[path = "fixtures/themes.rs"]
mod themes;

const PASSED: CssBundle = theme_file!("fixtures/dark.css");
const OTHER_FILE: CssBundle = theme!("dark");
const NO_FILE: CssBundle = theme!("light");

fn main() {}
