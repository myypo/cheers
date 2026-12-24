//! A strict [Content Security Policy], with which browsers run only the scripts the app rendered.
//!
//! ```
//! use axum::{Router, routing::get};
//! use cheers::{csp::Csp, prelude::*, router::Config};
//!
//! let pages = Router::new().route(
//!     "/",
//!     get(|| async { html! { script { "console.log('Allowed to run')" } } }),
//! );
//! let app: Router = cheers::router::new(pages, Config::default().csp(Csp::strict()))?;
//! # Ok::<(), cheers::router::Error>(())
//! ```
//!
//! Each page gets a random nonce. The policy names it, and so does every script rendered
//! for that response: those of [`Scripts`](crate::components::Scripts),
//! [`include_js_bundle!`](crate::include_js_bundle) and `@async` blocks, and each `script` element
//! in `html!` without a `nonce` attribute of its own. Use [`nonce`] for scripts written any other
//! way. Scripts that arrive in patches or with
//! [`ExecuteScript`](crate::events::ExecuteScript) run with the nonce of the page.
//!
//! # Trusted Types
//!
//! To also block strings that scripts turn into HTML or code, turn on [Trusted Types] and allow
//! the policy of Datastar, which it applies to patches and expressions. `data-attr` still can't set
//! attributes such as `srcdoc`.
//!
//! ```
//! use cheers::csp::Csp;
//!
//! let csp = Csp::strict()
//!     .directive("require-trusted-types-for", "'script'")
//!     .directive("trusted-types", "datastar");
//! ```
//!
//! # Limitations
//!
//! - The policy covers what is passed to [`router::new`](crate::router::new). See [`protect`] for
//!   routes, fallbacks and layers added to the router it returns.
//! - Escaping remains the main defense against injected HTML. Datastar runs the expressions in the
//!   `data-*` attributes of any element, and the scripts in patches, including injected ones.
//! - HTML with scripts must not be rendered once and reused in several pages, because browsers
//!   block its scripts when their nonce is missing or belongs to another response.
//! - A task started with `tokio::spawn` has no nonce, so render the scripts of a page outside of
//!   it.
//! - A nonce doesn't cover `style` attributes, which `!show(signal, initially: false)` renders. A
//!   `style-src` directive has to allow them with `'unsafe-inline'`.
//! - An expression with a syntax error is reported as blocked by the policy. The browser logs the
//!   syntax error too.
//!
//! [Trusted Types]: https://developer.mozilla.org/en-US/docs/Web/API/Trusted_Types_API
//! [Content Security Policy]: https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/CSP

use std::{fmt::Write as _, sync::Arc};

use axum::{
    body::{Body, HttpBody as _},
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::Response,
};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine as _};
use futures::{StreamExt as _, stream};

use crate::render::Buffer;

tokio::task_local! {
    static NONCE: Arc<str>;
}

/// The policy sent with pages, set with [`Config::csp`](crate::router::Config::csp).
#[derive(Debug, Clone)]
pub struct Csp {
    directives: Arc<Vec<(String, String)>>,
    report_only: bool,
}

impl Csp {
    /// Allows only scripts with the nonce of their response, and blocks `eval`, inline event
    /// handlers, plugins and `<base>` elements.
    ///
    /// A script that adds other scripts to the page has to copy its nonce to them. For one that
    /// doesn't, such as a third-party tag manager, set `script-src` to `'strict-dynamic'`. That
    /// also allows any script in the content of an `@async` block, including an injected one,
    /// because a script adds that content to the page.
    #[must_use]
    pub fn strict() -> Self {
        Self {
            directives: Arc::default(),
            report_only: false,
        }
        .directive("script-src", "")
        .directive("object-src", "'none'")
        .directive("base-uri", "'none'")
    }

    /// Adds a directive, replacing an earlier one with the same name.
    ///
    /// The nonce is always added to `script-src` and `script-src-elem`.
    ///
    /// ```
    /// use cheers::csp::Csp;
    ///
    /// let csp = Csp::strict()
    ///     .directive("frame-ancestors", "'none'")
    ///     .directive("img-src", "'self' https://images.example.com");
    /// ```
    ///
    /// # Panics
    ///
    /// When `name` has characters other than ASCII letters, digits and `-`, or `value` has
    /// characters other than visible ASCII and spaces, or a `;` or `,`, which would end the
    /// directive.
    #[must_use]
    pub fn directive(mut self, name: &str, value: &str) -> Self {
        assert!(
            !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
            "invalid CSP directive name {name:?}"
        );
        assert!(
            value
                .bytes()
                .all(|b| matches!(b, b' '..=b'~') && !matches!(b, b';' | b',')),
            "invalid value for CSP directive {name:?}: {value:?}"
        );
        let directive = (name.to_ascii_lowercase(), value.trim().to_owned());
        let directives = Arc::make_mut(&mut self.directives);
        match directives.iter_mut().find(|it| it.0 == directive.0) {
            Some(existing) => *existing = directive,
            None => directives.push(directive),
        }
        self
    }

