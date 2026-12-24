#[cfg(test)]
mod bundle;

#[cfg(feature = "subsecond")]
use std::collections::HashMap;
#[cfg(debug_assertions)]
use std::path::{Path, PathBuf};
#[cfg(feature = "subsecond")]
use std::sync::{Mutex, PoisonError};
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    sync::OnceLock,
};

use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, HeaderValue, header},
    routing::{MethodRouter, get},
};
#[cfg(debug_assertions)]
use axum::{http::StatusCode, response::IntoResponse};

#[cfg(debug_assertions)]
use crate::__internal::assets::AssetSourceLocation;
use crate::{
    __internal::assets::{Bundle, BundleKind, SvgSpriteRegistration},
    router::{Error, compression},
    track::TrackConfig,
};

fn assets_headers(content_type: &'static str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));

    if cfg!(debug_assertions) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    } else {
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("public, max-age=31536000, immutable"),
        );
    }

    headers
}

/// Serves an asset whose contents are fixed once the router is built.
fn fixed_asset<S>(
    content_type: &'static str,
    contents: impl Into<Bytes>,
) -> Result<MethodRouter<S>, Error>
where
    S: Clone + Send + Sync + 'static,
{
    let headers = assets_headers(content_type);
    let contents = contents.into();
    if cfg!(debug_assertions) {
        return Ok(get(async move || (headers, contents)));
    }
    compression::precompressed(headers, contents)
        .map_err(|e| Error::Bundling(format!("compress asset: {e}")))
}

/// The runtime, bundled by the test in `bundle`.
fn runtime_script(track: Option<&TrackConfig>) -> Result<Bytes, Error> {
    let Some(track) = track else {
        let bundle = if cfg!(debug_assertions) {
            include_str!("runtime/debug.js")
        } else {
            include_str!("runtime/release.js")
        };
        return Ok(Bytes::from_static(bundle.as_bytes()));
    };
    let bundle = if cfg!(debug_assertions) {
        include_str!("runtime/debug-track.js")
    } else {
        include_str!("runtime/release-track.js")
    };
    let config = track
        .javascript_source()
        .map_err(|e| Error::Bundling(format!("serialize track config: {e}")))?;
    Ok(format!("const __cheersTrackConfig={config};{bundle}").into())
}

fn content_type(kind: BundleKind) -> &'static str {
    match kind {
        BundleKind::Css => "text/css",
        BundleKind::Js => "text/javascript",
    }
}

pub fn assets_router<S>(track: Option<&TrackConfig>) -> Result<Router<S>, Error>
where
    S: Clone + Send + Sync + 'static,
{
    #[cfg(not(debug_assertions))]
    let sprite_sheet = SVG_SPRITE_BUNDLER.bundle()?;

    let runtime = runtime_script(track)?;
    let js_path = make_js_path(&runtime);
    set_static_path(&JS_PATH, &js_path, "JS_PATH")?;

    let mut router = Router::new().route(&js_path, fixed_asset("text/javascript", runtime)?);

    for (path, bundle) in bundles() {
        #[cfg(debug_assertions)]
        let handler = get(async move || match read_bundle(&bundle) {
            Ok(contents) => {
                let headers = assets_headers(content_type(bundle.kind));
                (StatusCode::OK, headers, contents).into_response()
            }
            Err(e) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "text/plain")],
                e,
            )
                .into_response(),
        });
        #[cfg(not(debug_assertions))]
        let handler = fixed_asset(content_type(bundle.kind), bundle.contents)?;

        router = router.route(&path, handler);
    }

    #[cfg(debug_assertions)]
    if SVG_SPRITE_BUNDLER.has_registrations() {
        let svg_handler = || async move {
            match SVG_SPRITE_BUNDLER.bundle() {
                Ok(Some(sprite_sheet)) => {
                    let headers = assets_headers("image/svg+xml");
                    (StatusCode::OK, headers, sprite_sheet).into_response()
                }
                Ok(None) => (
                    StatusCode::NOT_FOUND,
                    [(header::CONTENT_TYPE, "text/plain")],
                    "SVG sprite sheet is not registered".to_owned(),
                )
                    .into_response(),
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, "text/plain")],
                    format!("Error bundling SVG sprite sheet in dev mode: {e}"),
                )
                    .into_response(),
            }
        };

        router = router.route(svg_sprite_path(), get(svg_handler));
    }

    #[cfg(not(debug_assertions))]
    if let Some(sprite_sheet) = sprite_sheet {
        router = router.route(
            svg_sprite_path(),
            fixed_asset("image/svg+xml", sprite_sheet)?,
        );
    }

    Ok(router)
}

