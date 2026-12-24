#[cfg(debug_assertions)]
pub use asset_macros::{
    include_checked_css as include_css_source, include_checked_js as include_js_source,
};
#[cfg(not(debug_assertions))]
pub use asset_macros::{
    include_minified_css as include_css_source, include_minified_js as include_js_source,
};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AssetSourceLocation {
    pub manifest_dir: &'static str,
    pub file: &'static str,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum BundleKind {
    Css,
    Js,
}

/// A stylesheet or script of the app, minified in release builds.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Bundle {
    pub location: AssetSourceLocation,
    pub kind: BundleKind,
    pub file: &'static str,
    pub contents: &'static str,
}

inventory::collect!(Bundle);

#[derive(Debug)]
pub struct SvgSpriteRegistration {
    pub location: AssetSourceLocation,
    pub sprite: fn() -> String,
}

inventory::collect!(SvgSpriteRegistration);