    /// Makes browsers report what the policy would block, without blocking it.
    ///
    /// They report it in the console, and to the endpoint in a `report-uri` or `report-to`
    /// directive.
    #[must_use]
    pub fn report_only(mut self) -> Self {
        self.report_only = true;
        self
    }

    fn header_value(&self, nonce: &str) -> HeaderValue {
        let mut policy = String::new();
        for (name, value) in self.directives.iter() {
            if !policy.is_empty() {
                policy.push_str("; ");
            }
            policy.push_str(name);
            if matches!(name.as_str(), "script-src" | "script-src-elem") {
                let _ = write!(policy, " 'nonce-{nonce}'");
            }
            if !value.is_empty() {
                policy.push(' ');
                policy.push_str(value);
            }
        }
        HeaderValue::try_from(policy).expect("directives should be visible ASCII")
    }
}

/// The nonce of the response being rendered.
///
/// It is `None` when the app has no [`Csp`], outside of a request, and in a task spawned while
/// handling one.
///
/// `script` elements in `html!` carry it already. This is for markup written any other way:
///
/// ```
/// use cheers::{Raw, prelude::*};
///
/// fn analytics() -> impl Render {
///     let nonce = cheers::csp::nonce().unwrap_or_default();
///     // XSS SAFETY: static markup, and a nonce has no characters special in HTML.
///     Raw::<_, Element>::dangerously_create(format!(
///         r#"<script nonce="{nonce}" async src="https://analytics.example.com/a.js"></script>"#
///     ))
/// }
/// ```
#[must_use]
pub fn nonce() -> Option<Arc<str>> {
    NONCE.try_with(Arc::clone).ok()
}

/// ` nonce="..."`, or nothing when the response being rendered has no nonce.
pub(crate) fn nonce_attribute() -> String {
    NONCE
        .try_with(|nonce| format!(r#" nonce="{nonce}""#))
        .unwrap_or_default()
}

/// Used by the `html!` macro in the start tag of `script` elements. Not part of the stable public
/// API.
pub fn __push_nonce_attribute(buffer: &mut Buffer) {
    // XSS SAFETY: the nonce is base64
    buffer.dangerously_get_string().push_str(&nonce_attribute());
}

/// Sends pages with a policy and gives the scripts rendered for them its nonce.
///
/// [`Config::csp`](crate::router::Config::csp) applies it to every page and action
/// [`router::new`](crate::router::new) wraps. Routes, fallbacks and layers added to the router that
/// returns, such as an authentication guard with a page of its own, are outside of it. Apply it
/// again as the outermost layer to cover them; its policy is then the one that is sent:
///
/// ```
/// # fn app(pages: axum::Router) -> Result<axum::Router, cheers::router::Error> {
/// use axum::{http::StatusCode, middleware::from_fn_with_state};
/// use cheers::{csp::{self, Csp}, prelude::*, router::Config};
///
/// let app = cheers::router::new(pages, Config::default())?
///     .fallback(|| async { (StatusCode::NOT_FOUND, html! { h1 { "Not found" } }) })
///     .layer(from_fn_with_state(Csp::strict(), csp::protect));
/// # Ok(app)
/// # }
/// ```
pub async fn protect(State(csp): State<Csp>, req: Request, next: Next) -> Response {
    let protected_by_outer_layer = nonce().is_some();
    if protected_by_outer_layer {
        return next.run(req).await;
    }

    let nonce = generate_nonce();
    let mut response = NONCE.scope(nonce.clone(), next.run(req)).await;
    // A browser keeps the body it has cached on a 304, and with it the nonce of that body.
    if response.status() == StatusCode::NOT_MODIFIED || !may_run_scripts(response.headers()) {
        return response;
    }

    let name = if csp.report_only {
        header::CONTENT_SECURITY_POLICY_REPORT_ONLY
    } else {
        header::CONTENT_SECURITY_POLICY
    };
    response
        .headers_mut()
        .append(name, csp.header_value(&nonce));

    let buffered = response.body().size_hint().exact().is_some();
    if buffered {
        return response;
    }
    // `@async` blocks render while the body is read, after the scope above has ended.
    response.map(|body| {
        let mut chunks = body.into_data_stream();
        Body::from_stream(
            stream::poll_fn(move |cx| {
                NONCE.sync_scope(nonce.clone(), || chunks.poll_next_unpin(cx))
            })
            .fuse(),
        )
    })
}

/// Whether a browser may run scripts in the response when it is opened as a page: HTML, XML such as
/// SVG and XHTML, and a response without a type, which it guesses.
fn may_run_scripts(headers: &HeaderMap) -> bool {
    let mime_type = crate::router::mime_type(headers).to_ascii_lowercase();
    matches!(mime_type.as_str(), "" | "text/html")
        || mime_type.ends_with("/xml")
        || mime_type.ends_with("+xml")
}

fn generate_nonce() -> Arc<str> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).expect("the system should provide random bytes");
    BASE64_URL_SAFE_NO_PAD.encode(bytes).into()
}