/// An application asset that debug builds serve from its file.
#[cfg(debug_assertions)]
pub(super) struct AssetFile {
    /// Where the asset is served, without its version.
    pub(super) url: String,
    location: AssetSourceLocation,
    file: &'static str,
}

#[cfg(debug_assertions)]
impl AssetFile {
    pub(super) fn metadata(&self) -> std::io::Result<std::fs::Metadata> {
        registered_asset_file_path(self.location, self.file).metadata()
    }

    pub(super) fn version(&self) -> Option<String> {
        asset_version(self.location, self.file)
    }
}

#[cfg(debug_assertions)]
pub(super) fn asset_files() -> Vec<AssetFile> {
    bundles()
        .into_iter()
        .map(|(path, bundle)| AssetFile {
            url: public_asset_url(&path),
            location: bundle.location,
            file: bundle.file,
        })
        .collect()
}

/// Identifies the current contents of an asset, or `None` if it cannot be read.
#[cfg(debug_assertions)]
fn asset_version(location: AssetSourceLocation, file: &str) -> Option<String> {
    let contents = std::fs::read(registered_asset_file_path(location, file)).ok()?;
    let mut hasher = DefaultHasher::new();
    contents.hash(&mut hasher);

    use base64::Engine;
    Some(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes()))
}

static JS_PATH: OnceLock<String> = OnceLock::new();
static SVG_SPRITE_PATH: OnceLock<String> = OnceLock::new();

fn set_static_path(slot: &OnceLock<String>, path: &str, label: &str) -> Result<(), Error> {
    if let Some(existing) = slot.get() {
        if existing == path {
            return Ok(());
        }

        return Err(Error::Bundling(format!(
            "setting static {label}: already initialized to {existing}, got {path}",
        )));
    }

    slot.set(path.to_owned())
        .map_err(|e| Error::Bundling(format!("setting static {label}: {e}")))
}

fn js_path() -> &'static str {
    if cfg!(debug_assertions) {
        "/assets/datastar.js"
    } else {
        JS_PATH
            .get()
            .map(String::as_str)
            .unwrap_or("/assets/datastar.js")
    }
}

pub(crate) fn js_url() -> String {
    public_asset_url(js_path())
}

/// In release builds the path already depends on the contents of the bundle. Debug builds serve
/// whatever its file contains, and live reload compares the version added here with that.
pub(crate) fn bundle_url(bundle: &Bundle) -> String {
    let url = public_asset_url(&make_bundle_path(bundle));
    #[cfg(debug_assertions)]
    if let Some(version) = asset_version(bundle.location, bundle.file) {
        return format!("{url}?v={version}");
    }
    url
}

fn public_asset_url(path: &str) -> String {
    format!("/cheers{path}")
}

fn svg_sprite_path() -> &'static str {
    if cfg!(debug_assertions) {
        "/assets/sprite.svg"
    } else {
        SVG_SPRITE_PATH.get().expect(
            "SVG sprite sheet has to be bundled. Make sure an `include_svg_sprite!` declaration is linked into the binary before building the Cheers router.",
        )
    }
}

/// The public URL of the global Cheers SVG sprite sheet, without a symbol fragment.
///
/// [`SvgSpritePreload`](crate::components::SvgSpritePreload) covers the common case of preloading
/// the sheet from the `<head>`. Reach for this when the URL is needed outside of rendering, such as
/// for a `Link: <url>; rel=preload; as=image` response header.
pub fn svg_sprite_url() -> String {
    if cfg!(debug_assertions) {
        assert!(
            SVG_SPRITE_BUNDLER.has_registrations(),
            "SVG sprite sheet has to be registered. Make sure an `include_svg_sprite!` declaration is linked into the binary before using `svg_sprite_url()`."
        );
        public_asset_url(svg_sprite_path())
    } else {
        if SVG_SPRITE_PATH.get().is_none() && SVG_SPRITE_BUNDLER.has_registrations() {
            let _ = SVG_SPRITE_BUNDLER.bundle();
        }
        public_asset_url(svg_sprite_path())
    }
}

