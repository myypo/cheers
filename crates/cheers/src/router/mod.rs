mod assets;
pub use assets::svg_sprite_url;
#[doc(hidden)]
pub use assets::{CSS_BUNDLER, SVG_SPRITE_BUNDLER};
pub(crate) use assets::{css_bundle_url, js_bundle_url, js_url};
mod compression;
pub(crate) use compression::mime_type;
mod datastar_redirect;
pub use datastar_redirect::datastar_redirect;
#[cfg(any(debug_assertions, feature = "test"))]
pub(crate) mod diagnostics;
#[cfg(debug_assertions)]
mod hot_reload;
mod redirect_trailing_slash;

use std::{
    fmt::Display,
    sync::atomic::{AtomicBool, Ordering},
};

use axum::Router;

use crate::{csp::Csp, router::assets::assets_router, track::TrackConfig};

#[derive(Debug)]
pub enum Error {
    // Have to use String instead of boxed error due to borrowing StyleSheet::parse API of
    // lightningcss
    Bundling(String),
}

impl Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Bundling(e) => write!(f, "bundling: {}", e),
        }
    }
}

impl std::error::Error for Error {}

/// Global configuration for the Cheers router and runtime assets.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub track: Option<TrackConfig>,
    pub csp: Option<Csp>,
}

impl Config {
    pub fn track(mut self, track: TrackConfig) -> Self {
        self.track = Some(track);
        self
    }

    /// Sends pages with a Content Security Policy; see [`csp`](crate::csp).
    ///
    /// Routes, fallbacks and layers added to the router [`new`] returns are not covered; see
    /// [`csp::protect`](crate::csp::protect).
    pub fn csp(mut self, csp: Csp) -> Self {
        self.csp = Some(csp);
        self
    }
}

static LIVE_RELOAD_DISABLED: AtomicBool = AtomicBool::new(false);

#[cfg_attr(not(feature = "test"), expect(dead_code))]
pub(crate) fn disable_live_reload() {
    LIVE_RELOAD_DISABLED.store(true, Ordering::Relaxed);
}

pub(crate) fn live_reload_enabled() -> bool {
    cfg!(debug_assertions) && !LIVE_RELOAD_DISABLED.load(Ordering::Relaxed)
}

/// Wraps the app's pages and actions with the routes and middleware Cheers needs.
///
/// Besides serving the runtime assets under `/cheers`:
///
/// - An HTTP redirect answering a Datastar request, such as an action returning axum's
///   `Redirect::to`, navigates the browser there; see [`datastar_redirect`] for the details and for
///   redirects from layers added to the returned router.
/// - A path with a trailing slash redirects to the path without it.
/// - Responses are compressed when the client accepts it. Release builds compress the assets they
///   serve once, here.
/// - In debug builds, the runtime posts the problems it finds in a page, such as a patch that
///   matched no element or an uncaught error, to `/cheers/diagnostics`, and the server logs each
///   with `tracing::warn!`. A `cheers::test::App` test fails on them.
pub fn new<S: Clone + Send + Sync + 'static>(
    actions_and_pages: Router<S>,
    config: Config,
) -> Result<Router<S>, Error> {
    let router = assets_router(config.track.as_ref())?;

    #[cfg(debug_assertions)]
    let router = router.merge(hot_reload::router());
    let router = Router::new()
        .nest("/cheers", router)
        .merge(actions_and_pages);
    #[cfg(debug_assertions)]
    let router = router.merge(diagnostics::router());

    #[cfg(feature = "test")]
    let router = match config.track.as_ref().map(TrackConfig::endpoint) {
        // An absolute URL is posted to a host the test app doesn't serve.
        Some(endpoint) if endpoint.starts_with('/') && !endpoint.starts_with("//") => {
            let path: std::sync::Arc<str> =
                endpoint.split(['?', '#']).next().unwrap_or(endpoint).into();
            router.layer(axum::middleware::from_fn(move |req, next| {
                crate::test::capture_track(path.clone(), req, next)
            }))
        }
        _ => router,
    };

    let router = router.layer(axum::middleware::from_fn(
        datastar_redirect::datastar_redirect,
    ));
    let router = router.layer(axum::middleware::from_fn(
        redirect_trailing_slash::redirect_trailing_slash,
    ));
    let router = match config.csp {
        Some(csp) => router.layer(axum::middleware::from_fn_with_state(
            csp,
            crate::csp::protect,
        )),
        None => router,
    };
    let router = compression::compress(router);

    Ok(router)
}