#[cfg(test)]
mod tests {
    use std::{sync::Arc, time::Duration};

    use axum::{
        Router,
        body::{Body, BodyDataStream},
        http::{HeaderMap, Request, StatusCode, header},
        middleware::from_fn_with_state,
        response::{Html, Response},
        routing::get,
    };
    use futures::StreamExt as _;
    use tower::ServiceExt as _;

    use super::Csp;
    use crate::{
        components::{JsBundle, Scripts},
        prelude::*,
        router::Config,
    };

    const BUNDLE: JsBundle = crate::include_js_bundle!("../tests/fixtures/app_bundle.js");

    async fn load(text: &'static str) -> &'static str {
        tokio::time::sleep(Duration::from_millis(5)).await;
        text
    }

    fn app(config: Config) -> Router {
        let pages = Router::new()
            .route(
                "/",
                get(|| async {
                    html! {
                        head {
                            Scripts;
                            (BUNDLE)
                        }
                        body {
                            script { "start()" }
                            script type="module" src="/module.js" {}
                            svg {
                                script { "draw()" }
                            }
                            @async {
                                section {
                                    (load("outer").await)
                                    script { "loaded()" }
                                    @async {
                                        p { (load("inner").await) }
                                    } @else {
                                        p { "Loading" }
                                    }
                                }
                            } @else {
                                section { "Loading" }
                            }
                        }
                    }
                }),
            )
            .route("/text", get(|| async { "text" }));
        crate::router::new(pages, config).expect("router should build")
    }

    async fn request(app: &Router, path: &str) -> (HeaderMap, BodyDataStream) {
        let request = Request::get(path)
            .body(Body::empty())
            .expect("request should build");
        let response = app
            .clone()
            .oneshot(request)
            .await
            .expect("router should respond");
        let (parts, body) = response.into_parts();
        (parts.headers, body.into_data_stream())
    }

    fn header_nonce(headers: &HeaderMap) -> &str {
        headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .expect("policy should be text")
            .split_once("'nonce-")
            .and_then(|(_, rest)| rest.split_once('\''))
            .expect("policy should have a nonce")
            .0
    }

    async fn read_chunk(body: &mut BodyDataStream, out: &mut String) -> bool {
        let Some(chunk) = body.next().await else {
            return false;
        };
        let chunk = chunk.expect("body should not fail");
        out.push_str(std::str::from_utf8(&chunk).expect("page should be UTF-8"));
        true
    }

    #[tokio::test]
    async fn every_script_of_a_streamed_page_has_the_nonce_of_its_response() {
        let app = app(Config::default().csp(Csp::strict()));
        let (first_headers, mut first_body) = request(&app, "/").await;
        let (second_headers, mut second_body) = request(&app, "/").await;
        assert_ne!(header_nonce(&first_headers), header_nonce(&second_headers));

        let (mut first, mut second) = (String::new(), String::new());
        loop {
            let first_read = read_chunk(&mut first_body, &mut first).await;
            let second_read = read_chunk(&mut second_body, &mut second).await;
            if !first_read && !second_read {
                break;
            }
        }

        for (headers, page) in [(first_headers, first), (second_headers, second)] {
            assert!(page.contains("outer") && page.contains("inner"), "{page}");
            assert_eq!(page.matches("__ssrStream('").count(), 2, "{page}");
            let nonce = format!(" nonce=\"{}\"", header_nonce(&headers));
            assert!(page.matches("<script").count() >= 8, "{page}");
            for tag in page.split("<script").skip(1) {
                let (attributes, _) = tag.split_once('>').expect("tag should end");
                assert!(attributes.contains(&nonce), "{attributes:?} in {page}");
            }
        }
    }

    #[tokio::test]
    async fn only_pages_get_the_policy_and_only_when_enabled() {
        let (headers, _) = request(&app(Config::default().csp(Csp::strict())), "/text").await;
        assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY));