fn make_bundle_path(bundle: &Bundle) -> String {
    let mut hasher = DefaultHasher::new();
    bundle.location.hash(&mut hasher);
    bundle.file.hash(&mut hasher);

    if !cfg!(debug_assertions) {
        bundle.contents.hash(&mut hasher);
    }

    use base64::Engine;
    let hash =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes());
    let extension = match bundle.kind {
        BundleKind::Css => "css",
        BundleKind::Js => "js",
    };

    format!("/assets/{hash}.{extension}")
}

fn make_js_path(runtime: &[u8]) -> String {
    if cfg!(debug_assertions) {
        "/assets/datastar.js".to_owned()
    } else {
        let mut hasher = DefaultHasher::new();
        runtime.hash(&mut hasher);
        use base64::Engine;
        let hash =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes());

        format!("/assets/{hash}.js")
    }
}

/// The bundles of the app by the path each is served at. A hot patch registers those of its crate
/// again.
fn bundles() -> Vec<(String, Bundle)> {
    let mut bundles: Vec<_> = inventory::iter::<Bundle>.into_iter().copied().collect();
    bundles.sort();

    let mut paths = HashSet::new();
    bundles
        .into_iter()
        .map(|bundle| (make_bundle_path(&bundle), bundle))
        .filter(|(path, _)| paths.insert(path.clone()))
        .collect()
}

#[cfg(debug_assertions)]
fn read_bundle(bundle: &Bundle) -> Result<String, String> {
    let path = registered_asset_file_path(bundle.location, bundle.file);
    std::fs::read_to_string(&path).map_err(|e| format!("Error reading {}: {e}", path.display()))
}

fn make_svg_path(contents: &str) -> String {
    if cfg!(debug_assertions) {
        "/assets/sprite.svg".to_owned()
    } else {
        let mut hasher = DefaultHasher::new();
        contents.hash(&mut hasher);
        use base64::Engine;
        let hash =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes());

        format!("/assets/{hash}.svg")
    }
}

pub struct SvgSpriteBundler;

/// Finds an asset named relative to the source file that includes it.
///
/// `file!()` is relative to the directory Cargo ran rustc in: the workspace root, in which case it
/// starts with the package's path in the workspace, or the package itself when it is outside the
/// workspace. A package directory named like one of its own, such as `src`, fits both, so the
/// asset decides. The source file can't: it may have been renamed since the build.
#[cfg(debug_assertions)]
fn registered_asset_file_path(location: AssetSourceLocation, asset_file: &str) -> PathBuf {
    let manifest_dir = Path::new(location.manifest_dir);
    let source_file = Path::new(location.file);

    let mut candidates: Vec<_> = manifest_dir
        .ancestors()
        .filter(|root| {
            manifest_dir
                .strip_prefix(root)
                .is_ok_and(|package| source_file.starts_with(package))
        })
        .map(|root| root.join(source_file).with_file_name(asset_file))
        .collect();
    let workspace_candidate = candidates
        .pop()
        .unwrap_or_else(|| manifest_dir.join(source_file).with_file_name(asset_file));

    if workspace_candidate.is_file() {
        return workspace_candidate;
    }
    candidates
        .into_iter()
        .rev()
        .find(|path| path.is_file())
        .unwrap_or(workspace_candidate)
}

/// How many sprites were registered when the app started and after each hot patch, which registers
/// the sprites of the patched crate again.
#[cfg(feature = "subsecond")]
static SPRITE_COUNTS: Mutex<Vec<usize>> = Mutex::new(Vec::new());

#[cfg(all(feature = "subsecond", debug_assertions))]
pub(super) fn record_sprite_count() {
    SPRITE_COUNTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(inventory::iter::<SvgSpriteRegistration>.into_iter().count());
}

/// Keeps the registrations of each crate from the newest patch that has any of it.
/// `registrations` starts with the newest one.
#[cfg(feature = "subsecond")]
fn newest_per_crate<T>(
    registrations: Vec<T>,
    crate_dir: impl Fn(&T) -> &'static str,
    counts: &[usize],
) -> Vec<T> {
    let total = registrations.len();
    let mut newest = HashMap::new();
    registrations
        .into_iter()
        .enumerate()
        .filter_map(|(age, registration)| {
            let patch = counts.partition_point(|count| *count < total - age);
            (*newest.entry(crate_dir(&registration)).or_insert(patch) == patch)
                .then_some(registration)
        })
        .collect()
}

