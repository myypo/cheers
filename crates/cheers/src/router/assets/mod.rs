#[cfg(feature = "subsecond")]
use std::collections::HashMap;
#[cfg(debug_assertions)]
use std::path::{Path, PathBuf};
use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Mutex, OnceLock, PoisonError},
};

use axum::{
    Router,
    http::{HeaderMap, HeaderValue, header},
    routing::{MethodRouter, get},
};
#[cfg(debug_assertions)]
use axum::{http::StatusCode, response::IntoResponse};
use lightningcss::{
    printer::PrinterOptions,
    stylesheet::{ParserFlags, ParserOptions, StyleSheet},
};

use crate::{
    __internal::assets::{
        AssetSourceLocation, CssBundleRegistration, JsBundleRegistration, SvgSpriteRegistration,
    },
    bundle,
    components::{CssBundle, JsBundle},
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
fn fixed_asset<S>(content_type: &'static str, contents: String) -> Result<MethodRouter<S>, Error>
where
    S: Clone + Send + Sync + 'static,
{
    let headers = assets_headers(content_type);
    if cfg!(debug_assertions) {
        return Ok(get(async move || (headers, contents)));
    }
    compression::precompressed(headers, contents)
        .map_err(|e| Error::Bundling(format!("compress asset: {e}")))
}

const CSP_NONCE_MODULE: &str = "cheers/csp-nonce";
const DATASTAR_ENTRY_MODULE: &str = "cheers/datastar-entry";
const DIAGNOSE_MODULE: &str = "cheers/diagnose";
const FORM_SUBMIT_WARNING_MODULE: &str = "cheers/form-submit-warning";
const RUNTIME_ENTRY_MODULE: &str = "cheers/runtime-entry";
const SSR_STREAM_MODULE: &str = "cheers/ssr-stream";
const SSR_STREAM_SUBSECOND_MODULE: &str = "cheers/ssr-stream-subsecond";
const TRACK_CONFIG_MODULE: &str = "cheers/track-config";
const TRACK_PLUGIN_MODULE: &str = "cheers/track-plugin";

fn include_subsecond_stream_runtime() -> bool {
    crate::subsecond::enabled()
}

fn runtime_entry(track: bool) -> String {
    let mut entry = String::new();
    // First, so it hears what the modules after it report while they load.
    if cfg!(debug_assertions) {
        entry.push_str("import './diagnose';\n");
    }
    entry.push_str("import './csp-nonce';\nimport './datastar-entry';\nimport './ssr-stream';\n");
    if cfg!(debug_assertions) {
        entry.push_str("import './form-submit-warning';\n");
    }
    if include_subsecond_stream_runtime() {
        entry.push_str("import './ssr-stream-subsecond';\n");
    }
    if track {
        entry.push_str("import './track-plugin';\n");
    }

    entry
}

fn datastar_modules(track: Option<&TrackConfig>) -> Result<Vec<bundle::VirtualModule>, Error> {
    let mut modules = vec![
        bundle::VirtualModule::new(RUNTIME_ENTRY_MODULE, runtime_entry(track.is_some())),
        bundle::VirtualModule::new(CSP_NONCE_MODULE, include_str!("csp-nonce.ts")),
        bundle::VirtualModule::new(DATASTAR_ENTRY_MODULE, include_str!("datastar-entry.ts")),
        bundle::VirtualModule::new(SSR_STREAM_MODULE, include_str!("ssr-stream.ts")),
        bundle::VirtualModule::new(
            DIAGNOSE_MODULE,
            if cfg!(debug_assertions) {
                include_str!("diagnose.ts")
            } else {
                "export const diagnose = () => {};"
            },
        ),
    ];

    if cfg!(debug_assertions) {
        modules.push(bundle::VirtualModule::new(
            FORM_SUBMIT_WARNING_MODULE,
            include_str!("form-submit-warning.ts"),
        ));
    }

    if include_subsecond_stream_runtime() {
        modules.push(bundle::VirtualModule::new(
            SSR_STREAM_SUBSECOND_MODULE,
            include_str!("ssr-stream-subsecond.ts"),
        ));
    }

    if let Some(track) = track {
        let track_config = track
            .javascript_module_source()
            .map_err(|e| Error::Bundling(format!("serialize track config: {e}")))?;

        modules.push(bundle::VirtualModule::new(
            TRACK_PLUGIN_MODULE,
            include_str!("track-plugin.ts"),
        ));
        modules.push(bundle::VirtualModule::new(
            TRACK_CONFIG_MODULE,
            track_config,
        ));
    }

    Ok(modules)
}

/// Bundles the runtime, or returns the last bundle if it was made of the same modules: hot patches
/// create the router again.
fn runtime_bundle(modules: Vec<bundle::VirtualModule>) -> Result<String, Error> {
    static LAST: Mutex<Option<(String, String)>> = Mutex::new(None);

    let hash = runtime_hash(&modules, bundle::DATASTAR_MODULES);
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, bundle)) = last.as_ref().filter(|(last, _)| *last == hash) {
        return Ok(bundle.clone());
    }

    let bundle = bundle::bundle(
        RUNTIME_ENTRY_MODULE,
        modules,
        bundle::BundleOptions::runtime(),
    )
    .map_err(|e| Error::Bundling(format!("bundle javascript: {e}")))?;
    *last = Some((hash, bundle.clone()));
    Ok(bundle)
}