/// Which outcomes of a Datastar action request send it again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionRetry {
    /// A network failure, including an event stream that breaks off. Datastar's default.
    ///
    /// The server may have handled the request before the connection failed, so choose
    /// [`Never`](Self::Never) for an action that must not run twice.
    Auto,
    /// Like [`Auto`](Self::Auto), and a response with a 4xx or 5xx status.
    Error,
    /// Like [`Error`](Self::Error), and an event stream that ends.
    Always,
    /// Nothing: the request is sent once.
    Never,
}

impl ActionRetry {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Error => "error",
            Self::Always => "always",
            Self::Never => "never",
        }
    }
}

/// How a Datastar action request relates to other requests from the same element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionCancellation {
    /// A new request from the same element aborts the one still running. Datastar's default.
    Auto,
    /// Like [`Auto`](Self::Auto), and the request is also aborted when its element is removed,
    /// such as when a patch morphs it away.
    Cleanup,
    /// Requests from the same element run side by side.
    Disabled,
}

impl ActionCancellation {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cleanup => "cleanup",
            Self::Disabled => "disabled",
        }
    }
}

/// Request headers Datastar sets itself; overriding them breaks how the response is handled.
const DATASTAR_HEADERS: [&str; 3] = ["accept", "content-type", "datastar-request"];

/// Request headers browsers don't let `fetch` set, which they drop without an error.
const FORBIDDEN_HEADERS: [&str; 21] = [
    "accept-charset",
    "accept-encoding",
    "access-control-request-headers",
    "access-control-request-method",
    "connection",
    "content-length",
    "cookie",
    "cookie2",
    "date",
    "dnt",
    "expect",
    "host",
    "keep-alive",
    "origin",
    "referer",
    "set-cookie",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "via",
];
const FORBIDDEN_HEADER_PREFIXES: [&str; 2] = ["proxy-", "sec-"];
/// Headers browsers drop when their value names one of [`FORBIDDEN_METHODS`].
const METHOD_OVERRIDE_HEADERS: [&str; 3] = [
    "x-http-method",
    "x-http-method-override",
    "x-method-override",
];
const FORBIDDEN_METHODS: [&str; 3] = ["CONNECT", "TRACE", "TRACK"];

/// Options rendered into a Datastar action call.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ActionOptions {
    pub(crate) selector: Option<String>,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) open_when_hidden: Option<bool>,
    pub(crate) request_cancellation: Option<ActionCancellation>,
    pub(crate) retry: Option<ActionRetry>,
    pub(crate) retry_interval: Option<u64>,
    pub(crate) retry_scaler: Option<f64>,
    pub(crate) retry_max_wait: Option<u64>,
    pub(crate) retry_max_count: Option<u64>,
}

impl ActionOptions {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn selector(mut self, selector: impl Into<String>) -> Self {
        self.selector = Some(selector.into());
        self
    }

    /// Submits the form matching this CSS selector, instead of the one the action is in.
    #[must_use]
    pub fn form_selector(self, selector: impl Into<String>) -> Self {
        self.selector(selector)
    }

    /// Submits the form with this id, such as a generated one, instead of the one the action is in.
    #[must_use]
    pub fn form_id(self, id: impl Display) -> Self {
        let mut selector = String::from("#");
        cssparser::serialize_identifier(&id.to_string(), &mut selector)
            .expect("writing CSS identifier to String should not fail");
        self.form_selector(selector)
    }