impl SvgSpriteBundler {
    fn has_registrations(&self) -> bool {
        inventory::iter::<SvgSpriteRegistration>
            .into_iter()
            .next()
            .is_some()
    }

    fn svg_sprite_registrations() -> Vec<&'static SvgSpriteRegistration> {
        let mut registrations = inventory::iter::<SvgSpriteRegistration>
            .into_iter()
            .collect::<Vec<_>>();

        #[cfg(feature = "subsecond")]
        {
            let counts = SPRITE_COUNTS.lock().unwrap_or_else(PoisonError::into_inner);
            registrations = newest_per_crate(
                registrations,
                |registration| registration.location.manifest_dir,
                &counts,
            );
        }

        registrations.sort_by_key(|registration| {
            (
                registration.location.manifest_dir,
                registration.location.file,
                registration.location.line,
                registration.location.column,
            )
        });

        registrations
    }

    pub(crate) fn bundle(&self) -> Result<Option<String>, Error> {
        let registrations = Self::svg_sprite_registrations();

        let Some(sprite) = registrations
            .first()
            .map(|registration| (registration.sprite)())
        else {
            return Ok(None);
        };

        if registrations
            .iter()
            .skip(1)
            .any(|other| (other.sprite)() != sprite)
        {
            return Err(Error::Bundling(
                "only a single global SVG sprite sheet is supported right now; consolidate your `include_svg_sprite!` calls into one sheet".to_owned(),
            ));
        }

        let path = make_svg_path(&sprite);
        set_static_path(&SVG_SPRITE_PATH, &path, "SVG_SPRITE_PATH")?;

        Ok(Some(sprite))
    }
}

#[doc(hidden)]
pub static SVG_SPRITE_BUNDLER: SvgSpriteBundler = SvgSpriteBundler;

/// Creates a renderable application CSS bundle handle and registers the file with the Cheers asset
/// router.
///
/// Assign the macro result to a `const`, then render that const on pages that need the bundle.
/// Render shared stylesheets, such as a site-wide base stylesheet, as their own bundle so browsers
/// can cache them independently from page-specific stylesheets.
///
/// The stylesheet is minified at compile time, and a syntax error in it fails the build. Debug
/// builds serve the file as it is on disk instead.
///
/// # Example
///
/// ```
/// use cheers::{components::CssBundle, prelude::*};
///
/// const BASE_CSS: CssBundle = cheers::include_css!("../../../tests/fixtures/base.css");
/// const MAIN_CSS: CssBundle = cheers::include_css!("../../../tests/fixtures/app.css");
///
/// let page = html! {
///     html {
///         head {
///             (BASE_CSS)
///             (MAIN_CSS)
///         }
///         body { p class="your-class" { "Hello" } }
///     }
/// };
/// ```
#[macro_export]
macro_rules! include_css {
    ($file:expr $(;)?) => {{
        const BUNDLE: $crate::__internal::assets::Bundle = $crate::__internal::assets::Bundle {
            location: $crate::__internal::assets::AssetSourceLocation {
                manifest_dir: env!("CARGO_MANIFEST_DIR"),
                file: file!(),
                line: line!(),
                column: column!(),
            },
            kind: $crate::__internal::assets::BundleKind::Css,
            file: $file,
            contents: $crate::__internal::assets::include_css_source!($file),
        };
        $crate::__internal::inventory::submit! { BUNDLE }

        $crate::components::CssBundle::__new(BUNDLE)
    }};
}

/// Creates a renderable application JavaScript bundle handle and registers the file with the
/// Cheers asset router.
///
/// Assign the macro result to a `const`, then render that const on pages that need the bundle.
///
/// The file is a classic script, so inline handlers and other scripts can use its top-level names.
/// It is minified at compile time, keeping those names, and a syntax error in it fails the build.
/// Debug builds serve the file as it is on disk instead.
///
/// # Example
///
/// ```
/// use cheers::{components::{JsBundle, Scripts}, prelude::*};
///
/// const CHAT_JS: JsBundle = cheers::include_js_bundle!("../../../tests/fixtures/app_bundle.js");
///
/// let page = html! {
///     html {
///         body {
///             (CHAT_JS)
///             Scripts;
///         }
///     }
/// };
/// ```
#[macro_export]
macro_rules! include_js_bundle {
    ($file:expr $(;)?) => {{
        const BUNDLE: $crate::__internal::assets::Bundle = $crate::__internal::assets::Bundle {
            location: $crate::__internal::assets::AssetSourceLocation {
                manifest_dir: env!("CARGO_MANIFEST_DIR"),
                file: file!(),
                line: line!(),
                column: column!(),
            },
            kind: $crate::__internal::assets::BundleKind::Js,
            file: $file,
            contents: $crate::__internal::assets::include_js_source!($file),
        };
        $crate::__internal::inventory::submit! { BUNDLE }

        $crate::components::JsBundle::__new(BUNDLE)
    }};
}