pub fn assets_router<S>(track: Option<&TrackConfig>) -> Result<Router<S>, Error>
where
    S: Clone + Send + Sync + 'static,
{
    #[cfg(not(debug_assertions))]
    let css_bundles = CSS_BUNDLER.bundle_all()?;

    #[cfg(not(debug_assertions))]
    let sprite_sheet = SVG_SPRITE_BUNDLER.bundle()?;

    #[cfg(not(debug_assertions))]
    let js_bundles = JS_BUNDLE_BUNDLER.bundle_all()?;

    let datastar_modules = datastar_modules(track)?;

    let js_path = make_js_path(&datastar_modules);
    let bundle = runtime_bundle(datastar_modules)?;
    set_static_path(&JS_PATH, &js_path, "JS_PATH")?;

    let mut router = Router::new().route(&js_path, fixed_asset("text/javascript", bundle)?);

    #[cfg(debug_assertions)]
    let mut css_bundle_paths = HashSet::new();

    #[cfg(debug_assertions)]
    for registration in CssBundler::css_bundle_registrations() {
        let css_path = make_css_bundle_path(
            registration.location,
            registration.css_file,
            registration.contents,
        );
        if !css_bundle_paths.insert(css_path.clone()) {
            continue;
        }

        let handler = move || async move {
            match CSS_BUNDLER.bundle(registration) {
                Ok(stylesheet) => {
                    let headers = assets_headers("text/css");
                    (StatusCode::OK, headers, stylesheet).into_response()
                }
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, "text/plain")],
                    format!("Error bundling CSS in dev mode: {e}"),
                )
                    .into_response(),
            }
        };

        router = router.route(css_path.as_str(), get(handler));
    }

    #[cfg(not(debug_assertions))]
    for (css_path, stylesheet) in css_bundles {
        router = router.route(&css_path, fixed_asset("text/css", stylesheet)?);
    }

    #[cfg(debug_assertions)]
    let mut js_bundle_paths = HashSet::new();

    #[cfg(debug_assertions)]
    for registration in JsBundleBundler::js_bundle_registrations() {
        let js_path = make_js_bundle_path(
            registration.location,
            registration.js_file,
            registration.contents,
        );
        if !js_bundle_paths.insert(js_path.clone()) {
            continue;
        }

        let handler = move || async move {
            match JS_BUNDLE_BUNDLER.bundle(registration) {
                Ok(bundle) => {
                    let headers = assets_headers("text/javascript");
                    (StatusCode::OK, headers, bundle).into_response()
                }
                Err(e) => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    [(header::CONTENT_TYPE, "text/plain")],
                    format!("Error bundling JavaScript in dev mode: {e}"),
                )
                    .into_response(),
            }
        };

        router = router.route(js_path.as_str(), get(handler));
    }

    #[cfg(not(debug_assertions))]
    for (js_path, bundle) in js_bundles {
        router = router.route(&js_path, fixed_asset("text/javascript", bundle)?);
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
    let stylesheets = CssBundler::css_bundle_registrations()
        .into_iter()
        .map(|it| AssetFile {
            url: public_asset_url(&make_css_bundle_path(it.location, it.css_file, it.contents)),
            location: it.location,
            file: it.css_file,
        });
    let scripts = JsBundleBundler::js_bundle_registrations()
        .into_iter()
        .map(|it| AssetFile {
            url: public_asset_url(&make_js_bundle_path(it.location, it.js_file, it.contents)),
            location: it.location,
            file: it.js_file,
        });
    // Hot patches register the assets of the crate again.
    let mut urls = HashSet::new();
    stylesheets
        .chain(scripts)
        .filter(|file| urls.insert(file.url.clone()))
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

pub struct CssBundler;

fn printer_options<'a>() -> PrinterOptions<'a> {
    if cfg!(debug_assertions) {
        PrinterOptions::default()
    } else {
        PrinterOptions {
            minify: true,
            ..Default::default()
        }
    }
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

pub(crate) fn js_bundle_url(bundle: &JsBundle) -> String {
    bundle_url(
        &make_js_bundle_path(bundle.location, bundle.js_file, bundle.contents),
        bundle.location,
        bundle.js_file,
    )
}

pub(crate) fn css_bundle_url(bundle: &CssBundle) -> String {
    bundle_url(
        &make_css_bundle_path(bundle.location, bundle.css_file, bundle.contents),
        bundle.location,
        bundle.css_file,
    )
}

/// In release builds `path` already depends on the contents of the asset. Debug builds serve
/// whatever its file contains, and live reload compares the version added here with that.
#[cfg_attr(not(debug_assertions), expect(unused_variables))]
fn bundle_url(path: &str, location: AssetSourceLocation, file: &str) -> String {
    let url = public_asset_url(path);
    #[cfg(debug_assertions)]
    if let Some(version) = asset_version(location, file) {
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

fn make_css_bundle_path(
    location: AssetSourceLocation,
    css_file: &'static str,
    contents: &'static str,
) -> String {
    let mut hasher = DefaultHasher::new();
    location.hash(&mut hasher);
    css_file.hash(&mut hasher);

    if !cfg!(debug_assertions) {
        contents.hash(&mut hasher);
    }

    use base64::Engine;
    let hash =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes());

    format!("/assets/{hash}.css")
}

fn make_js_path(modules: &[bundle::VirtualModule]) -> String {
    if cfg!(debug_assertions) {
        "/assets/datastar.js".to_owned()
    } else {
        let hash = runtime_hash(modules, bundle::DATASTAR_MODULES);
        format!("/assets/{hash}.js")
    }
}

/// Identifies the runtime bundle by everything it is built from: browsers cache its URL as
/// immutable. The output isn't hashed because every instance of an app has to agree on the URL,
/// and the bundler doesn't promise the same output on each run.
fn runtime_hash(modules: &[bundle::VirtualModule], datastar_modules: &[(&str, &str)]) -> String {
    let mut hasher = DefaultHasher::new();
    env!("CARGO_PKG_VERSION").hash(&mut hasher);
    for module in modules {
        module.specifier.hash(&mut hasher);
        module.content.hash(&mut hasher);
    }
    datastar_modules.hash(&mut hasher);

    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes())
}

fn make_js_bundle_path(
    location: AssetSourceLocation,
    js_file: &'static str,
    contents: &'static str,
) -> String {
    let mut hasher = DefaultHasher::new();
    location.hash(&mut hasher);
    js_file.hash(&mut hasher);

    if !cfg!(debug_assertions) {
        contents.hash(&mut hasher);
    }

    use base64::Engine;
    let hash =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes());

    format!("/assets/{hash}.js")
}

fn make_stylesheet(stylesheet: &str) -> Result<String, Error> {
    let stylesheet = StyleSheet::parse(
        stylesheet,
        ParserOptions {
            flags: ParserFlags::NESTING,
            ..Default::default()
        },
    )
    .map_err(|e| Error::Bundling(format!("parsing css: {e}")))?;

    let stylesheet = stylesheet
        .to_css(printer_options())
        .map_err(|e| Error::Bundling(format!("printing css: {e}")))?;

    Ok(stylesheet.code)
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

impl CssBundler {
    fn css_bundle_registrations() -> Vec<&'static CssBundleRegistration> {
        let mut registrations = inventory::iter::<CssBundleRegistration>
            .into_iter()
            .collect::<Vec<_>>();

        registrations.sort_by_key(|registration| {
            (
                registration.location.manifest_dir,
                registration.location.file,
                registration.location.line,
                registration.location.column,
                registration.css_file,
            )
        });

        registrations
    }

    #[cfg(debug_assertions)]
    fn css_file_path(registration: &CssBundleRegistration) -> PathBuf {
        registered_asset_file_path(registration.location, registration.css_file)
    }

    pub(crate) fn bundle(&self, registration: &CssBundleRegistration) -> Result<String, Error> {
        #[cfg(debug_assertions)]
        let stylesheet = {
            let path = Self::css_file_path(registration);
            let stylesheet = std::fs::read_to_string(&path)
                .map_err(|e| Error::Bundling(format!("open CSS file: {}: {e}", path.display())))?;

            make_stylesheet(&stylesheet)?
        };

        #[cfg(not(debug_assertions))]
        let stylesheet = make_stylesheet(registration.contents)?;

        Ok(stylesheet)
    }

    #[cfg(not(debug_assertions))]
    pub(crate) fn bundle_all(&self) -> Result<Vec<(String, String)>, Error> {
        let registrations = Self::css_bundle_registrations();
        let mut bundles = Vec::with_capacity(registrations.len());
        let mut paths = HashSet::new();

        for registration in registrations {
            let path = make_css_bundle_path(
                registration.location,
                registration.css_file,
                registration.contents,
            );
            if !paths.insert(path.clone()) {
                continue;
            }

            let bundle = self.bundle(registration)?;
            bundles.push((path, bundle));
        }

        Ok(bundles)
    }
}

pub struct JsBundleBundler;

impl JsBundleBundler {
    fn js_bundle_registrations() -> Vec<&'static JsBundleRegistration> {
        let mut registrations = inventory::iter::<JsBundleRegistration>
            .into_iter()
            .collect::<Vec<_>>();

        registrations.sort_by_key(|registration| {
            (
                registration.location.manifest_dir,
                registration.location.file,
                registration.location.line,
                registration.location.column,
                registration.js_file,
            )
        });

        registrations
    }

    #[cfg(debug_assertions)]
    fn js_file_path(registration: &JsBundleRegistration) -> PathBuf {
        registered_asset_file_path(registration.location, registration.js_file)
    }

    fn entry_specifier(registration: &JsBundleRegistration) -> String {
        let mut hasher = DefaultHasher::new();
        registration.location.hash(&mut hasher);
        registration.js_file.hash(&mut hasher);

        use base64::Engine;
        let hash =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(hasher.finish().to_le_bytes());

        format!("cheers/app/{hash}")
    }

    pub(crate) fn bundle(&self, registration: &JsBundleRegistration) -> Result<String, Error> {
        #[cfg(debug_assertions)]
        let source = {
            let path = Self::js_file_path(registration);
            std::fs::read_to_string(&path).map_err(|e| {
                Error::Bundling(format!("open JavaScript file: {}: {e}", path.display()))
            })?
        };

        #[cfg(not(debug_assertions))]
        let source = registration.contents.to_owned();

        let entry_specifier = Self::entry_specifier(registration);
        bundle::bundle(
            &entry_specifier,
            [bundle::VirtualModule::new(entry_specifier.clone(), source)],
            bundle::BundleOptions::classic_script(),
        )
        .map_err(|e| {
            Error::Bundling(format!(
                "bundle JavaScript file `{}`: {e}",
                registration.js_file
            ))
        })
    }

    #[cfg(not(debug_assertions))]
    pub(crate) fn bundle_all(&self) -> Result<Vec<(String, String)>, Error> {
        let registrations = Self::js_bundle_registrations();
        let mut bundles = Vec::with_capacity(registrations.len());
        let mut paths = HashSet::new();

        for registration in registrations {
            let path = make_js_bundle_path(
                registration.location,
                registration.js_file,
                registration.contents,
            );
            if !paths.insert(path.clone()) {
                continue;
            }

            let bundle = self.bundle(registration)?;
            bundles.push((path, bundle));
        }

        Ok(bundles)
    }
}