        let (headers, mut body) = request(&app(Config::default()), "/").await;
        assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY));
        let mut page = String::new();
        while read_chunk(&mut body, &mut page).await {}
        assert!(!page.contains("nonce="), "{page}");
    }

    #[test]
    fn an_authors_nonce_is_the_only_one() {
        let nonce: Arc<str> = "generated".into();
        let rendered = super::NONCE.sync_scope(nonce, || {
            html! {
                script nonce="own" { "a" }
                script nonce=[None::<&str>] { "b" }
                script { "c" }
            }
            .render()
            .into_inner()
        });

        assert_eq!(
            rendered,
            r#"<script nonce="own">a</script><script>b</script><script nonce="generated">c</script>"#
        );
    }

    #[test]
    fn directives_are_replaced_by_name_and_keep_the_nonce() {
        assert_eq!(
            Csp::strict().header_value("n"),
            "script-src 'nonce-n'; object-src 'none'; base-uri 'none'"
        );
        assert_eq!(
            Csp::strict()
                .directive("Script-Src", " 'self' ")
                .directive("script-src-elem", "")
                .directive("upgrade-insecure-requests", "")
                .header_value("n"),
            "script-src 'nonce-n' 'self'; object-src 'none'; base-uri 'none'; \
             script-src-elem 'nonce-n'; upgrade-insecure-requests"
        );
    }

    #[test]
    #[should_panic = "invalid value for CSP directive"]
    fn a_value_cannot_add_directives() {
        let _ = Csp::strict().directive("img-src", "'self'; script-src *");
    }

    #[tokio::test]
    async fn an_outer_layer_covers_later_routes_and_sends_the_only_policy() {
        let app = app(Config::default().csp(Csp::strict()))
            .fallback(|| async {
                html! {
                    script { "lost()" }
                }
            })
            .layer(from_fn_with_state(
                Csp::strict().directive("img-src", "'self'"),
                super::protect,
            ));
        for path in ["/", "/missing"] {
            let (headers, mut body) = request(&app, path).await;
            let policies = headers.get_all(header::CONTENT_SECURITY_POLICY);
            assert_eq!(policies.iter().count(), 1, "{path}");
            let policy = headers[header::CONTENT_SECURITY_POLICY].to_str();
            assert!(policy.is_ok_and(|it| it.ends_with("img-src 'self'")));

            let mut page = String::new();
            while read_chunk(&mut body, &mut page).await {}
            let nonce = format!(" nonce=\"{}\"", header_nonce(&headers));
            assert_eq!(
                page.matches(&nonce).count(),
                page.matches("<script").count(),
                "{page}"
            );
        }
    }

    #[tokio::test]
    async fn responses_that_may_run_scripts_get_the_policy() {
        let app = Router::new()
            .route(
                "/typed",
                get(|headers: HeaderMap| async move {
                    let mut response = Response::new(Body::from("<p>"));
                    if let Some(content_type) = headers.get(header::ACCEPT) {
                        response
                            .headers_mut()
                            .insert(header::CONTENT_TYPE, content_type.clone());
                    }
                    response
                }),
            )
            .route(
                "/unchanged",
                get(|| async { (StatusCode::NOT_MODIFIED, Html("")) }),
            )
            .layer(from_fn_with_state(Csp::strict(), super::protect));
        let has_policy = async |path: &str, content_type: Option<&str>| {
            let mut request = Request::get(path);
            if let Some(content_type) = content_type {
                request = request.header(header::ACCEPT, content_type);
            }
            let request = request.body(Body::empty()).expect("request should build");
            let response = app.clone().oneshot(request).await;
            response
                .expect("router should respond")
                .headers()
                .contains_key(header::CONTENT_SECURITY_POLICY)
        };

        for content_type in [
            None,
            Some("Text/HTML; charset=utf-8"),
            Some("application/xhtml+xml"),
            Some("image/svg+xml"),
            Some("text/xml"),
        ] {
            assert!(has_policy("/typed", content_type).await, "{content_type:?}");
        }
        for content_type in ["text/javascript", "text/event-stream", "image/png"] {
            assert!(!has_policy("/typed", Some(content_type)).await);
        }
        assert!(!has_policy("/unchanged", None).await);
    }

    #[tokio::test]
    async fn a_report_only_policy_is_not_enforced() {
        let app = app(Config::default().csp(Csp::strict().report_only()));
        let (headers, _) = request(&app, "/").await;
        assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY_REPORT_ONLY));
        assert!(!headers.contains_key(header::CONTENT_SECURITY_POLICY));
    }
}