    /// Sends a header with the request, replacing an earlier one with the same name.
    ///
    /// # Panics
    ///
    /// When `name` is not a valid header name, is one Datastar sets itself (`Accept`,
    /// `Content-Type`, `Datastar-Request`) or one browsers don't let scripts set (such as `Cookie`,
    /// `Origin`, `Sec-*`, or `X-HTTP-Method-Override` naming `CONNECT`, `TRACE` or `TRACK`), or when `value` has characters other than visible ASCII and inner
    /// spaces, which browsers reject or change.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let (name, value) = (name.into(), value.into());
        let lowercase = name.to_ascii_lowercase();
        assert!(
            axum::http::HeaderName::from_bytes(name.as_bytes()).is_ok() && lowercase != "__proto__",
            "invalid action header name {name:?}"
        );
        assert!(
            !DATASTAR_HEADERS.contains(&lowercase.as_str()),
            "action header {name:?} is set by Datastar"
        );
        let overrides_forbidden_method = METHOD_OVERRIDE_HEADERS.contains(&lowercase.as_str())
            && value.split(',').any(|method| {
                FORBIDDEN_METHODS
                    .iter()
                    .any(|forbidden| method.trim().eq_ignore_ascii_case(forbidden))
            });
        assert!(
            !FORBIDDEN_HEADERS.contains(&lowercase.as_str())
                && !FORBIDDEN_HEADER_PREFIXES
                    .iter()
                    .any(|prefix| lowercase.starts_with(prefix))
                && !overrides_forbidden_method,
            "browsers don't send action header {name:?} with value {value:?} set by a script"
        );
        assert!(
            value.bytes().all(|b| matches!(b, b' '..=b'~')) && value.trim() == value,
            "invalid value for action header {name:?}: only visible ASCII and inner spaces are sent unchanged"
        );
        self.headers
            .retain(|(existing, _)| !existing.eq_ignore_ascii_case(&name));
        self.headers.push((name, value));
        self
    }

    /// Whether the request stays open while the page is hidden.
    ///
    /// By default Datastar closes a `GET` request when the page is hidden and sends it again,
    /// running the handler again, when the page is shown; requests with other methods stay open.
    #[must_use]
    pub fn open_when_hidden(mut self, open: bool) -> Self {
        self.open_when_hidden = Some(open);
        self
    }

    /// Whether this request aborts or is aborted by other requests; see [`ActionCancellation`].
    #[must_use]
    pub fn request_cancellation(mut self, cancellation: ActionCancellation) -> Self {
        self.request_cancellation = Some(cancellation);
        self
    }

    #[must_use]
    pub fn retry(mut self, retry: ActionRetry) -> Self {
        self.retry = Some(retry);
        self
    }

    #[must_use]
    pub fn retry_interval(mut self, milliseconds: u64) -> Self {
        self.retry_interval = Some(milliseconds);
        self
    }

    #[must_use]
    pub fn retry_scaler(mut self, scaler: f64) -> Self {
        assert!(scaler.is_finite(), "retry scaler must be finite");
        self.retry_scaler = Some(scaler);
        self
    }

    /// The longest delay between two retries, 30 seconds by default.
    #[must_use]
    pub fn retry_max_wait(mut self, milliseconds: u64) -> Self {
        self.retry_max_wait = Some(milliseconds);
        self
    }

    /// How many times the request is sent again before it fails, 10 by default.
    ///
    /// The count starts over once a `GET` request has stayed connected for
    /// [`retry_max_wait`](Self::retry_max_wait), so that a long-lived event stream keeps
    /// reconnecting. For other methods it covers the whole request.
    #[must_use]
    pub fn retry_max_count(mut self, count: u64) -> Self {
        self.retry_max_count = Some(count);
        self
    }
}

/// Compile-time metadata about an action's path and HTTP method.
///
/// Automatically implemented by the `#[action]` macro on each generated action struct.
pub trait ActionDef {
    const PATH: &'static str;
    const METHOD: axum::http::Method;
}

/// A server-side action that can register itself on an Axum [`Router`].
///
/// Implemented by the `#[action]` macro for each generated `...Action` type. Register actions
/// explicitly with [`ActionRouterExt::action`] before passing the router to [`new`].
pub trait Action<S, C = S>: ActionDef {
    fn register(router: Router<S>) -> Router<S>;
}

/// Extension methods for registering Cheers actions on an Axum [`Router`].
pub trait ActionRouterExt<S, C = S>: Sized {
    /// Registers the route generated for action type `A`.
    fn action<A>(self) -> Self
    where
        A: Action<S, C>;
}

impl<S, C> ActionRouterExt<S, C> for Router<S> {
    fn action<A>(self) -> Self
    where
        A: Action<S, C>,
    {
        A::register(self)
    }
}