/// Declares the single global SVG sprite sheet.
///
/// # Example
///
/// ```
/// use cheers::{components::SvgSymbol, prelude::*};
///
/// include_svg_sprite! {
///     svg viewBox="0 0 16 16" {
///         symbol id="icon-check" viewBox="0 0 16 16" {
///             path d="M6.5 11.2 3.3 8l-1.1 1.1 4.3 4.3L14 5.9l-1.1-1.1z";
///         }
///     }
/// }
///
/// let rendered = html! {
///     svg {
///         use href=(SvgSymbol("icon-check"));
///     }
/// }
/// .render()
/// .into_inner();
///
/// assert!(rendered.contains("#icon-check"));
/// ```
#[macro_export]
macro_rules! include_svg_sprite {
    ($($svg:tt)*) => {
        $crate::__internal::inventory::submit! {
            $crate::__internal::assets::SvgSpriteRegistration {
                location: $crate::__internal::assets::AssetSourceLocation {
                    manifest_dir: env!("CARGO_MANIFEST_DIR"),
                    file: file!(),
                    line: line!(),
                    column: column!(),
                },
                sprite: (|| $crate::prelude::svg! { $($svg)* }.render().into_inner()) as fn() -> String,
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::__internal::assets::AssetSourceLocation;

    const fn css_bundle(file: &'static str, contents: &'static str) -> Bundle {
        Bundle {
            location: AssetSourceLocation {
                manifest_dir: "/workspace/app",
                file: "src/main.rs",
                line: 1,
                column: 1,
            },
            kind: BundleKind::Css,
            file,
            contents,
        }
    }

    fn runtime_text(track: Option<&TrackConfig>) -> String {
        let runtime = runtime_script(track).expect("runtime should build");
        String::from_utf8(runtime.into()).expect("runtime should be UTF-8")
    }

    #[test]
    fn runtime_contains_diagnostics_in_debug_builds() {
        let runtime = runtime_text(None);

        for code in ["/cheers/diagnostics", "patch_target_missing"] {
            assert_eq!(runtime.contains(code), cfg!(debug_assertions), "{code}");
        }
        assert!(!runtime.contains("__cheersTrackConfig"));
    }

    #[test]
    fn runtime_defines_the_tracking_config_it_uses() {
        let track = TrackConfig::new("/_track").service("svc");
        let runtime = runtime_text(Some(&track));

        let config = r#"const __cheersTrackConfig={"endpoint":"/_track","service":"svc"};"#;
        let bundle = runtime
            .strip_prefix(config)
            .expect("the config should come first");
        assert!(bundle.contains("__cheersTrackConfig.endpoint"));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn finds_assets_next_to_the_source_file() {
        use assert_fs::prelude::*;

        for (manifest_dir, file, asset_file, assets, want) in [
            // A package outside a workspace, below a directory that is also called `src`.
            (
                "src/app",
                "src/main.rs",
                "main.css",
                &["src/app/src/main.css"][..],
                "src/app/src/main.css",
            ),
            // A package directory that is itself called `src`.
            (
                "src",
                "src/main.rs",
                "main.css",
                &["src/src/main.css"],
                "src/src/main.css",
            ),
            // A module named after its package.
            (
                "shop",
                "src/shop/page.rs",
                "./page.css",
                &["shop/src/shop/page.css"],
                "shop/src/shop/page.css",
            ),
            // A workspace member.
            (
                "ws/crates/web",
                "crates/web/src/page.rs",
                "../styles/page.css",
                &["ws/crates/web/src/page.rs", "ws/crates/web/styles/page.css"],
                "ws/crates/web/src/../styles/page.css",
            ),
            // A workspace member containing a directory that repeats its path.
            (
                "ws/app",
                "app/src/main.rs",
                "main.css",
                &["ws/app/src/main.css", "ws/app/app/src/main.css"],
                "ws/app/src/main.css",
            ),
            // A missing asset is reported where it belongs.
            (
                "ws/crates/web",
                "crates/web/src/page.rs",
                "page.css",
                &[],
                "ws/crates/web/src/page.css",
            ),
        ] {
            let root = assert_fs::TempDir::new().expect("temp dir should be created");
            for asset in assets {
                root.child(asset).touch().expect("asset should be created");
            }

            let got = registered_asset_file_path(
                AssetSourceLocation {
                    manifest_dir: root
                        .child(manifest_dir)
                        .to_str()
                        .expect("temp path should be UTF-8")
                        .to_owned()
                        .leak(),
                    file,
                    line: 1,
                    column: 1,
                },
                asset_file,
            );

            assert_eq!(got, root.child(want).path(), "{manifest_dir} {file}");
        }
    }

    #[test]
    fn bundle_paths_depend_on_the_contents_in_release_builds() {
        let path = make_bundle_path(&css_bundle("main.css", "body { color: black; }"));
        assert!(path.starts_with("/assets/") && path.ends_with(".css"));

        let changed = make_bundle_path(&css_bundle("main.css", "body { color: red; }"));
        assert_eq!(path == changed, cfg!(debug_assertions));

        let other_file = make_bundle_path(&css_bundle("other.css", "body { color: black; }"));
        assert_ne!(path, other_file);
    }

    #[test]
    fn runtime_path_depends_on_the_contents_in_release_builds() {
        let path = make_js_path(b"a()");
        assert!(path.starts_with("/assets/") && path.ends_with(".js"));
        assert_eq!(path == make_js_path(b"b()"), cfg!(debug_assertions));
    }

    #[cfg(not(debug_assertions))]
    #[tokio::test]
    async fn compresses_the_runtime_ahead_of_requests_in_release_builds() {
        use axum::{body::Body, http::Request};
        use tower::ServiceExt as _;

        let app = crate::router::new(Router::new(), crate::router::Config::default())
            .expect("router should build");
        let request = Request::builder()
            .uri(js_url())
            .header(header::ACCEPT_ENCODING, "br")
            .body(Body::empty())
            .expect("request should build");
        let response = app.oneshot(request).await.expect("router should respond");

        assert_eq!(response.headers()[header::CONTENT_ENCODING], "br");
        assert!(
            response.headers().contains_key(header::CONTENT_LENGTH),
            "a body compressed for each response has no known length"
        );
    }

    #[test]
    fn release_builds_embed_minified_bundles() {
        let css = include_css!("../../../tests/fixtures/page.css");
        let css_by_absolute_path = include_css!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/page.css"
        ));
        let js = include_js_bundle!("../../../tests/fixtures/app_bundle.js");

        let (want_css, want_js) = if cfg!(debug_assertions) {
            (
                include_str!("../../../tests/fixtures/page.css"),
                include_str!("../../../tests/fixtures/app_bundle.js"),
            )
        } else {
            (
                ".__cheers_test_page_css{color:teal}",
                "window.__cheers_test_app_bundle={loaded:true};",
            )
        };
        assert_eq!(css.0.contents, want_css);
        assert_eq!(css_by_absolute_path.0.contents, want_css);
        assert_eq!(js.0.contents, want_js);
    }
    #[cfg(feature = "subsecond")]
    #[test]
    fn hot_patches_replace_the_sprites_of_their_crate() {
        let newest = |registrations: &[(&'static str, u8)], counts: &[usize]| {
            newest_per_crate(registrations.to_vec(), |it| it.0, counts)
        };

        // Newest first: `app` was patched twice, `lib` never.
        let registrations = [("app", 3), ("app", 2), ("lib", 1), ("app", 0)];
        assert_eq!(newest(&registrations, &[2, 3, 4]), [("app", 3), ("lib", 1)]);
        // The newest patch is loaded but not recorded yet.
        assert_eq!(newest(&registrations, &[2, 3]), [("app", 3), ("lib", 1)]);
        // Two sprites of one build are both kept, so that they are reported.
        assert_eq!(newest(&registrations[2..], &[2]), registrations[2..]);
        assert_eq!(
            newest(&[("app", 1), ("app", 0)], &[2]),
            [("app", 1), ("app", 0)]
        );
    }
}