#[doc(hidden)]
pub static CSS_BUNDLER: CssBundler = CssBundler;
#[doc(hidden)]
pub static JS_BUNDLE_BUNDLER: JsBundleBundler = JsBundleBundler;
#[doc(hidden)]
pub static SVG_SPRITE_BUNDLER: SvgSpriteBundler = SvgSpriteBundler;

/// Creates a renderable application CSS bundle handle and registers the file with the Cheers asset
/// router.
///
/// Assign the macro result to a `const`, then render that const on pages that need the bundle.
/// Render shared stylesheets, such as a site-wide base stylesheet, as their own bundle so browsers
/// can cache them independently from page-specific stylesheets.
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
    ($css_file:expr $(;)?) => {{
        $crate::__internal::inventory::submit! {
            $crate::__internal::assets::CssBundleRegistration {
                location: $crate::__internal::assets::AssetSourceLocation {
                    manifest_dir: env!("CARGO_MANIFEST_DIR"),
                    file: file!(),
                    line: line!(),
                    column: column!(),
                },
                css_file: $css_file,
                contents: include_str!($css_file),
            }
        }

        $crate::components::CssBundle::__new(
            $crate::__internal::assets::AssetSourceLocation {
                manifest_dir: env!("CARGO_MANIFEST_DIR"),
                file: file!(),
                line: line!(),
                column: column!(),
            },
            $css_file,
            include_str!($css_file),
        )
    }};
}

/// Creates a renderable application JavaScript bundle handle and registers the file with the
/// Cheers asset router.
///
/// Assign the macro result to a `const`, then render that const on pages that need the bundle.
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
    ($js_file:expr $(;)?) => {{
        $crate::__internal::inventory::submit! {
            $crate::__internal::assets::JsBundleRegistration {
                location: $crate::__internal::assets::AssetSourceLocation {
                    manifest_dir: env!("CARGO_MANIFEST_DIR"),
                    file: file!(),
                    line: line!(),
                    column: column!(),
                },
                js_file: $js_file,
                contents: include_str!($js_file),
            }
        }

        $crate::components::JsBundle::__new(
            $crate::__internal::assets::AssetSourceLocation {
                manifest_dir: env!("CARGO_MANIFEST_DIR"),
                file: file!(),
                line: line!(),
                column: column!(),
            },
            $js_file,
            include_str!($js_file),
        )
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

    fn test_js_modules() -> Vec<bundle::VirtualModule> {
        vec![bundle::VirtualModule::new(
            RUNTIME_ENTRY_MODULE,
            "console.log('hi');",
        )]
    }

    #[test]
    fn datastar_modules_skip_tracking_when_no_config_is_provided() {
        let modules = datastar_modules(None).expect("datastar modules should build");
        let runtime_entry = modules
            .iter()
            .find(|module| module.specifier == RUNTIME_ENTRY_MODULE)
            .expect("runtime entry module should be present");

        assert!(runtime_entry.content.contains("./datastar-entry"));
        assert!(runtime_entry.content.contains("./ssr-stream"));
        assert!(
            modules
                .iter()
                .any(|module| module.specifier == SSR_STREAM_MODULE)
        );
        assert_eq!(
            runtime_entry.content.contains("./ssr-stream-subsecond"),
            include_subsecond_stream_runtime()
        );
        assert_eq!(
            modules
                .iter()
                .any(|module| module.specifier == SSR_STREAM_SUBSECOND_MODULE),
            include_subsecond_stream_runtime()
        );
        assert_eq!(
            runtime_entry.content.starts_with("import './diagnose';"),
            cfg!(debug_assertions)
        );
        assert_eq!(
            runtime_entry.content.contains("./form-submit-warning"),
            cfg!(debug_assertions)
        );
        assert_eq!(
            modules
                .iter()
                .any(|module| module.specifier == FORM_SUBMIT_WARNING_MODULE),
            cfg!(debug_assertions)
        );
        assert!(!runtime_entry.content.contains("./track-plugin"));
        assert!(
            modules
                .iter()
                .all(|module| module.specifier != TRACK_PLUGIN_MODULE)
        );
        assert!(
            modules
                .iter()
                .all(|module| module.specifier != TRACK_CONFIG_MODULE)
        );
    }

    #[test]
    fn datastar_modules_include_tracking_when_config_is_provided() {
        let track = TrackConfig::new("/_track").service("svc");
        let modules = datastar_modules(Some(&track)).expect("datastar modules should build");
        let runtime_entry = modules
            .iter()
            .find(|module| module.specifier == RUNTIME_ENTRY_MODULE)
            .expect("runtime entry module should be present");
        let track_config = modules
            .iter()
            .find(|module| module.specifier == TRACK_CONFIG_MODULE)
            .expect("track config module should be present");

        assert!(runtime_entry.content.contains("./track-plugin"));
        assert!(runtime_entry.content.contains("./ssr-stream"));
        assert!(
            modules
                .iter()
                .any(|module| module.specifier == TRACK_PLUGIN_MODULE)
        );
        assert!(track_config.content.contains("/_track"));
        assert!(track_config.content.contains("svc"));
    }

    #[test]
    fn bundles_vendor_datastar_runtime() {
        let modules = datastar_modules(None).expect("datastar modules should build");
        let bundle = bundle::bundle(
            RUNTIME_ENTRY_MODULE,
            modules,
            bundle::BundleOptions::runtime(),
        )
        .expect("vendored datastar runtime should bundle");

        assert!(!bundle.is_empty());
        for diagnostic_code in ["/cheers/diagnostics", "patch_target_missing"] {
            assert_eq!(
                bundle.contains(diagnostic_code),
                cfg!(debug_assertions),
                "{diagnostic_code}"
            );
        }
    }

    #[test]
    fn runtime_hash_covers_vendored_datastar_modules() {
        let modules = test_js_modules();
        let hash = runtime_hash(&modules, &[("engine/engine", "export const a = 1")]);

        assert_eq!(
            hash,
            runtime_hash(&modules, &[("engine/engine", "export const a = 1")])
        );
        assert_ne!(
            hash,
            runtime_hash(&modules, &[("engine/engine", "export const a = 2")])
        );
        assert_ne!(
            hash,
            runtime_hash(&[], &[("engine/engine", "export const a = 1")])
        );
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

    #[cfg(debug_assertions)]
    #[test]
    fn uses_hashed_css_bundle_urls_and_hardcoded_runtime_url_for_dev_builds() {
        let location = AssetSourceLocation {
            manifest_dir: "/workspace/app",
            file: "src/main.rs",
            line: 1,
            column: 1,
        };

        let got = make_css_bundle_path(location, "main.css", "body { height: 100vh; }");
        assert!(got.starts_with("/assets/"));
        assert!(got.ends_with(".css"));
        assert_ne!(got, "/assets/bundle.css");
        assert_eq!(public_asset_url(&got), format!("/cheers{got}"));

        let changed_contents = make_css_bundle_path(location, "main.css", "body { color: red; }");
        assert_eq!(got, changed_contents);

        let other_file = make_css_bundle_path(location, "other.css", "body { height: 100vh; }");
        assert_ne!(got, other_file);

        let want = "/assets/datastar.js";
        let got = make_js_path(&test_js_modules());
        assert_eq!(got, want);
    }

    #[cfg(not(debug_assertions))]
    #[test]
    fn uses_stable_hash_url_for_release_builds() {
        let location = AssetSourceLocation {
            manifest_dir: "/workspace/app",
            file: "src/main.rs",
            line: 1,
            column: 1,
        };

        let got = make_css_bundle_path(location, "main.css", "body { color: black; }");
        assert!(got.starts_with("/assets/"));
        assert!(got.ends_with(".css"));
        assert_ne!(got, "/assets/bundle.css");

        let same = make_css_bundle_path(location, "main.css", "body { color: black; }");
        assert_eq!(got, same);

        let changed_contents = make_css_bundle_path(location, "main.css", "body { color: red; }");
        assert_ne!(got, changed_contents);

        let got = make_js_path(&test_js_modules());
        assert!(got.starts_with("/assets/"));
        assert!(got.ends_with(".js"));
        assert_ne!(got, "/assets/datastar.js");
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

    #[cfg(not(debug_assertions))]
    #[test]
    fn minifies_css_in_release_builds() {
        let result = make_stylesheet("body { color: black; }").unwrap();
        assert_eq!(result, "body{color:#000}");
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
