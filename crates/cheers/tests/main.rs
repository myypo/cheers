#![expect(missing_docs, reason = "Test binary")]

use std::{
    fmt::{self, Debug, Display, Formatter},
    marker::Sync,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    Form,
    body::Body,
    extract::{FromRequest, FromRequestParts, Path, State},
    http::{Method, StatusCode, header},
    response::IntoResponse,
};
use cheers::{
    ActionDef,
    components::{
        CssBundle, Debugged, Displayed, Doctype, JsBundle, Scripts, SvgSpritePreload, SvgSymbol,
    },
    prelude::*,
};
use tokio::sync::{Barrier, Mutex};
use tower::ServiceExt;

use crate::test_utils::read_axum_body;

#[path = "../src/test_utils.rs"]
mod test_utils;

cheers::define_events! {
    chat_appended,
    chat_event => ChatEvent {
        kind: &'static str,
        count: u32 = 1,
    },
    chat_ping => ChatPing,
}

#[test]
fn can_render_vec() {
    let groceries = ["milk", "eggs", "bread"]
        .into_iter()
        .map(|s| {
            html! {
                li { (s) }
            }
        })
        .collect::<Vec<_>>();

    let result = html! {
        ul { (groceries) }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        "<ul><li>milk</li><li>eggs</li><li>bread</li></ul>"
    );
}

#[test]
fn define_events_can_generate_detail_emitter_component() {
    let result = html! {
        div !on:chat_event("window.seen = evt.detail.kind") {
            ChatEvent kind="draft" [];
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        concat!(
            r#"<div data-on:chat-event="window.seen = evt.detail.kind">"#,
            r#"<script data-init="queueMicrotask(function(){{const __cheersEventTarget=el;"#,
            r#"__cheersEventTarget?.dispatchEvent(new CustomEvent('chat-event',{detail:{&quot;kind&quot;:&quot;draft&quot;,&quot;count&quot;:1},"#,
            r#"bubbles:true,cancelable:false,composed:false}));};el.remove()})"></script>"#,
            r#"</div>"#,
        ),
    );
}

#[test]
fn define_events_emitter_component_supports_optional_event_props() {
    #[derive(Cheers)]
    #[id]
    struct Messages;

    let messages_id = Messages::id();
    let result = html! {
        ChatPing [target=(EventTarget::Id(&messages_id)) bubbles=false composed=true];
    }
    .render();

    assert_eq!(
        result.as_inner(),
        concat!(
            r#"<script data-init="queueMicrotask(function(){{const __cheersEventTarget=document.getElementById('messages');"#,
            r#"__cheersEventTarget?.dispatchEvent(new CustomEvent('chat-ping',{bubbles:false,cancelable:false,composed:true}));"#,
            r#"};el.remove()})"></script>"#,
        ),
    );
}

fn extract_href(rendered: &str) -> &str {
    rendered
        .split("href=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("rendered output should contain href attribute")
}

fn extract_src(rendered: &str) -> &str {
    rendered
        .split("src=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("rendered output should contain src attribute")
}

fn cheers_router() -> axum::Router<()> {
    cheers::router::new(axum::Router::<()>::new(), cheers::router::Config::default())
        .expect("router should build")
}

const TEST_APP_CSS: CssBundle = cheers::include_css!("./fixtures/app.css");
const TEST_BASE_CSS: CssBundle = cheers::include_css!("./fixtures/base.css");
const TEST_PAGE_CSS: CssBundle = cheers::include_css!("./fixtures/page.css");

#[tokio::test]
async fn css_bundle_component_points_to_served_bundle() {
    let app = cheers_router();

    let rendered = TEST_APP_CSS.render();
    let href = extract_href(rendered.as_inner());

    assert!(href.starts_with("/cheers/assets/"));

    let page_rendered = TEST_PAGE_CSS.render();
    let page_href = extract_href(page_rendered.as_inner());
    assert!(page_href.starts_with("/cheers/assets/"));
    assert_ne!(href, page_href);

    let request = axum::http::Request::builder()
        .uri(href)
        .body(Body::empty())
        .expect("request should build");

    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router should return a response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/css");

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should be readable");
    let body = String::from_utf8(body.into()).expect("response body should be valid UTF-8");

    assert!(body.contains("__cheers_test_app_css"), "{body}");
    assert!(!body.contains("__cheers_test_page_css"), "{body}");

    let request = axum::http::Request::builder()
        .uri(page_href)
        .body(Body::empty())
        .expect("request should build");

    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router should return a response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/css");

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should be readable");
    let body = String::from_utf8(body.into()).expect("response body should be valid UTF-8");

    assert!(body.contains("__cheers_test_page_css"), "{body}");
    assert!(!body.contains("__cheers_test_app_css"), "{body}");
}

#[tokio::test]
async fn shared_css_can_be_rendered_separately_from_page_css() {
    let app = cheers_router();

    let base_rendered = TEST_BASE_CSS.render();
    let base_href = extract_href(base_rendered.as_inner());
    let page_rendered = TEST_PAGE_CSS.render();
    let page_href = extract_href(page_rendered.as_inner());

    assert_ne!(base_href, page_href);

    let request = axum::http::Request::builder()
        .uri(base_href)
        .body(Body::empty())
        .expect("request should build");

    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router should return a response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/css");

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should be readable");
    let body = String::from_utf8(body.into()).expect("response body should be valid UTF-8");

    assert!(body.contains("--cheers-test-base-color"), "{body}");
    assert!(!body.contains("__cheers_test_page_css"), "{body}");
}

#[tokio::test]
async fn serves_registered_svg_sprite_sheet() {
    include_svg_sprite! {
        svg viewBox="0 0 16 16" {
            symbol id="icon-check" viewBox="0 0 16 16" {
                path d="M6.5 11.2 3.3 8l-1.1 1.1 4.3 4.3L14 5.9l-1.1-1.1z";
            }
        }
    }

    let app = cheers_router();

    let rendered = html! {
        svg {
            use href=(SvgSymbol("icon-check"));
        }
    }
    .render();

    let href = extract_href(rendered.as_inner());
    assert!(href.starts_with("/cheers/assets/"));
    assert!(href.ends_with("#icon-check"));

    let sprite_url = href
        .split_once('#')
        .map(|(url, _)| url)
        .expect("sprite symbol href should contain a fragment");

    let request = axum::http::Request::builder()
        .uri(sprite_url)
        .body(Body::empty())
        .expect("request should build");

    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router should return a response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "image/svg+xml");

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should be readable");
    let body = String::from_utf8(body.into()).expect("response body should be valid UTF-8");

    assert!(body.contains(r#"<symbol id="icon-check""#));
}

#[test]
fn preloads_the_sprite_sheet_the_symbols_reference() {
    include_svg_sprite! {
        svg viewBox="0 0 16 16" {
            symbol id="icon-check" viewBox="0 0 16 16" {
                path d="M6.5 11.2 3.3 8l-1.1 1.1 4.3 4.3L14 5.9l-1.1-1.1z";
            }
        }
    }

    let preload = html! {
        SvgSpritePreload;
    }
    .render()
    .into_inner();
    let symbol = html! {
        svg {
            use href=(SvgSymbol("icon-check"));
        }
    }
    .render();

    // The preload only earns its request if it names the very sheet the `<use>` elements go on to
    // fetch, fragment aside.
    let sheet = extract_href(symbol.as_inner())
        .split_once('#')
        .map(|(url, _)| url.to_owned())
        .expect("sprite symbol href should contain a fragment");

    assert_eq!(
        preload,
        format!(r#"<link rel="preload" as="image" type="image/svg+xml" href="{sheet}">"#)
    );
}

#[tokio::test]
async fn js_bundle_omits_track_runtime_without_tracking_config() {
    let app = cheers_router();
    let rendered = Scripts.render();
    let src = extract_src(rendered.as_inner());

    let request = axum::http::Request::builder()
        .uri(src)
        .body(Body::empty())
        .expect("request should build");

    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router should return a response");

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should be readable");
    let body = String::from_utf8(body.into()).expect("response body should be valid UTF-8");

    assert!(body.contains("__ssrStream"));
    assert_eq!(
        body.contains("__cheersSettleSsrStreams"),
        cheers::subsecond::enabled()
    );
    assert!(!body.contains("/_track"));
}

const TEST_APP_BUNDLE: JsBundle = cheers::include_js_bundle!("./fixtures/app_bundle.js");

#[tokio::test]
async fn app_js_bundle_component_points_to_served_bundle() {
    let app = cheers_router();

    let rendered = TEST_APP_BUNDLE.render();
    let src = extract_src(rendered.as_inner());

    assert!(src.starts_with("/cheers/assets/"));

    let request = axum::http::Request::builder()
        .uri(src)
        .body(Body::empty())
        .expect("request should build");

    let response = app
        .clone()
        .oneshot(request)
        .await
        .expect("router should return a response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/javascript");

    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("response body should be readable");
    let body = String::from_utf8(body.into()).expect("response body should be valid UTF-8");

    assert!(body.contains("__cheers_test_app_bundle"), "{body}");
}

#[cfg(all(debug_assertions, feature = "subsecond"))]
#[test]
fn scripts_render_subsecond_morph_hot_reload_client() {
    let rendered = Scripts.render().into_inner();

    assert!(rendered.contains("data-cheers-runtime=\"live-reload\""));
    assert!(!rendered.contains("data-cheers-runtime=\"stream\""));
    assert!(rendered.contains("__cheersSubsecondLiveReloadStarted"));
    assert!(rendered.contains("datastar-patch-elements"));
    assert!(rendered.contains("patch_applied"));
    assert!(rendered.contains("AbortController"));
    assert!(rendered.contains("signal: controller.signal"));
    assert!(rendered.contains("timed out waiting for rebuilt HTML"));
    assert!(rendered.contains("CheersDocumentFetchTimeout"));
    assert!(rendered.contains("asyncPatch.patched && asyncPatch.complete"));
    assert!(!rendered.contains("Cheers reload event received, reloading page"));
}

#[cfg(all(debug_assertions, not(feature = "subsecond")))]
#[test]
fn scripts_render_reload_client_without_subsecond_feature() {
    let rendered = Scripts.render().into_inner();

    assert!(rendered.contains("data-cheers-runtime=\"live-reload\""));
    assert!(!rendered.contains("data-cheers-runtime=\"stream\""));
    assert!(rendered.contains("Cheers reload event received, reloading page"));
    assert!(!rendered.contains("__cheersSubsecondLiveReloadStarted"));
}

#[test]
fn correct_attr_escape() {
    let xss = r#""alert('XSS')"#;

    let result = html! {
        div "data-code"=(xss) {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div data-code="&quot;alert('XSS')"></div>"#
    );
}

#[test]
fn custom_datastar_on_event_uses_js_context() {
    let detail = "<payload>";
    let handle_append = datastar_source! {
        "console.log("
        (detail)
        ")"
    };

    let result = html! {
        section !on:chat_appended(handle_append) {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<section data-on:chat-appended="console.log('&lt;payload&gt;')"></section>"#
    );
}

#[test]
fn datastar_on_plugins_render_as_top_level_data_attributes() {
    let result = html! {
        div !on_interval("count++")
            !on_intersect("visible = true")
            !on_signal_patch("console.log(patch)")
            !on_signal_patch_filter("{include: /^counter$/}") {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div data-on-interval="count++" data-on-intersect="visible = true" data-on-signal-patch="console.log(patch)" data-on-signal-patch-filter="{include: /^counter$/}"></div>"#
    );
}

#[test]
fn datastar_attributes_render_modifiers_before_value_syntax() {
    let result = html! {
        div !on_interval[duration("1s", leading), viewtransition]("count++")
            !on_intersect[once, half]("visible = true")
            !json_signals[terse] {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div data-on-interval__duration.1s.leading__viewtransition="count++" data-on-intersect__once__half="visible = true" data-json-signals__terse></div>"#
    );
}

#[test]
fn quoted_datastar_modifier_names_bypass_known_name_validation() {
    let result = html! {
        div !on_interval["future"]("count++") {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div data-on-interval__future="count++"></div>"#
    );
}

#[test]
fn datastar_keyword_modifier_names_are_validated() {
    let result = html! {
        div !ignore[self] {}
    }
    .render();

    assert_eq!(result.as_inner(), r#"<div data-ignore__self></div>"#);
}

#[test]
fn generic_datastar_on_event_still_uses_event_namespace() {
    let result = html! {
        button !on:click[prevent, debounce("250ms", leading)]("count++") {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<button data-on:click__prevent__debounce.250ms.leading="count++"></button>"#
    );
}

#[test]
fn control() {
    let cond = true;

    let result = html! {
        div {
            @if cond {
                span { "branch 1" }
            } @else {
                span { "branch 2" }
            }
            @match !cond {
                true => span { "branch 1" }
                false => span { "branch 2" }
            }
            @for i in 0..3 {
                span { (i) }
            }
            @let mut i = 3;
            @while i < 6 {
                span { (i) }
                (i += 1)
            }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        "<div><span>branch 1</span><span>branch 2</span><span>0</span><span>1</span><span>2</span><span>3</span><span>4</span><span>5</span></div>"
    );
}

#[test]
fn component_fns() {
    fn component() -> impl Render {
        html! {
            span { "Hello, world!" }
        }
    }

    fn wrapping_component_html(c: impl Render) -> impl Render {
        html! {
            div { (c) }
        }
    }

    let result = html! {
        div { (component()) (wrapping_component_html(component())) }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r"<div><span>Hello, world!</span><div><span>Hello, world!</span></div></div>"
    );
}

#[test]
fn component_accepts_tuple_prop_expression() {
    struct Point {
        coords: (i32, i32),
    }

    impl Render for Point {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                span { (format!("{},{}", self.coords.0, self.coords.1)) }
            }
            .render_to(buffer);
        }
    }

    let x = 2;
    let y = 3;
    let result = html! {
        Point coords=(x, y);
    }
    .render();

    assert_eq!(result.as_inner(), "<span>2,3</span>");
}

#[test]
fn borrow() {
    let s = "Hello, world!".to_owned();
    let result = html! {
        span { (@&s) }
    };
    let expected = format!("<span>{s}</span>");

    assert_eq!(result.render().into_inner(), expected);
    assert_eq!(s, "Hello, world!");
}

#[test]
fn ref_expr_keeps_outer_value_available() {
    let s = "Hello!".to_owned();
    let result = html! {
        span { (@&s) }
    };
    let expected = format!("<span>{s}</span>");

    assert_eq!(result.render().into_inner(), expected);
    assert_eq!(s, "Hello!");
}

#[test]
fn ref_expr_keeps_outer_value_available_in_attribute_values() {
    let title = "Hello!".to_owned();
    let result = html! {
        div title=(@&title) {}
    };

    assert_eq!(
        result.render().into_inner(),
        r#"<div title="Hello!"></div>"#
    );
    assert_eq!(title, "Hello!");
}

#[test]
fn ref_expr_keeps_outer_value_available_in_js_attribute_values() {
    let value = "Hello!".to_owned();
    let result = html! {
        div !text((@&value)) {}
    };

    assert_eq!(
        result.render().into_inner(),
        r#"<div data-text="'Hello!'"></div>"#
    );
    assert_eq!(value, "Hello!");
}

#[test]
fn ref_expr_keeps_outer_values_available_across_nested_blocks() {
    let title = "Hello".to_owned();
    let subtitle = "World".to_owned();
    let show_subtitle = true;
    let result = html! {
        div {
            span { (@&title) }
            @if show_subtitle {
                strong { (@&subtitle) }
            } @else {}
        }
    };

    assert_eq!(
        result.render().into_inner(),
        "<div><span>Hello</span><strong>World</strong></div>"
    );
    assert_eq!(title, "Hello");
    assert_eq!(subtitle, "World");
}

#[test]
#[expect(clippy::while_let_on_iterator, reason = "covers `@while let`")]
fn ref_expr_can_borrow_template_local_bindings() {
    enum Rank {
        Named(String),
        Unranked,
    }

    let title = "Hall".to_owned();
    let names = vec!["Dwalin".to_owned(), "Balin".to_owned()];
    let owner = Some("Thorin".to_owned());
    let ranks = [Rank::Named("Elder".to_owned()), Rank::Unranked];
    let result = html! {
        @let heading = names.join(" & ");
        h1 { (@&heading) }
        ul {
            @for name in &names {
                li title=(@&name) { (@&name) " of " (@&title) }
            }
        }
        @if let Some(owner) = &owner {
            p { (@&owner) }
        }
        @for rank in &ranks {
            @match rank {
                Rank::Named(rank) => b { (@&rank) }
                Rank::Unranked => i { "none" }
            }
        }
        @let mut remaining = names.iter().rev();
        @while let Some(next) = remaining.next() {
            span { (@&next) }
        }
    };

    assert_eq!(
        result.render().into_inner(),
        concat!(
            "<h1>Dwalin &amp; Balin</h1>",
            r#"<ul><li title="Dwalin">Dwalin of Hall</li><li title="Balin">Balin of Hall</li></ul>"#,
            "<p>Thorin</p>",
            "<b>Elder</b><i>none</i>",
            "<span>Balin</span><span>Dwalin</span>",
        )
    );
    assert_eq!(title, "Hall");
}

#[test]
#[expect(
    clippy::unnecessary_to_owned,
    reason = "`html!` renders through an `Fn` closure, so it cannot consume `names`"
)]
fn ref_expr_can_borrow_template_local_bindings_in_component_props() {
    #[derive(Cheers)]
    struct Badge<'a> {
        label: &'a str,
    }

    impl<'a> Render for Badge<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                span { (self.label) }
            }
            .render_to(buffer);
        }
    }

    let names = ["Dwalin".to_owned(), "Balin".to_owned()];
    let result = html! {
        @for name in names.iter().cloned() {
            Badge label=(@&name);
        }
    };

    assert_eq!(
        result.render().into_inner(),
        "<span>Dwalin</span><span>Balin</span>"
    );
}

#[test]
fn ref_expr_hoists_field_names_that_match_template_local_bindings() {
    struct User {
        name: String,
    }

    let user = User {
        name: "Dwalin".to_owned(),
    };
    let result = html! {
        @for name in ["a", "b"] {
            i { (@&user.name) " " (name) }
        }
    };

    assert_eq!(
        result.render().into_inner(),
        "<i>Dwalin a</i><i>Dwalin b</i>"
    );
    assert_eq!(user.name, "Dwalin");
}

#[test]
fn ref_expr_can_borrow_bindings_of_at_subpatterns() {
    let values = [Some(7), None];
    let result = html! {
        @for value in values {
            @match value {
                _whole @ Some(inner) => b { (@&inner) }
                None => i { "none" }
            }
        }
    };

    assert_eq!(result.render().into_inner(), "<b>7</b><i>none</i>");
}

#[test]
fn template_local_bindings_do_not_leak_out_of_their_block() {
    let name = "outer".to_owned();
    let result = html! {
        @for name in ["first", "second"] {
            i { (name) }
        }
        b { (@&name) }
    };

    assert_eq!(
        result.render().into_inner(),
        "<i>first</i><i>second</i><b>outer</b>"
    );
    assert_eq!(name, "outer");
}

#[test]
fn ref_expr_keeps_outer_value_available_in_component_prop_builders() {
    #[derive(Cheers)]
    struct Feedback<'a> {
        text: &'a str,
        #[prop(default("anonymous"))]
        author: &'a str,
    }

    impl<'a> Render for Feedback<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                h3 { (self.author) }
                p { (self.text) }
            }
            .render_to(buffer);
        }
    }

    let text = "Great".to_owned();
    let author = "myypo".to_owned();
    let result = html! {
        Feedback text=(@&text) [author=(@&author)];
    };

    assert_eq!(
        result.render().into_inner(),
        r#"<h3>myypo</h3><p>Great</p>"#
    );
    assert_eq!(text, "Great");
    assert_eq!(author, "myypo");
}

#[test]
fn ref_expr_keeps_outer_value_available_in_plain_component_props() {
    struct Badge<'a> {
        label: &'a str,
    }

    impl<'a> Render for Badge<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                span { (self.label) }
            }
            .render_to(buffer);
        }
    }

    let label = "Info".to_owned();
    let result = html! {
        Badge label=(@&label);
    };

    assert_eq!(result.render().into_inner(), "<span>Info</span>");
    assert_eq!(label, "Info");
}

#[test]
fn void_elements() {
    let result = html! {
        div {
            input type="text" name="username";
            input type="password" name="password";
            input type="submit" value="Login";
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div><input type="text" name="username"><input type="password" name="password"><input type="submit" value="Login"></div>"#
    );
}

#[test]
fn opengraph_meta_property_attribute() {
    let result = html! {
        head {
            meta property="og:title" content="Cheers";
            meta property="og:type" content="website";
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<head><meta property="og:title" content="Cheers"><meta property="og:type" content="website"></head>"#
    );
}

#[test]
fn component() {
    #[derive(Cheers)]
    struct Repeater<R> {
        count: usize,
        children: R,
    }

    impl<R: Render> Render for Repeater<R> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                @for _ in 0..self.count { (self.children) }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        div {
            Repeater count=3 {
                span { "Hello, world!" }
            }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        "<div><span>Hello, world!</span><span>Hello, world!</span><span>Hello, world!</span></div>"
    );
}

#[test]
fn component_without_cheers_derive() {
    struct Card<'a, R> {
        title: &'a str,
        children: R,
    }

    impl<'a, R: Render> Render for Card<'a, R> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                section {
                    h2 { (self.title) }
                    div { (self.children) }
                }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        Card title="Welcome" {
            span { "Hello" }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<section><h2>Welcome</h2><div><span>Hello</span></div></section>"#
    );
}

#[test]
fn unindent() {
    let result = html! {
        div title="multiline\ntitle" { "in\n    out\nin" }
        "\n"
    }
    .render();

    assert_eq!(
        result.as_inner(),
        "<div title=\"multiline\ntitle\">in\n    out\nin</div>\n"
    );
}

#[test]
fn displayed_debugged() {
    #[derive(Debug)]
    struct Greeting(&'static str);

    impl Display for Greeting {
        fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
            write!(f, "Hello, {}! <script>", self.0)
        }
    }

    let result = html! {
        div { (Displayed(Greeting("World"))) }
        div { (Debugged(Greeting("World"))) }
        div { (format_args!("{:#X}", 3_735_928_559_u32)) }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        "<div>Hello, World! &lt;script&gt;</div><div>Greeting(\"World\")</div><div>0xDEADBEEF</div>"
    );
}

#[test]
fn aria() {
    let result = html! {
        div aria:label="Hello, world!" { "Hello, world!" }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div aria-label="Hello, world!">Hello, world!</div>"#
    );
}

#[test]
fn aria_multiple_attributes() {
    let result = html! {
        button aria:pressed="false" aria:label="Toggle button" aria:hidden="false" role="button" {
            "Toggle"
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<button aria-pressed="false" aria-label="Toggle button" aria-hidden="false" role="button">Toggle</button>"#
    );
}

#[test]
fn button_command_attributes() {
    let result = html! {
        button command="show-modal" commandfor="dialog" { "Open" }
        dialog id="dialog" {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<button command="show-modal" commandfor="dialog">Open</button><dialog id="dialog"></dialog>"#
    );
}

#[test]
#[cfg(feature = "mathml")]
fn mathml() {
    let result = html! {
        math {
            mi { "x" }
            mo { "+" }
            mn { "1" }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        "<math><mi>x</mi><mo>+</mo><mn>1</mn></math>"
    );
}

#[test]
fn svg_embedded_in_html() {
    let result = html! {
        div {
            svg width="100" height="100" {
                circle cx="50" cy="50" r="40" fill="red";
            }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div><svg width="100" height="100"><circle cx="50" cy="50" r="40" fill="red"/></svg></div>"#
    );
}

#[test]
fn svg_root_self_closing_children() {
    let result = html! {
        svg viewBox="0 0 100 100" {
            rect x="10" y="10" width="80" height="80";
            line x1="0" y1="0" x2="100" y2="100" stroke="black";
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<svg viewBox="0 0 100 100"><rect x="10" y="10" width="80" height="80"/><line x1="0" y1="0" x2="100" y2="100" stroke="black"/></svg>"#
    );
}

#[test]
fn svg_nested_children() {
    let result = html! {
        div {
            svg viewBox="0 0 200 200" {
                g transform="translate(10,10)" {
                    circle cx="50" cy="50" r="40";
                }
            }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div><svg viewBox="0 0 200 200"><g transform="translate(10,10)"><circle cx="50" cy="50" r="40"/></g></svg></div>"#
    );
}

#[test]
fn svg_root_xmlns_attribute_in_html_mode() {
    let result = html! {
        svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" {
            circle cx="5" cy="5" r="4";
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"/></svg>"#
    );
}

#[test]
fn svg_foreign_object_switches_back_to_html() {
    let result = html! {
        svg width="200" height="200" {
            foreignObject x="10" y="10" width="180" height="180" {
                div {
                    p { "Hello from HTML inside SVG" }
                    input type="text";
                }
            }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<svg width="200" height="200"><foreignObject x="10" y="10" width="180" height="180"><div><p>Hello from HTML inside SVG</p><input type="text"></div></foreignObject></svg>"#
    );
}

#[test]
fn toggles() {
    let option_some = Some("value");

    let result = html! {
        input id=[option_some] type="checkbox" checked;
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<input id="value" type="checkbox" checked>"#
    );
}

#[test]
fn html_macro_supports_self_paths_in_impls() {
    struct Page;

    impl Page {
        fn label() -> &'static str {
            "self path"
        }

        fn view() -> impl Render {
            html! {
                (Self::label())
            }
        }
    }

    assert_eq!(Page::view().render().into_inner(), "self path");
}

#[test]
fn html_macro_supports_generic_type_paths() {
    #[derive(Default)]
    struct GenericValue;

    impl Render for GenericValue {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            "generic path".render_to(buffer);
        }
    }

    fn render_default<T>() -> impl Render
    where
        T: Default + Render,
    {
        html! {
            (T::default())
        }
    }

    fn render_default_qualified<T>() -> impl Render
    where
        T: Default + Render,
    {
        html! {
            (<T as Default>::default())
        }
    }

    assert_eq!(
        render_default::<GenericValue>().render().into_inner(),
        "generic path"
    );
    assert_eq!(
        render_default_qualified::<GenericValue>()
            .render()
            .into_inner(),
        "generic path"
    );
}

#[derive(Cheers)]
struct Base<T> {
    children: T,
}

impl<T: Render> Render for Base<T> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        html! {
            Doctype;
            html {
                head {
                    Scripts;
                }
                body {
                    main { (self.children) }
                }
            }
        }
        .render_to(buffer);
    }
}

async fn next_axum_chunk(body: &mut axum::body::BodyDataStream) -> String {
    use futures::StreamExt;

    let ch = body
        .next()
        .await
        .expect("body stream should yield a chunk")
        .expect("body chunk should be readable");
    String::from_utf8(ch.to_vec()).expect("body chunk should be valid UTF-8")
}

#[tokio::test]
async fn page_is_rendered() {
    async fn main_page() -> impl IntoResponse {
        html! {
            Base {
                article {
                    p { "Data" }
                }
            }
        }
    }

    let result = main_page().await;
    let result = read_axum_body(result).await;
    assert!(
        result.contains(r#"<article><p>Data</p></article>"#),
        "{result}"
    );
}

#[tokio::test]
async fn ref_expr_can_borrow_async_leading_let_bindings() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            Base {
                @async {
                    @let data = async { "Here!".to_owned() }.await;
                    div { (@&data) }
                } @else {
                    div { "Wait for it..." }
                }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();
    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Wait for it..."), "{got}");
    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>Here!</div>"), "{got}");
}

#[tokio::test]
async fn page_async_block_is_streamed() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            Base {
                article {
                    @async {
                        @let data = async { "Here!" };
                        div { (data.await) }
                    } @else {
                        div {
                            "Wait for it..."
                            p {}
                        }
                    }
                }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();
    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Wait for it..."), "{got}");
    let key = got
        .split("data-ssr=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("async fallback should contain a data-ssr key")
        .to_owned();
    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>Here!</div>"), "{got}");
    assert!(got.contains(&format!(r#"data-ssr="{key}-t""#)), "{got}");
    assert!(got.contains(&format!("__ssrStream('{key}')")), "{got}");
}

#[tokio::test]
async fn whitespace_separated_async_blocks_get_distinct_ssr_keys() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            @async {
                div { "First" }
            } @else {
                p { "Loading first" }
            }
            @async {
                div { "Second" }
            } @else {
                p { "Loading second" }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();
    let got = next_axum_chunk(&mut result).await;
    let keys = got
        .split("data-ssr=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect::<std::collections::BTreeSet<_>>();

    assert_eq!(keys.len(), 2, "{got}");
}

#[tokio::test]
async fn nested_async_can_use_outer_async_let_binding() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            @async {
                @let data = async { "outer data" }.await;
                @async {
                    div { (data) }
                } @else {
                    div { "Inner loading..." }
                }
            } @else {
                div { "Outer loading..." }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Outer loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Inner loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>outer data</div>"), "{got}");
}

#[tokio::test]
async fn nested_async_inside_component_body_can_use_outer_binding() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            @async {
                @let data = async { "component data" }.await;
                Base {
                    @async {
                        div { (data) }
                    } @else {
                        div { "Inner loading..." }
                    }
                }
            } @else {
                div { "Outer loading..." }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Outer loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Inner loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>component data</div>"), "{got}");
}

#[tokio::test]
async fn nested_async_can_use_enclosing_for_binding() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            @async {
                @for data in ::std::iter::once("loop data") {
                    @async {
                        div { (data) }
                    } @else {
                        div { "Inner loading..." }
                    }
                }
            } @else {
                div { "Outer loading..." }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Outer loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Inner loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>loop data</div>"), "{got}");
}

#[tokio::test]
async fn nested_async_collector_is_scoped_before_later_awaits() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            @async {
                @async {
                    div { "first data" }
                } @else {
                    div { "First loading..." }
                }
                @let later = async { "later data" }.await;
                @async {
                    div { (later) }
                } @else {
                    div { "Second loading..." }
                }
            } @else {
                div { "Outer loading..." }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Outer loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("First loading..."), "{got}");
    assert!(got.contains("Second loading..."), "{got}");

    let got = format!(
        "{}{}",
        next_axum_chunk(&mut result).await,
        next_axum_chunk(&mut result).await
    );
    assert!(got.contains("<div>first data</div>"), "{got}");
    assert!(got.contains("<div>later data</div>"), "{got}");
}

#[tokio::test]
async fn async_leading_let_borrow_dependency_renders() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            @async {
                @let owner = String::from("borrowed data");
                @let borrow = owner.as_str();
                div { (borrow) }
            } @else {
                div { "Loading..." }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("Loading..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>borrowed data</div>"), "{got}");
}

async fn all_axum_chunks(response: impl IntoResponse) -> Vec<String> {
    use futures::StreamExt;

    let mut body = response.into_response().into_body().into_data_stream();
    let mut chunks = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.expect("body chunk should be readable");
        chunks.push(String::from_utf8(chunk.to_vec()).expect("body chunk should be valid UTF-8"));
    }
    chunks
}

/// Keys of rendered `@async` fallbacks, in document order. With async islands enabled, the island
/// wrapper repeats its fallback's key.
fn fallback_ssr_keys(html: &str) -> Vec<&str> {
    let mut keys = Vec::new();
    for key in html
        .split("data-ssr=\"")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .filter(|key| !key.ends_with("-t") && !key.ends_with("-s"))
    {
        if keys.last() != Some(&key) {
            keys.push(key);
        }
    }
    keys
}

#[tokio::test]
async fn async_inside_for_streams_once_per_iteration() {
    let chunks = all_axum_chunks(html! {
        @for id in 0..3_u32 {
            @async {
                div { "item " (id) }
            } @else {
                p { "Loading " (id) }
            }
        }
    })
    .await;

    let keys = fallback_ssr_keys(&chunks[0]);
    assert_eq!(
        keys.iter().collect::<std::collections::BTreeSet<_>>().len(),
        3,
        "{chunks:?}"
    );

    assert_eq!(chunks.len(), 4, "{chunks:?}");
    for (id, key) in keys.iter().enumerate() {
        let chunk = chunks[1..]
            .iter()
            .find(|chunk| chunk.contains(&format!("<div>item {id}</div>")))
            .unwrap_or_else(|| panic!("missing stream for item {id}: {chunks:?}"));
        assert!(chunk.contains(&format!(r#"data-ssr="{key}-t""#)), "{chunk}");
        assert!(chunk.contains(&format!("__ssrStream('{key}')")), "{chunk}");
    }
}

#[tokio::test]
async fn async_in_unrendered_branch_is_not_started() {
    let started = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&started);
    let show = false;

    let chunks = all_axum_chunks(html! {
        @if show {
            @async {
                @let () = flag.store(true, Ordering::SeqCst);
                div { "Loaded" }
            } @else {
                p { "Loading" }
            }
        }
    })
    .await;

    assert_eq!(chunks.len(), 1, "{chunks:?}");
    assert!(!chunks[0].contains("Loading"), "{chunks:?}");
    assert!(!started.load(Ordering::SeqCst));
}

#[tokio::test]
async fn async_in_rendered_branch_can_move_outer_future() {
    let data = async { String::from("moved data") };
    let show = true;

    let chunks = all_axum_chunks(html! {
        Base {
            @if show {
                @async {
                    @let data = data.await;
                    div { (data) }
                } @else {
                    p { "Loading" }
                }
            }
        }
    })
    .await;

    assert!(chunks[0].contains("Loading"), "{chunks:?}");
    assert_eq!(chunks.len(), 2, "{chunks:?}");
    assert!(chunks[1].contains("<div>moved data</div>"), "{chunks:?}");
}

#[tokio::test]
async fn async_moving_outer_future_ignores_names_that_are_not_binding_uses() {
    let loaded = async { String::from("moved data") };

    let chunks = all_axum_chunks(html! {
        @let id = "page";
        @let data = "template data";
        Base {
            p id=(id) { (data) }
            @async {
                @let data = loaded.await;
                div id="loaded" { (data) }
            } @else {
                p { "Loading" }
            }
        }
    })
    .await;

    assert!(chunks[0].contains("template data"), "{chunks:?}");
    assert_eq!(chunks.len(), 2, "{chunks:?}");
    assert!(
        chunks[1].contains("<div id=\"loaded\">moved data</div>"),
        "{chunks:?}"
    );
}

#[tokio::test]
async fn nested_async_can_move_a_value_its_parent_body_uses() {
    let text = String::from("abc");

    let chunks = all_axum_chunks(html! {
        @async {
            p { (text.len()) }
            @async {
                div { (text) }
            } @else {
                p { "Loading inner" }
            }
        } @else {
            p { "Loading outer" }
        }
    })
    .await;

    assert_eq!(chunks.len(), 3, "{chunks:?}");
    assert!(chunks[1].contains("<p>3</p>"), "{chunks:?}");
    assert!(chunks[2].contains("<div>abc</div>"), "{chunks:?}");
}

#[tokio::test]
async fn async_detects_bindings_used_through_macro_ranges_and_width_captures() {
    let chunks = all_axum_chunks(html! {
        @let n = 3_u32;
        @let w = 4_usize;
        @async {
            div { (format!("{:?}", (0..n).collect::<Vec<_>>())) }
            span { (format!("[{:>w$}]", "a")) }
        } @else {
            p { "Loading" }
        }
    })
    .await;

    assert_eq!(chunks.len(), 2, "{chunks:?}");
    assert!(chunks[1].contains("[0, 1, 2]"), "{chunks:?}");
    assert!(chunks[1].contains("[   a]"), "{chunks:?}");
}

#[derive(Cheers)]
struct RendersChildrenSeparately<T> {
    children: T,
}

impl<T: Render> Render for RendersChildrenSeparately<T> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let mut children = Buffer::new();
        self.children.render_to(&mut children);
        // XSS SAFETY: `children` holds markup rendered by `Render`
        buffer
            .dangerously_get_string()
            .push_str(&children.rendered().into_inner());
    }
}

#[tokio::test]
async fn async_in_children_rendered_into_another_buffer_streams() {
    let chunks = all_axum_chunks(html! {
        RendersChildrenSeparately {
            @async {
                div { (async { "streamed" }.await) }
            } @else {
                p { "Loading" }
            }
        }
    })
    .await;

    assert!(chunks[0].contains("Loading"), "{chunks:?}");
    assert_eq!(chunks.len(), 2, "{chunks:?}");
    assert!(chunks[1].contains("<div>streamed</div>"), "{chunks:?}");
}

#[tokio::test]
async fn async_can_use_if_let_and_match_bindings() {
    let name = Some("if-let data");
    let count = 2_u32;

    let chunks = all_axum_chunks(html! {
        @if let Some(name) = name {
            @async {
                div { (name) }
            } @else {
                p { "Loading name" }
            }
        }
        @match count {
            n @ 1.. => @async {
                div { "count " (n) }
            } @else {
                p { "Loading count" }
            },
            _ => {}
        }
    })
    .await;

    let streamed = chunks[1..].concat();
    assert_eq!(chunks.len(), 3, "{chunks:?}");
    assert!(streamed.contains("<div>if-let data</div>"), "{chunks:?}");
    assert!(streamed.contains("<div>count 2</div>"), "{chunks:?}");
}

#[tokio::test]
async fn async_detects_bindings_used_through_format_captures() {
    let chunks = all_axum_chunks(html! {
        @for item in ["a", "b"] {
            @async {
                div { (format!("item {item}")) }
            } @else {
                p { "Loading" }
            }
        }
    })
    .await;

    let streamed = chunks[1..].concat();
    assert!(streamed.contains("<div>item a</div>"), "{chunks:?}");
    assert!(streamed.contains("<div>item b</div>"), "{chunks:?}");
}

#[tokio::test]
async fn nested_async_in_repeated_parent_gets_distinct_keys() {
    let chunks = all_axum_chunks(html! {
        @for id in 0..2_u32 {
            @async {
                @async {
                    div { "inner " (id) }
                } @else {
                    p { "Inner loading" }
                }
            } @else {
                p { "Outer loading" }
            }
        }
    })
    .await;

    let all = chunks.concat();
    let keys = fallback_ssr_keys(&all);
    assert_eq!(
        keys.iter().collect::<std::collections::BTreeSet<_>>().len(),
        4,
        "{chunks:?}"
    );
    assert!(all.contains("<div>inner 0</div>"), "{chunks:?}");
    assert!(all.contains("<div>inner 1</div>"), "{chunks:?}");
}

#[cfg(all(debug_assertions, feature = "subsecond"))]
#[tokio::test]
async fn async_block_gets_hot_root_without_cached_syntax() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            Base {
                article {
                    @async {
                        @let data = async { String::from("Here!") }.await;
                        div { (data.as_str()) }
                    } @else {
                        div { "Wait for it..." }
                    }
                }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();
    let got = next_axum_chunk(&mut result).await;
    let key = got
        .split("data-cheers-async-root=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("async fallback should contain a hot async root key")
        .to_owned();
    assert!(got.contains("Wait for it..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>Here!</div>"), "{got}");

    let islands = cheers::__internal::async_islands::render(std::slice::from_ref(&key));
    assert!(
        islands.is_empty(),
        "data-dependent async blocks should not retain resolved values implicitly"
    );

    let response = cheers_router()
        .oneshot(
            axum::http::Request::post("/cheers/async-islands/render")
                .header("host", "127.0.0.1:8080")
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::json!({ "keys": [key.clone()] }).to_string(),
                ))
                .expect("request should build"),
        )
        .await
        .expect("async island endpoint should respond");
    assert_eq!(response.status(), StatusCode::OK);
    let body = read_axum_body(response).await;
    assert!(body.contains("\"islands\""), "{body}");
    assert!(!body.contains("<div>Here!</div>"), "{body}");
}

#[cfg(all(debug_assertions, feature = "subsecond"))]
#[tokio::test]
async fn async_block_registers_static_hot_render_continuation() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            Base {
                article {
                    @async {
                        @let _data = async { String::from("loaded") }.await;
                        div { "Ready!" }
                    } @else {
                        div { "Wait for it..." }
                    }
                }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();
    let got = next_axum_chunk(&mut result).await;
    let key = got
        .split("data-cheers-async-root=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("async fallback should contain a hot async root key")
        .to_owned();
    assert!(got.contains("Wait for it..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>Ready!</div>"), "{got}");

    let islands = cheers::__internal::async_islands::render(std::slice::from_ref(&key));
    assert_eq!(islands.len(), 1);
    assert_eq!(islands[0].0, key);
    assert_eq!(islands[0].1, "<div>Ready!</div>");
}

#[cfg(all(debug_assertions, feature = "subsecond"))]
#[tokio::test]
async fn async_block_with_dynamic_control_flow_does_not_register_hot_render_continuation() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        html! {
            Base {
                article {
                    @async {
                        @let _data = async { String::from("loaded") }.await;
                        @for label in ["Ready!", "Really ready!"].iter() {
                            div { (label) }
                        }
                    } @else {
                        div { "Wait for it..." }
                    }
                }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();
    let got = next_axum_chunk(&mut result).await;
    let key = got
        .split("data-cheers-async-root=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("async fallback should contain a hot async root key")
        .to_owned();
    assert!(got.contains("Wait for it..."), "{got}");

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>Ready!</div>"), "{got}");
    assert!(got.contains("<div>Really ready!</div>"), "{got}");

    let islands = cheers::__internal::async_islands::render(std::slice::from_ref(&key));
    assert!(
        islands.is_empty(),
        "dynamic async render bodies should not be treated as syntactically static hot islands"
    );
}

#[cfg(all(debug_assertions, feature = "subsecond"))]
#[tokio::test]
async fn async_block_with_outer_capture_does_not_register_hot_render_continuation() {
    async fn main_page() -> cheers::prelude::AsyncLazy<impl AsyncRender> {
        let title = String::from("Title: ");

        html! {
            Base {
                article {
                    @async {
                        @let data = async { String::from("Here!") }.await;
                        div { (title.as_str()) (data.as_str()) }
                    } @else {
                        div { "Wait for it..." }
                    }
                }
            }
        }
    }

    let mut result = main_page()
        .await
        .into_response()
        .into_body()
        .into_data_stream();
    let got = next_axum_chunk(&mut result).await;
    let key = got
        .split("data-cheers-async-root=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("async fallback should contain a hot async root key")
        .to_owned();

    let got = next_axum_chunk(&mut result).await;
    assert!(got.contains("<div>Title: Here!</div>"), "{got}");

    let islands = cheers::__internal::async_islands::render(std::slice::from_ref(&key));
    assert!(
        islands.is_empty(),
        "async blocks that capture outer locals should not register hot render continuations"
    );
}

#[derive(Cheers)]
struct ScopedSignalProbe {
    #[id]
    id: u32,
}

impl ScopedSignalProbe {
    fn render_signals(&self) -> String {
        scoped_signal!(signal_toggle);
        scoped_signal!(signal_typed: bool);
        html! {
            div !on_interval("@get('/')") {}
            p !signals(signal_toggle: true, signal_typed: false) {}
        }
        .render()
        .into_inner()
    }
}

#[test]
fn scoped_signal_hash() {
    let first_rendered = ScopedSignalProbe { id: 7 }.render_signals();
    let second_rendered = ScopedSignalProbe { id: 8 }.render_signals();

    let prefix = r#"<div data-on-interval="@get('/')"></div><p data-signals="{_signal_toggle"#;
    let (first_toggle_hash, rest) = first_rendered
        .strip_prefix(prefix)
        .and_then(|rest| rest.split_once(":true,_signal_typed"))
        .expect(&first_rendered);
    let (first_typed_hash, suffix) = rest.split_once(r#":false}"></p>"#).expect(&first_rendered);

    assert!(!first_toggle_hash.is_empty() && first_toggle_hash.chars().all(|c| c.is_ascii_digit()));
    assert!(!first_typed_hash.is_empty() && first_typed_hash.chars().all(|c| c.is_ascii_digit()));
    assert_ne!(first_toggle_hash, first_typed_hash);
    assert!(suffix.is_empty(), "unexpected trailing output: {suffix}");

    let (second_toggle_hash, _) = second_rendered
        .strip_prefix(prefix)
        .and_then(|rest| rest.split_once(":true,_signal_typed"))
        .expect(&second_rendered);

    assert_ne!(first_toggle_hash, second_toggle_hash);
}

#[derive(Cheers)]
struct ScopedSignalWithoutId;

impl ScopedSignalWithoutId {
    fn render_signals(&self) -> String {
        scoped_signal!(signal_open: bool);
        html! {
            p !signals(signal_open: true) {}
        }
        .render()
        .into_inner()
    }
}

#[test]
fn scoped_signal_works_without_generated_ids() {
    let rendered = ScopedSignalWithoutId.render_signals();

    assert!(rendered.starts_with(r#"<p data-signals="{_signal_open"#));
    assert!(rendered.ends_with(r#":true}"></p>"#));
}

#[test]
fn svg_accepts_xml_namespaced_attributes() {
    assert_eq!(
        svg! { svg xml:lang="en" { text xml:space="preserve" { "a  b" } } }
            .render()
            .as_inner(),
        r#"<svg xml:lang="en"><text xml:space="preserve">a  b</text></svg>"#
    );
    assert_eq!(
        html! { svg xml:lang="en" { text xml:space="preserve" { "a  b" } } }
            .render()
            .as_inner(),
        r#"<svg xml:lang="en"><text xml:space="preserve">a  b</text></svg>"#
    );
}

mod caller_names {
    use cheers::prelude::*;

    mod aria {
        pub const NAME: &str = "aria";
    }
    mod data {
        pub const NAME: &str = "data";
    }
    mod xml {
        pub const NAME: &str = "xml";
    }
    struct GlobalAttributes;
    impl GlobalAttributes {
        const NAME: &str = "trait";
    }

    #[test]
    fn are_not_shadowed_by_validation_items() {
        assert_eq!(
            html! {
                p title=(aria::NAME) { (data::NAME) (xml::NAME) (GlobalAttributes::NAME) }
            }
            .render()
            .as_inner(),
            r#"<p title="aria">dataxmltrait</p>"#
        );
        assert_eq!(
            svg! { text { (aria::NAME) (data::NAME) (xml::NAME) } }
                .render()
                .as_inner(),
            "<text>ariadataxml</text>"
        );
    }

    #[tokio::test]
    async fn are_not_shadowed_in_async_blocks() {
        let rendered = html! {
            @async {
                @let name = async { data::NAME }.await;
                p { (name) (aria::NAME) (xml::NAME) }
            } @else {
                p { (data::NAME) }
            }
        };
        let body = axum::body::to_bytes(
            axum::response::IntoResponse::into_response(rendered).into_body(),
            usize::MAX,
        )
        .await
        .expect("body should stream");

        assert!(String::from_utf8_lossy(&body).contains("<p>dataariaxml</p>"));
    }
}

#[test]
fn svg_macro_foreign_object_switches_back_to_html() {
    let result = svg! {
        svg width="200" height="200" {
            foreignObject x="10" y="10" width="180" height="180" {
                div {
                    p { "Hello from HTML inside SVG" }
                    input type="text";
                }
            }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<svg width="200" height="200"><foreignObject x="10" y="10" width="180" height="180"><div><p>Hello from HTML inside SVG</p><input type="text"></div></foreignObject></svg>"#
    );
}

#[test]
fn svg_ref_expr_captures_by_reference() {
    let label = String::from("Icon");

    let result = svg! {
        svg viewBox="0 0 16 16" {
            title { (@&label) }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<svg viewBox="0 0 16 16"><title>Icon</title></svg>"#
    );
    assert_eq!(label, "Icon");
}

#[test]
fn svg_supports_fragments() {
    let result = svg! {
        circle cx="50" cy="50" r="40";
    }
    .render();

    assert_eq!(result.as_inner(), r#"<circle cx="50" cy="50" r="40"/>"#);
}

#[tokio::test]
async fn async_can_render_concurrently_in_order() {
    struct SyncPrimitives {
        barrier: Arc<Barrier>,
        mutex_a: Arc<Mutex<()>>,
        mutex_b: Arc<Mutex<()>>,
        mutex_c: Arc<Mutex<()>>,
    }

    async fn test_page(
        user: String,
        title: String,
        content: String,
        outages_today: i32,
        sync: SyncPrimitives,
    ) -> AsyncLazy<impl AsyncRender> {
        let post_html = {
            let barrier = sync.barrier.clone();
            let mutex_a = sync.mutex_a.clone();
            let mutex_b = sync.mutex_b.clone();
            async move {
                let _guard_a = mutex_a.lock().await;
                barrier.wait().await;
                let _guard_b = mutex_b.lock().await;
                format!("Title: {} Content: {}", title, content)
            }
        };
        let status_data = {
            let barrier = sync.barrier.clone();
            let mutex_a = sync.mutex_a.clone();
            let mutex_c = sync.mutex_c.clone();
            async move {
                let _guard_c = mutex_c.lock().await;
                barrier.wait().await;
                let _guard_a = mutex_a.lock().await;
                outages_today.to_string()
            }
        };

        html! {
            body {
                "Home of "
                (user)
                "Latest post:"
                @async {
                    div { (post_html.await) }
                } @else {
                    div { "Loading post..." }
                }
                "Status:"
                @async { (status_data.await) } @else {
                    div { "Loading status..." }
                }
            }
        }
    }

    let user = "myypo".to_owned();
    let title = "Hello".to_owned();
    let content = "World".to_owned();
    let outages_today = 1;

    let barrier = Arc::new(Barrier::new(2));

    let mutex_a = Arc::new(Mutex::new(()));
    let mutex_b = Arc::new(Mutex::new(()));
    let mutex_c = Arc::new(Mutex::new(()));

    let h = test_page(
        user,
        title.clone(),
        content.clone(),
        outages_today,
        SyncPrimitives {
            barrier,
            mutex_a,
            mutex_b,
            mutex_c,
        },
    )
    .await;

    let h = h.into_response();
    let mut h = h.into_body().into_data_stream();
    tokio::time::timeout(Duration::from_secs(1), async {
        next_axum_chunk(&mut h).await;
        next_axum_chunk(&mut h).await;
        next_axum_chunk(&mut h).await;
    })
    .await
    .expect("deadlock");
}

#[test]
fn component_dotdot_default() {
    #[derive(Default)]
    struct Feedback<'a> {
        name: Option<&'a str>,
        text: &'a str,
    }

    impl<'a> Render for Feedback<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                @if let Some(name) = self.name {
                    h3 { (name) }
                } @else {}
                p { (self.text) }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        Feedback text="Great" ..;
    }
    .render();

    assert_eq!(result.as_inner(), r#"<p>Great</p>"#);
}

#[test]
fn component_default_prop_without_override() {
    #[derive(Cheers)]
    struct Feedback<'a> {
        text: &'a str,
        #[prop(default("anonymous"))]
        author: &'a str,
    }

    impl<'a> Render for Feedback<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                h3 { (self.author) }
                p { (self.text) }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        Feedback text="Great" [];
    }
    .render();

    assert_eq!(result.as_inner(), r#"<h3>anonymous</h3><p>Great</p>"#);
}

#[test]
fn component_default_prop_with_override() {
    #[derive(Cheers)]
    struct Feedback<'a> {
        text: &'a str,
        #[prop(default("anonymous"))]
        author: &'a str,
    }

    impl<'a> Render for Feedback<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                h3 { (self.author) }
                p { (self.text) }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        Feedback text="Great" [author="myypo"];
    }
    .render();

    assert_eq!(result.as_inner(), r#"<h3>myypo</h3><p>Great</p>"#);
}

#[test]
fn component_default_prop_with_children() {
    #[derive(Cheers)]
    struct Card<'a, R> {
        title: &'a str,
        #[prop(default("note"))]
        kind: &'a str,
        children: R,
    }

    impl<'a, R: Render> Render for Card<'a, R> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                section {
                    h2 { (self.title) }
                    p { (self.kind) }
                    div { (self.children) }
                }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        Card title="Greetings" [kind="warning"] {
            span { "Hello" }
        }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<section><h2>Greetings</h2><p>warning</p><div><span>Hello</span></div></section>"#
    );
}

#[test]
fn component_required_props_can_be_out_of_order() {
    #[derive(Cheers)]
    struct Pair<'a> {
        a: &'a str,
        b: &'a str,
    }

    impl<'a> Render for Pair<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                p { (self.a) "-" (self.b) }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        Pair b="B" a="A";
    }
    .render();

    assert_eq!(result.as_inner(), r#"<p>A-B</p>"#);
}

#[test]
fn component_default_prop_with_filtered_where_clause() {
    #[derive(Cheers)]
    struct Message<T, U>
    where
        U: Clone,
    {
        value: T,
        #[prop(default(None))]
        extra: Option<U>,
    }

    impl<T, U> Render for Message<T, U>
    where
        T: Display,
        U: Clone + Display,
    {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let extra = self
                .extra
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "none".to_string());

            html! {
                p { (self.value.to_string()) " / " (extra) }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        Message value=1 [extra=(Some("bonus"))];
    }
    .render();

    assert_eq!(result.as_inner(), r#"<p>1 / bonus</p>"#);
}

#[test]
fn component_default_prop_can_use_old_builder_method_names() {
    #[derive(Cheers)]
    struct BuilderNames<'a> {
        #[prop(default("one"))]
        build: &'a str,
        #[prop(default("two"))]
        build_with_children: &'a str,
    }

    impl<'a> Render for BuilderNames<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                p { (self.build) ":" (self.build_with_children) }
            }
            .render_to(buffer);
        }
    }

    let result = html! {
        BuilderNames [build="left" build_with_children="right"];
    }
    .render();

    assert_eq!(result.as_inner(), r#"<p>left:right</p>"#);
}

#[test]
fn component_default_only_props() {
    #[derive(Cheers)]
    struct Badge<'a> {
        #[prop(default("info"))]
        kind: &'a str,
    }

    impl<'a> Render for Badge<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            html! {
                span { (self.kind) }
            }
            .render_to(buffer);
        }
    }

    let default_result = html! {
        Badge [];
    }
    .render();

    let overridden_result = html! {
        Badge [kind="warning"];
    }
    .render();

    assert_eq!(default_result.as_inner(), r#"<span>info</span>"#);
    assert_eq!(overridden_result.as_inner(), r#"<span>warning</span>"#);
}

#[test]
fn ids_with_id() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[id("number")]
    #[id("location")]
    struct House<'a> {
        #[id]
        id: u32,
        city: &'a str,
        street: &'a str,
    }

    impl<'a> House<'a> {
        fn assert_ids(&self) {
            let HouseIds {
                id,
                id_number,
                id_location,
            } = self.ids();

            assert_eq!(id.to_string(), "house-7");
            assert_eq!(id_number.to_string(), "house-7-number");
            assert_eq!(id_location.to_string(), "house-7-location");
        }
    }

    let instance_id = 7;
    assert_eq!(House::id(instance_id).to_string(), "house-7");
    assert_eq!(House::id_number(instance_id).to_string(), "house-7-number");
    assert_eq!(
        House::id_location(instance_id).to_string(),
        "house-7-location"
    );

    let house = House {
        id: 7,
        city: "whatever",
        street: "it is",
    };

    house.assert_ids();
}

#[test]
fn static_base_id() {
    #[derive(Cheers)]
    #[id]
    struct Panel;

    impl Panel {
        fn assert_ids(&self) {
            let PanelIds { id } = self.ids();
            assert_eq!(id.to_string(), "panel");
        }
    }

    assert_eq!(Panel::id().to_string(), "panel");
    Panel.assert_ids();
}

#[test]
fn id_without_id() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[id("name")]
    #[id("price")]
    struct Steak<'a, M> {
        name: &'a str,
        dollars: M,
        cents: M,
    }

    impl<'a, M> Steak<'a, M> {
        fn assert_ids(&self) {
            let SteakIds {
                id,
                id_name,
                id_price,
            } = self.ids();

            assert_eq!(id.to_string(), "steak");
            assert_eq!(id_name.to_string(), "steak-name");
            assert_eq!(id_price.to_string(), "steak-price");
        }
    }

    assert_eq!(Steak::<i32>::id().to_string(), "steak");
    assert_eq!(Steak::<i32>::id_name().to_string(), "steak-name");
    assert_eq!(Steak::<i32>::id_price().to_string(), "steak-price");

    let steak = Steak {
        name: "porter",
        dollars: 10,
        cents: 99,
    };

    steak.assert_ids();
}

#[test]
fn data_indicator() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Something {
        #[signal]
        fetching: bool,
    }

    let fetching = Something::signal_fetching();
    let result = html! {
        button !indicator(fetching) !json_signals {}
        div !show({ "!" (fetching) " || true" }, initially: true) { "Loaded!" }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<button data-indicator="_something['fetching']" data-json-signals></button><div data-show="!$_something['fetching'] || true">Loaded!</div>"#
    );
}

#[test]
fn data_text_escapes_rust_strings_for_js_and_html() {
    let value = "hi \"there\" <tag> & more\n\u{2028}\u{2029}\\ 'done'";

    let result = html! {
        div !text(value) {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        "<div data-text=\"'hi &quot;there&quot; &lt;tag&gt; &amp; more\\n\\u2028\\u2029\\\\ \\\'done\\\''\"></div>"
    );
}

#[test]
fn data_signals() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Counter {
        #[signal]
        count: i32,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Other {
        #[signal]
        value: i32,
    }

    let count = Counter::signal_count();
    let value = Other::signal_value();

    let multiple_nested = html! {
        div !signals((@&count): 5, (@&value): 100) !text((@&count)) {}
    }
    .render();

    assert_eq!(
        multiple_nested.as_inner(),
        r#"<div data-signals="{_counter:{count:5},_other:{value:100}}" data-text="$_counter['count']"></div>"#
    );
}

#[test]
fn data_signals_merge_signals_sharing_a_root() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Pair {
        #[signal]
        a: i32,
        #[signal]
        b: i32,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Other {
        #[signal]
        value: i32,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Row {
        #[id]
        id: String,
        #[signal]
        open: bool,
        #[signal]
        loaded: bool,
    }

    let a = Pair::signal_a();
    let b = Pair::signal_b();
    let value = Other::signal_value();

    let interleaved = html! {
        div !signals((@&a): 1, (@&value): 100, (@&b): 2) {}
    }
    .render();
    assert_eq!(
        interleaved.as_inner(),
        r#"<div data-signals="{_pair:{a:1,b:2},_other:{value:100}}"></div>"#
    );

    let first_open = Row::signal_open("x.y".to_owned());
    let first_loaded = Row::signal_loaded("x.y".to_owned());
    let second_open = Row::signal_open("z".to_owned());
    let dynamic = html! {
        div !signals(
            (@&first_open): true,
            (@&second_open): false,
            (@&first_loaded): false,
        ) {}
    }
    .render();
    assert_eq!(
        dynamic.as_inner(),
        r#"<div data-signals="{_row:{'x.y':{open:true,loaded:false},z:{open:false}}}"></div>"#
    );
}

#[test]
fn data_signals_and_computed_merge_repeated_attributes_on_one_element() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Pair {
        #[signal]
        a: i32,
        #[signal]
        b: i32,
        #[signal]
        c: i32,
        #[signal]
        d: i32,
    }

    let a = Pair::signal_a();
    let b = Pair::signal_b();
    let c = Pair::signal_c();
    let d = Pair::signal_d();

    let rendered = html! {
        div
            !signals((@&a): 1)
            !computed((@&c): { "1" })
            !signals[ifmissing]((@&a): 3)
            !signals((@&b): 2)
            !computed((@&d): { "2" })
        {}
    }
    .render();
    assert_eq!(
        rendered.as_inner(),
        r#"<div data-signals="{_pair:{a:1,b:2}}" data-computed="{_pair:{c:()=>1,d:()=>2}}" data-signals__ifmissing="{_pair:{a:3}}"></div>"#
    );
}

#[test]
fn data_computed_without_entries_renders_nothing() {
    let rendered = html! { div !computed() {} }.render();
    assert_eq!(rendered.as_inner(), "<div></div>");
}

#[test]
fn data_signals_render_vecs_as_js_arrays() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Example {
        #[signal]
        values: Vec<String>,
    }

    let result = html! {
        div !signals(Example::signal_values(): vec!["bar".to_owned(), "baz".to_owned()]) {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div data-signals="{_example:{values:['bar','baz']}}"></div>"#
    );
}

#[test]
fn option_renders_nothing_for_none_in_html_and_attributes() {
    let none: Option<&str> = None;
    let some = Some("x");

    let result = html! {
        p title=(none) { (none) }
        p title=(some) { (some) }
    }
    .render();

    assert_eq!(result.as_inner(), r#"<p title=""></p><p title="x">x</p>"#);
}

#[test]
fn optional_datastar_fragment_renders_through_ok_or_unit() {
    let guard = datastar_source! { "confirm('Sure?') && " };
    let render = |guard: Option<_>| {
        html! {
            button !on:click({ (guard.ok_or(())) "@post('/x')" }) {}
        }
        .render()
        .into_inner()
    };

    assert_eq!(
        render(Some(&guard)),
        r#"<button data-on:click="confirm('Sure?') &amp;&amp; @post('/x')"></button>"#
    );
    assert_eq!(
        render(None),
        r#"<button data-on:click="@post('/x')"></button>"#
    );
}

#[test]
fn data_style() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Options {
        #[signal]
        hiding: bool,
    }

    let hiding = Options::signal_hiding();
    let name = "color";
    let result = html! {
        pre !style("display": { (hiding) " ? 'none' : 'flex'" }, name: "'red'") {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<pre data-style="{'display':$_options['hiding'] ? 'none' : 'flex','color':'red'}"></pre>"#
    )
}

#[test]
fn security_repro_dynamic_datastar_style_key_should_be_quoted() {
    let key = "x:alert(1),color";

    let rendered = html! {
        pre !style(key: "'red'") {}
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        r#"<pre data-style="{'x:alert(1),color':'red'}"></pre>"#
    );
}

#[test]
fn security_repro_dynamic_datastar_attr_key_should_be_quoted() {
    let key = "onclick:alert(1),data-safe";

    let rendered = html! {
        div !attr(key: "'value'") {}
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        r#"<div data-attr="{'onclick:alert(1),data-safe':'value'}"></div>"#
    );
}

#[test]
fn datastar_object_spreads_into_several_attributes() {
    let label = "Save \"draft\"";
    let busy = datastar_object! {
        "disabled": "$saving",
        "aria-busy": "$saving",
        "aria-label": label,
    };

    let rendered = html! {
        button !attr(..(@&busy)) {}
        button !attr(..(@&busy), "disabled": { "$saving || !$valid" }) {}
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        concat!(
            r#"<button data-attr="{...{'disabled':$saving,'aria-busy':$saving,'aria-label':'Save &quot;draft&quot;'}}"></button>"#,
            r#"<button data-attr="{...{'disabled':$saving,'aria-busy':$saving,'aria-label':'Save &quot;draft&quot;'},'disabled':$saving || !$valid}"></button>"#,
        )
    );
}

#[test]
fn datastar_object_spreads_into_style_and_nests() {
    let base = datastar_object! { "color": "'red'" };
    let wide = datastar_object! { ..base, "width": "'100%'" };

    let rendered = html! {
        pre !style(..wide) {}
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        r#"<pre data-style="{...{...{'color':'red'},'width':'100%'}}"></pre>"#
    );
}

#[test]
fn control_flow_inside_js_attributes_uses_js_context() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Options {
        #[signal]
        hiding: bool,
    }

    let hiding = Options::signal_hiding();
    let cond = true;

    let result = html! {
        div !show({ @if cond { (hiding) } @else { "false" } }, initially: true) {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div data-show="$_options['hiding']"></div>"#
    );
}

/// `initially` is what the reader sees on first paint, and both halves of a pair state it, which
/// is what keeps them from drifting into showing each other.
#[test]
fn data_show_carries_the_initial_visibility_it_was_given() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct Upload {
        #[signal]
        preview: String,
    }

    let preview = Upload::signal_preview();
    let has_image = false;

    let result = html! {
        picture !show(preview, initially: has_image) {}
        span !show({ "!" (preview) }, initially: !has_image) {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<picture data-show="$_upload['preview']" style="display:none"></picture><span data-show="!$_upload['preview']"></span>"#
    );
}

/// `initially` is appended to the element's own `style` rather than competing for it.
#[test]
fn data_show_appends_its_initial_visibility_to_an_existing_style() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct Panel {
        #[signal]
        open: bool,
    }

    let open = Panel::signal_open();
    let gap = "--gap:3";

    let result = html! {
        div style="overflow-y: visible" !show(open, initially: false) {}
        div style="overflow-y: visible" !show(open, initially: true) {}
        div style=(gap) !show(open, initially: false) {}
        // Only a `display` *declaration* is rejected; naming one in a custom property is fine.
        div style="--display-gap: 4px" !show(open, initially: false) {}
        // And the rule is about `!show`: without it, an inline `display` is nobody's business.
        div style="display:flex" {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div style="overflow-y: visible;display:none" data-show="$_panel['open']"></div><div style="overflow-y: visible" data-show="$_panel['open']"></div><div style="--gap:3;display:none" data-show="$_panel['open']"></div><div style="--display-gap: 4px;display:none" data-show="$_panel['open']"></div><div style="display:flex"></div>"#
    );
}

#[allow(dead_code)]
#[test]
fn signal_computed() {
    #[derive(Cheers)]
    struct Input {
        #[signal]
        a: i32,
        #[signal]
        b: i32,
        #[signal]
        c: i32,
        #[signal]
        d: i32,
    }

    impl Render for Input {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let InputSignals {
                signal_a,
                signal_b,
                signal_c,
                signal_d,
            } = self.signals();

            html! {
                p   !computed(
                        (@&signal_c): { (@&signal_a) "+" (@&signal_b) },
                        (@&signal_d): { (@&signal_c) "- 1" },
                    ) {}
            }
            .render_to(buffer);
        }
    }

    #[derive(Cheers)]
    struct Calculator {
        input: Input,
    }

    impl Render for Calculator {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let Input { a, b, c, d } = self.input;
            html! {
                div {
                    Input a b c d;
                }
            }
            .render_to(buffer);
        }
    }

    let result = Calculator {
        input: Input {
            a: 1,
            b: 2,
            c: 3,
            d: 4,
        },
    }
    .render()
    .into_inner();

    assert_eq!(
        result,
        r#"<div><p data-computed="{_input:{c:()=>$_input['a']+$_input['b'],d:()=>$_input['c']- 1}}"></p></div>"#
    )
}

#[test]
fn signal_outer_without_id() {
    #[derive(Cheers)]
    #[signal(keepsake: String)]
    struct Ghost {
        name: String,
    }

    impl Render for Ghost {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let GhostSignals { signal_keepsake } = self.signals();

            html! {
                p !bind((@&signal_keepsake)) !on:close({ (@&signal_keepsake) " + 'noooo'" }) {
                    (self.name)
                }
            }
            .render_to(buffer);
        }
    }

    let result = Ghost {
        name: "El".to_owned(),
    }
    .render()
    .into_inner();

    assert_eq!(
        result,
        r#"<p data-bind="_ghost['keepsake']" data-on:close="$_ghost['keepsake'] + 'noooo'">El</p>"#
    )
}

#[test]
fn signal_outer_with_id() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[signal(outside: String)]
    struct Outer {
        #[id]
        id: i32,
        name: String,
    }

    impl Outer {
        fn assert_signals(&self) {
            let OuterSignals { signal_outside } = self.signals();
            assert_eq!(
                signal_outside.render().into_inner(),
                "$_outer['42']['outside']"
            );
        }
    }

    let outer = Outer {
        id: 42,
        name: "skipped".to_owned(),
    };
    outer.assert_signals();
    assert_eq!(
        Outer::signal_outside(42).render().into_inner(),
        "$_outer['42']['outside']"
    );
}

#[test]
fn datastar_source_macro_literals_are_raw_js_source() {
    let rendered = datastar_source! {
        "console.log('wowzers')"
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "console.log('wowzers')");
}

#[test]
fn datastar_source_macro_literals_are_attribute_escaped() {
    let rendered = datastar_source! {
        "if (x < \"&\") {}"
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "if (x &lt; &quot;&amp;&quot;) {}");
}

#[test]
fn datastar_source_macro_interpolated_string_is_js_string_literal() {
    let name = "Ferris";

    let rendered = datastar_source! {
        "console.log("
        name
        ")"
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "console.log('Ferris')");
}

#[test]
fn js_script_macro_literals_are_raw_script_source() {
    let rendered = js_script! {
        "if (x < \"&\") {}"
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "if (x < \"&\") {}");
}

#[test]
fn js_script_macro_static_literals_cannot_close_script_element() {
    let rendered = js_script! {
        "console.log('</SCRIPT>');"
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "console.log('<\\/SCRIPT>');");
}

#[test]
fn js_script_macro_interpolated_string_is_script_safe_js_string_literal() {
    let name = "</script><img>";

    let rendered = js_script! {
        "console.log("
        name
        ")"
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "console.log('\\x3C/script>\\x3Cimg>')");
}

#[test]
fn script_body_literals_are_raw_script_source() {
    let rendered = html! {
        script { "if (a < b && c) { run(() => '&amp;') }" }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<script>if (a < b && c) { run(() => '&amp;') }</script>"
    );
}

#[test]
fn script_body_literals_cannot_close_script_element() {
    let rendered = html! {
        script { "console.log('</SCRIPT>');" }
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "<script>console.log('<\\/SCRIPT>');</script>");
}

#[test]
fn script_body_cannot_close_script_element_across_dynamic_parts() {
    let negative = -1;
    let ready = true;
    let tail = js_script! { "ipt>" };
    let empty = js_script! {};

    let rendered = [
        html! { script { "</scr" (empty) "ipt>" } }.render(),
        html! { script { "</scr" @let _x = 1; "ipt>" } }.render(),
        html! { script { "<" @if ready { "/script>" } } }.render(),
        html! { script { "x <!-" (negative) } }.render(),
        html! { script { "</scr" (tail) } }.render(),
    ]
    .map(|rendered| rendered.into_inner());

    assert_eq!(
        rendered,
        [
            "<script><\\/script></script>",
            "<script><\\/script></script>",
            "<script><\\/script></script>",
            "<script>x \\x3C!--1</script>",
            "<script><\\/script></script>",
        ]
    );
}

#[test]
fn execute_script_cannot_close_script_element_across_dynamic_parts() {
    let empty = js_script! {};
    let script = ExecuteScript::new(js_script! { "</scr" (empty) "ipt>" });

    let response = script.into_response();
    let body = futures::executor::block_on(axum::body::to_bytes(response.into_body(), usize::MAX))
        .expect("body");
    assert_eq!(body, "<\\/script>");
}

proptest::proptest! {
    #[test]
    fn script_body_cannot_close_script_element(
        pieces in proptest::collection::vec(
            proptest::sample::select(vec!["<", "/", "!", "-", "script", "SCRIPT", "</", "<!-", "x"]),
            0..16,
        ),
    ) {
        let body_pieces = pieces.clone();
        let rendered = html! {
            script {
                @for piece in &body_pieces {
                    // XSS SAFETY: the test checks that the script body escapes these
                    (RawScript::dangerously_create(*piece))
                }
            }
        }
        .render()
        .into_inner();

        let body = rendered
            .strip_prefix("<script>")
            .and_then(|html| html.strip_suffix("</script>"))
            .expect("a script element")
            .to_ascii_lowercase();
        proptest::prop_assert!(
            !body.contains("</script") && !body.contains("<!--"),
            "{pieces:?} -> {rendered:?}"
        );
    }
}

#[test]
fn script_body_literals_cannot_close_script_element_across_literals() {
    let rendered = html! {
        script { "console.log('</scr" "ipt>', '<" "!--');" }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<script>console.log('<\\/script>', '\\x3C!--');</script>"
    );
}

#[test]
fn script_body_accepts_js_script() {
    let url = "/done?a=1&b=</script>";
    let script = js_script! { "window.location.assign(" url ");" };

    let rendered = html! {
        script type="module" { (script) }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<script type=\"module\">window.location.assign('/done?a=1&b=\\x3C/script>');</script>"
    );
}

#[test]
fn script_body_interpolates_values_as_javascript() {
    let name = "Ferris's <b>";
    let count = 3;
    let ready = true;

    let rendered = html! {
        script {
            "greet(" (name) ", " (count) ");"
            @if ready { " start();" }
        }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<script>greet('Ferris\\'s \\x3Cb>', 3); start();</script>"
    );
}

#[test]
fn script_body_accepts_raw_script() {
    // XSS SAFETY: static test script
    let raw = RawScript::dangerously_create("a && b");

    let rendered = html! {
        script { (raw) }
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "<script>a && b</script>");
}

#[test]
fn script_body_literals_cannot_open_an_escaped_script_comment() {
    let rendered = html! {
        script { "s = '<!--<script>';" }
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "<script>s = '\\x3C!--<script>';</script>");
}

#[test]
fn script_body_is_javascript_for_javascript_types() {
    let name = "Ferris";

    let rendered = html! {
        script type="module" { "greet(" (name) ");" }
        script type=" Text/JavaScript " { "a && b" }
        r#script { "a && b" }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<script type=\"module\">greet('Ferris');</script>\
         <script type=\" Text/JavaScript \">a && b</script>\
         <script>a && b</script>"
    );
}

#[test]
fn script_body_of_a_data_block_stays_markup() {
    let json = r#"{"name":"a<b"}"#;
    let kind = "module";

    let rendered = html! {
        script type="application/ld+json" { (json) }
        script type=(kind) { "a && b" }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<script type=\"application/ld+json\">{\"name\":\"a&lt;b\"}</script>\
         <script type=\"module\">a &amp;&amp; b</script>"
    );
}

#[test]
fn script_body_in_svg_stays_markup() {
    let rendered = html! {
        svg { script { "a < b" } }
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "<svg><script>a &lt; b</script></svg>");
}

#[test]
fn style_body_literals_are_raw_css() {
    let rendered = html! {
        style { ".nav > a:hover, .card & .title { content: '&amp;\"'; }" }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<style>.nav > a:hover, .card & .title { content: '&amp;\"'; }</style>"
    );
}

#[test]
fn style_body_literals_cannot_close_style_element() {
    let rendered = html! {
        style { "a::after { content: '</STYLE><img>'; }" "b::after { content: '</sty" "le>'; }" }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<style>a::after { content: '<\\/STYLE><img>'; }b::after { content: '<\\/style>'; }</style>"
    );
}

#[test]
fn style_body_cannot_close_an_enclosing_raw_text_element() {
    // XSS SAFETY: the test checks that the style body escapes this
    let css = RawStyle::dangerously_create("a{}</noscript><img src=x onerror=alert(1)>");

    let rendered = html! {
        noscript { style { (css) "b{background:url(a</*c*/)}" } }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<noscript><style>a{}<\\/noscript><img src=x onerror=alert(1)>\
         b{background:url(a</*c*/)}</style></noscript>"
    );
}

#[test]
fn style_body_cannot_close_style_element_across_dynamic_parts() {
    let ready = true;
    // XSS SAFETY: the test checks that the style body escapes this
    let tail = RawStyle::dangerously_create("yle>");

    let rendered = [
        html! { style { "</st" @let _x = 1; "yle>" } }.render(),
        html! { style { "<" @if ready { "/style>" } } }.render(),
        html! { style { "</st" (tail) } }.render(),
    ]
    .map(|rendered| rendered.into_inner());

    assert_eq!(
        rendered,
        [
            "<style><\\/style></style>",
            "<style><\\/style></style>",
            "<style><\\/style></style>",
        ]
    );
}

proptest::proptest! {
    #[test]
    fn style_body_cannot_close_style_element(
        pieces in proptest::collection::vec(
            proptest::sample::select(vec!["<", "/", "style", "STYLE", "</", "</st", "noscript", "*", "x"]),
            0..16,
        ),
    ) {
        let body_pieces = pieces.clone();
        let rendered = html! {
            style {
                @for piece in &body_pieces {
                    // XSS SAFETY: the test checks that the style body escapes these
                    (RawStyle::dangerously_create(*piece))
                }
            }
        }
        .render()
        .into_inner();

        let body = rendered
            .strip_prefix("<style>")
            .and_then(|html| html.strip_suffix("</style>"))
            .expect("a style element")
            .to_ascii_lowercase();
        let opens_end_tag = body
            .as_bytes()
            .windows(3)
            .any(|w| w[0] == b'<' && w[1] == b'/' && w[2].is_ascii_alphabetic());
        proptest::prop_assert!(!opens_end_tag, "{pieces:?} -> {rendered:?}");
    }
}

#[test]
fn style_body_interpolates_css_values() {
    #[derive(Cheers)]
    struct Card {
        #[id]
        id: i32,
    }

    let CardIds { id } = Card { id: 7 }.ids();
    let class = "1st card</style>";
    let label = "a\"b\\c</style>\n";
    let width = 12.5;
    let columns = 3_usize;

    let rendered = html! {
        style {
            "#" (id) " ." (CssIdent(class)) "::before { content: " (CssString(label)) "; }"
            ".grid { width: " (width) "rem; columns: " (columns) "; }"
        }
    }
    .render()
    .into_inner();

    assert_eq!(
        rendered,
        "<style>#card-7 .\\31 st\\ card\\<\\/style\\>::before { content: \"a\\\"b\\\\c\\3c /style>\\a \"; }\
         .grid { width: 12.5rem; columns: 3; }</style>"
    );
}

#[test]
fn style_body_in_svg_stays_markup() {
    let rendered = html! {
        svg { style { "a > b {}" } }
    }
    .render()
    .into_inner();

    assert_eq!(rendered, "<svg><style>a &gt; b {}</style></svg>");
}

#[test]
fn signal_id() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct Ghost {
        #[id]
        id: i32,
        #[signal]
        name: String,
    }

    impl Render for Ghost {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let GhostSignals { signal_name } = self.signals();

            html! {
                p   !bind((@&signal_name))
                    !text((@&signal_name))
                    !on:click({ "console.log(" (@&signal_name) ")" }) {}
            }
            .render_to(buffer);
        }
    }

    let result = Ghost {
        id: 69,
        name: "Ole".to_owned(),
    }
    .render()
    .into_inner();

    assert_eq!(
        result,
        r#"<p data-bind="_ghost['69']['name']" data-text="$_ghost['69']['name']" data-on:click="console.log($_ghost['69']['name'])"></p>"#
    )
}

#[test]
fn signal_id_with_inline_js_macro() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct Ghost {
        #[id]
        id: i32,
        #[signal]
        name: String,
    }

    impl Render for Ghost {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let GhostSignals { signal_name } = self.signals();

            html! {
                p !bind((@&signal_name)) !on:click({ "console.log(" (@&signal_name) ")" }) {}
            }
            .render_to(buffer);
        }
    }

    let result = Ghost {
        id: 69,
        name: "Ole".to_owned(),
    }
    .render()
    .into_inner();

    assert_eq!(
        result,
        r#"<p data-bind="_ghost['69']['name']" data-on:click="console.log($_ghost['69']['name'])"></p>"#
    )
}

#[test]
fn signal_id_encodes_unsupported_path_segment() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct GhostUser {
        #[id]
        id: &'static str,
        #[signal]
        name: String,
    }

    let expected_path = "$_ghost_user['$cheers$5f5f70726f746f5f5f']['name']";
    assert_eq!(
        GhostUser::signal_name("__proto__").render().into_inner(),
        expected_path
    );

    let ghost = GhostUser {
        id: "__proto__",
        name: "Ole".to_owned(),
    };
    let GhostUserSignals { signal_name } = ghost.signals();
    assert_eq!(signal_name.render().into_inner(), expected_path);
}

#[test]
fn signal_id_with_unsafe_segment() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct GhostUser {
        #[id]
        id: &'static str,
        #[signal]
        name: String,
    }

    impl Render for GhostUser {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let GhostUserSignals { signal_name } = self.signals();

            html! {
                p !bind((@&signal_name)) !on:click({ "console.log(" (@&signal_name) ")" }) {}
            }
            .render_to(buffer);
        }
    }

    let result = GhostUser {
        id: "user.123",
        name: "Ole".to_owned(),
    }
    .render()
    .into_inner();

    assert_eq!(
        result,
        r#"<p data-bind="_ghost_user['user.123']['name']" data-on:click="console.log($_ghost_user['user.123']['name'])"></p>"#
    )
}

#[test]
fn signal_deserialized_with_id_scope() {
    #[derive(Cheers)]
    #[signal(global, task_status: String)]
    #[expect(dead_code)]
    struct Project {
        #[id]
        project_id: i32,
        #[signal(global)]
        name: String,
    }

    let got: ProjectSignalsJson = serde_json::from_str(
        r#"{ "project": { "1": { "name": "Website Redesign", "task_status": "in_progress" } } }"#,
    )
    .expect("signals JSON should deserialize");

    let project = got.project.get(&1).expect("project with id 1 should exist");
    assert_eq!(project.name, "Website Redesign");
    assert_eq!(project.task_status, "in_progress");
}

#[test]
fn signals_at_the_forwarded_field_limit_round_trip() {
    #[derive(Cheers)]
    #[signal(global, s01: u8)]
    #[signal(global, s02: u8)]
    #[signal(global, s03: u8)]
    #[signal(global, s04: u8)]
    #[signal(global, s05: u8)]
    #[signal(global, s06: u8)]
    #[signal(global, s07: u8)]
    #[signal(global, s08: u8)]
    #[signal(global, s09: u8)]
    #[signal(global, s10: u8)]
    #[signal(global, s11: u8)]
    #[signal(global, s12: Option<u8>)]
    #[expect(dead_code)]
    struct Twelve;

    let json = r#"{ "twelve": { "s01": 1, "s02": 2, "s03": 3, "s04": 4, "s05": 5, "s06": 6, "s07": 7, "s08": 8, "s09": 9, "s10": 10, "s11": 11 } }"#;
    let got: TwelveSignalsJson =
        serde_json::from_str(json).expect("signals JSON should deserialize");

    assert_eq!(got.twelve.s11, 11);
    assert_eq!(got.twelve.s12, None);
    assert_eq!(
        serde_json::to_value(&got).expect("signals JSON should serialize")["twelve"]["s01"],
        1
    );
}

#[test]
fn signal_named_like_a_constant_in_scope_deserializes() {
    #[expect(non_upper_case_globals, dead_code)]
    const open: bool = true;

    #[derive(Cheers)]
    #[signal(global, open: bool)]
    #[expect(dead_code)]
    struct Dialog;

    let got: DialogSignalsJson = serde_json::from_str(r#"{ "dialog": { "open": false } }"#)
        .expect("signals JSON should deserialize");

    assert!(!got.dialog.open);
}

#[test]
fn constants_named_like_generated_parameters_do_not_clash() {
    #[expect(non_upper_case_globals, dead_code)]
    const serializer: u8 = 1;
    #[expect(non_upper_case_globals, dead_code)]
    const deserializer: u8 = 1;

    #[derive(Cheers)]
    #[signal(global, open: bool)]
    #[expect(dead_code)]
    struct Dialog;

    let json = r#"{"dialog":{"open":true}}"#;
    let got: DialogSignalsJson =
        serde_json::from_str(json).expect("signals JSON should deserialize");
    assert_eq!(
        serde_json::to_string(&got).expect("signals JSON should serialize"),
        json
    );
}

#[test]
fn recursive_signals_round_trip() {
    #[derive(Cheers)]
    #[signal(global, label: String)]
    #[signal(global, children: Vec<NodeSignalsJsonNested>)]
    #[expect(dead_code)]
    struct Node;

    #[derive(Cheers)]
    #[signal(global, value: T)]
    #[signal(global, children: Vec<TreeSignalsJsonNested<T>>)]
    #[expect(dead_code)]
    struct Tree<T> {
        value: T,
    }

    let json = r#"{"node":{"label":"a","children":[{"label":"b","children":[]}]}}"#;
    let got: NodeSignalsJson = serde_json::from_str(json).expect("signals JSON should deserialize");
    assert_eq!(
        serde_json::to_string(&got).expect("signals JSON should serialize"),
        json
    );

    let json = r#"{"tree":{"value":1,"children":[{"value":2,"children":[]}]}}"#;
    let got: TreeSignalsJson<u8> =
        serde_json::from_str(json).expect("signals JSON should deserialize");
    assert_eq!(
        serde_json::to_string(&got).expect("signals JSON should serialize"),
        json
    );
}

#[test]
fn raw_signal_names_drop_their_prefix() {
    #[derive(Cheers)]
    #[signal(global, r#type: String)]
    #[signal(r#match: bool)]
    struct Filter;

    assert_eq!(
        html! { p !text((Filter::signal_type())) {} }
            .render()
            .as_inner(),
        r#"<p data-text="$filter['type']"></p>"#
    );
    assert_eq!(
        html! { p !text((Filter::signal_match())) {} }
            .render()
            .as_inner(),
        r#"<p data-text="$_filter['match']"></p>"#
    );

    let json = r#"{"filter":{"type":"dwarf"}}"#;
    let got: FilterSignalsJson =
        serde_json::from_str(json).expect("signals JSON should deserialize");
    assert_eq!(got.filter.r#type, "dwarf");
    assert_eq!(
        serde_json::to_string(&got).expect("signals JSON should serialize"),
        json
    );
}

#[test]
fn signals_beyond_the_forwarded_field_limit_round_trip() {
    #[derive(Cheers)]
    #[signal(global, s01: u8)]
    #[signal(global, s02: u8)]
    #[signal(global, s03: u8)]
    #[signal(global, s04: u8)]
    #[signal(global, s05: u8)]
    #[signal(global, s06: u8)]
    #[signal(global, s07: u8)]
    #[signal(global, s08: u8)]
    #[signal(global, s09: u8)]
    #[signal(global, s10: u8)]
    #[signal(global, s11: u8)]
    #[signal(global, s12: u8)]
    #[signal(global, s13: Option<u8>)]
    #[expect(dead_code)]
    struct Wide;

    let json = r#"{ "wide": { "s01": 1, "s02": 2, "s03": 3, "s04": 4, "s05": 5, "s06": 6, "s07": 7, "s08": 8, "s09": 9, "s10": 10, "s11": 11, "s12": 12 } }"#;
    let got: WideSignalsJson = serde_json::from_str(json).expect("signals JSON should deserialize");

    assert_eq!(got.wide.s12, 12);
    assert_eq!(got.wide.s13, None);
    assert_eq!(
        serde_json::to_value(&got).expect("signals JSON should serialize")["wide"]["s01"],
        1
    );
}

#[test]
fn signal_deserialized_nested_scope() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Child {
        #[signal(global)]
        value: i32,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Parent {
        #[signal(global, nested)]
        child: Child,
    }

    let got: ParentSignalsJson =
        serde_json::from_str(r#"{ "parent": { "child": { "value": 1 } } }"#)
            .expect("nested signals JSON should deserialize");

    assert_eq!(got.parent.child.value, 1);
}

#[test]
fn global_nested_signal_preserves_child_generics_used_by_local_signals() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Child<T> {
        #[signal]
        draft: T,
        #[signal(global)]
        saved: i32,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Parent<T> {
        #[signal(global, nested)]
        child: Child<T>,
    }

    let got: ParentSignalsJson<String> =
        serde_json::from_str(r#"{ "parent": { "child": { "draft": "ignored", "saved": 7 } } }"#)
            .expect(
                "nested global signals JSON should deserialize without local child signal generics",
            );

    assert_eq!(got.parent.child.saved, 7);
}

#[test]
fn signal_patch_with_id_scope() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct Project {
        #[id]
        id: i32,
        #[signal]
        name: String,
    }

    let name = Project::signal_name(1);
    let result = html! {
        div !signals(name: "Website Redesign".to_owned()) {}
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<div data-signals="{_project:{1:{name:'Website Redesign'}}}"></div>"#
    );
}

#[test]
fn signal_without_id() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Flare {
        #[signal]
        num: i32,
    }

    impl Flare {
        fn assert_signals(&self) {
            let FlareSignals { signal_num } = self.signals();

            assert_eq!(signal_num.render().into_inner(), "$_flare['num']");
        }
    }

    Flare { num: 5 }.assert_signals();
}

#[test]
fn signal_accessor_destructures_generic_signals() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Value<T> {
        #[signal]
        value: T,
    }

    impl<T> Value<T> {
        fn signal_path(&self) -> String {
            let ValueSignals { signal_value } = self.signals();
            signal_value.render().into_inner()
        }
    }

    assert_eq!(Value { value: 5 }.signal_path(), "$_value['value']");
}

#[test]
fn signal_accessor_borrows_non_copy_id() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Item {
        #[id]
        id: String,
        #[signal]
        name: String,
    }

    impl Item {
        fn signal_path(&self) -> String {
            let ItemSignals { signal_name } = self.signals();
            let _id_after_signals = &self.id;
            signal_name.render().into_inner()
        }
    }

    assert_eq!(
        Item {
            id: String::from("abc"),
            name: String::from("ignored"),
        }
        .signal_path(),
        "$_item['abc']['name']"
    );
}

#[test]
fn global_signal_opt_in_uses_payload_root_and_json_omits_local_signals() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Preferences {
        #[signal]
        draft: String,
        #[signal(global)]
        saved: String,
    }

    assert_eq!(
        Preferences::signal_draft().render().into_inner(),
        "$_preferences['draft']"
    );
    assert_eq!(
        Preferences::signal_saved().render().into_inner(),
        "$preferences['saved']"
    );

    let got: PreferencesSignalsJson =
        serde_json::from_str(r#"{ "preferences": { "draft": "ignored", "saved": "payload" } }"#)
            .expect("global signal JSON should deserialize");
    assert_eq!(got.preferences.saved, "payload");
}

#[test]
fn action_with_plain_path() {
    #[action(POST)]
    #[expect(unused_variables)]
    async fn do_stuff(Path(name): Path<String>) {}

    let result = DoStuffAction {
        name: "Bob".to_owned(),
    }
    .render();
    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/do_stuff/Bob')"#
    );
}

#[test]
fn action_can_be_registered_explicitly() {
    #[action(POST)]
    async fn do_stuff() {}

    let _router: axum::Router<()> = axum::Router::new().action::<DoStuffAction>();
}

#[tokio::test]
async fn unsafe_action_rejects_cross_origin_posts_before_handler_runs() {
    #[action(POST)]
    async fn mutate(State(called): State<Arc<AtomicBool>>) -> StatusCode {
        called.store(true, Ordering::SeqCst);
        StatusCode::NO_CONTENT
    }

    let called = Arc::new(AtomicBool::new(false));
    let app = axum::Router::new()
        .action::<MutateAction>()
        .with_state(Arc::clone(&called));

    let response = app
        .oneshot(
            axum::http::Request::builder()
                .method(Method::POST)
                .uri(MutateAction::PATH)
                .header(header::ORIGIN, "https://evil.example")
                .body(Body::empty())
                .expect("request should build"),
        )
        .await
        .expect("router should respond");

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(
        !called.load(Ordering::SeqCst),
        "cross-origin request must not execute the action handler"
    );
}

#[tokio::test]
async fn unsafe_action_rejects_missing_origin_before_handler_runs() {
    #[action(POST)]
    async fn mutate(State(called): State<Arc<AtomicBool>>) -> StatusCode {
        called.store(true, Ordering::SeqCst);
        StatusCode::NO_CONTENT
    }

    let called = Arc::new(AtomicBool::new(false));
    let app = axum::Router::new()
        .action::<MutateAction>()
        .with_state(Arc::clone(&called));

    let response = app
        .oneshot(
            axum::http::Request::builder()
                .method(Method::POST)
                .uri(MutateAction::PATH)
                .body(Body::empty())
                .expect("request should build"),
        )
        .await
        .expect("router should respond");

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert!(
        !called.load(Ordering::SeqCst),
        "missing-origin request must not execute the action handler"
    );
}

#[tokio::test]
async fn security_repro_same_origin_action_with_origin_form_uri_should_run() {
    #[action(POST)]
    async fn mutate(State(called): State<Arc<AtomicBool>>) -> StatusCode {
        called.store(true, Ordering::SeqCst);
        StatusCode::NO_CONTENT
    }

    let called = Arc::new(AtomicBool::new(false));
    let app = axum::Router::new()
        .action::<MutateAction>()
        .with_state(Arc::clone(&called));

    let response = app
        .oneshot(
            axum::http::Request::builder()
                .method(Method::POST)
                .uri(MutateAction::PATH)
                .header(header::HOST, "example.com")
                .header(header::ORIGIN, "https://example.com")
                .body(Body::empty())
                .expect("request should build"),
        )
        .await
        .expect("router should respond");

    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(
        called.load(Ordering::SeqCst),
        "same-origin action request should execute the action handler"
    );
}

#[test]
fn action_registration_supports_generic_state() {
    trait UseCase: Send + Sync + 'static {}

    struct LiveUseCase;

    impl UseCase for LiveUseCase {}

    struct GenericCtx<T> {
        use_case: Arc<T>,
    }

    impl<T> Clone for GenericCtx<T> {
        fn clone(&self) -> Self {
            Self {
                use_case: self.use_case.clone(),
            }
        }
    }

    #[action(POST)]
    async fn do_stuff<T>(Path(id): Path<String>, State(ctx): State<GenericCtx<T>>)
    where
        T: UseCase,
    {
        let _ = (id, ctx);
    }

    let _router: axum::Router<GenericCtx<LiveUseCase>> =
        axum::Router::new().action::<DoStuffAction>();

    let result = DoStuffAction {
        id: "Bob".to_owned(),
    }
    .render();
    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/do_stuff/Bob')"#
    );
}

#[test]
fn action_path_segments_are_escaped_for_js_attributes() {
    #[action(POST)]
    #[expect(unused_variables)]
    async fn do_stuff(Path(name): Path<String>) {}

    let result = DoStuffAction {
        name: "O'Reilly & <friends> \"x\"".to_owned(),
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/do_stuff/O~27Reilly~20~26~20~3Cfriends~3E~20~22x~22')"#
    );
}

#[test]
fn action_path_segments_are_escaped_for_url_paths() {
    #[action(POST)]
    #[expect(unused_variables)]
    async fn open_document(Path(slug): Path<String>) {}

    let result = OpenDocumentAction {
        slug: "a/b?draft=true#frag".to_owned(),
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/open_document/a~2Fb~3Fdraft~3Dtrue~23frag')"#
    );
}

#[tokio::test]
async fn action_path_arguments_reach_the_handler_unescaped() {
    #[derive(Debug, Clone, serde::Deserialize)]
    struct Slug(String);

    impl std::fmt::Display for Slug {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.0)
        }
    }

    #[derive(Debug, Clone, serde::Deserialize)]
    enum Kind {
        #[serde(rename = "a/b")]
        Slashed,
    }

    impl std::fmt::Display for Kind {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a/b")
        }
    }

    #[action(GET)]
    async fn describe(
        State(greeting): State<&'static str>,
        Path((slug, separator, kind, offset)): Path<(Slug, char, Kind, f64)>,
        body: String,
    ) -> String {
        format!("{greeting} {slug:?} {separator:?} {kind:?} {offset} {body}")
    }

    #[action(GET)]
    async fn echo(#[path] Path(value): Path<String>) -> String {
        value
    }

    fn url(action: &impl Render<DatastarSource>) -> String {
        let rendered = action.render().into_inner();
        rendered
            .strip_prefix("@get('")
            .and_then(|url| url.strip_suffix("')"))
            .expect("a plain GET action")
            .to_owned()
    }

    let app = axum::Router::new()
        .action::<DescribeAction>()
        .action::<EchoAction>()
        .with_state("hi");
    let get = |uri: String| {
        let app = app.clone();
        async move {
            let request = axum::http::Request::builder()
                .uri(uri)
                .body(Body::from("body"))
                .expect("request should build");
            let response = app.oneshot(request).await.expect("router should respond");
            (response.status(), read_axum_body(response).await)
        }
    };

    let describe = DescribeAction {
        slug: Slug("../~".into()),
        separator: '/',
        kind: Kind::Slashed,
        offset: -1.5,
    };
    assert_eq!(
        get(url(&describe)).await,
        (
            StatusCode::OK,
            r#"hi Slug("../~") '/' Slashed -1.5 body"#.into()
        )
    );

    for value in ["", ".", "..", "~", "a/../../echo", "%2E%2E", "é ?#"] {
        let action = EchoAction {
            value: value.into(),
        };
        assert_eq!(get(url(&action)).await, (StatusCode::OK, value.into()));
    }

    let (status, body) = get("/cheers/actions/echo/a%20b".into()).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "a b"));
    let (status, _) = get("/cheers/actions/echo/~zz".into()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn action_extractors_agree_on_path_arguments() {
    use axum::{
        extract::{FromRequestParts, MatchedPath, OriginalUri, RawPathParams},
        http::{Uri, request::Parts},
    };

    struct Parsed<T>(T);

    impl<S: Send + Sync, T: std::str::FromStr> FromRequestParts<S> for Parsed<T> {
        type Rejection = StatusCode;

        async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, StatusCode> {
            let Path(params) = Path::<Vec<(String, String)>>::from_request_parts(parts, state)
                .await
                .map_err(|_| StatusCode::BAD_REQUEST)?;
            let (_, value) = params.last().ok_or(StatusCode::BAD_REQUEST)?;
            value.parse().map(Self).map_err(|_| StatusCode::BAD_REQUEST)
        }
    }

    #[action(GET)]
    async fn open(
        raw: RawPathParams,
        matched: MatchedPath,
        OriginalUri(original): OriginalUri,
        uri: Uri,
        #[path] Parsed(id): Parsed<String>,
        #[cfg(any())] missing: Missing,
    ) -> String {
        let raw = raw
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect::<Vec<_>>();
        format!(
            "{} {id} {} {original} {uri}",
            raw.join(","),
            matched.as_str()
        )
    }

    #[action(GET)]
    async fn typed(Path::<String>(slug): Path<String>) -> String {
        slug
    }

    let app = axum::Router::new().nest(
        "/{id}",
        axum::Router::new()
            .action::<OpenAction>()
            .action::<TypedAction>(),
    );
    let (status, body) = read_response(app, "/~41/cheers/actions/open/bob~40x.com").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body,
        "id=~41,id=bob@x.com bob@x.com /{id}/cheers/actions/open/{id} \
         /~41/cheers/actions/open/bob~40x.com /cheers/actions/open/bob~40x.com"
    );

    let app = axum::Router::new().action::<TypedAction>();
    let (status, body) = read_response(app, "/cheers/actions/typed/a~2Fb").await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "a/b"));
}

async fn read_response(app: axum::Router, uri: &str) -> (StatusCode, String) {
    let request = axum::http::Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("request should build");
    let response = app.oneshot(request).await.expect("router should respond");
    (response.status(), read_axum_body(response).await)
}

#[test]
fn action_with_tuple_path() {
    #[action(POST)]
    #[expect(unused_variables)]
    async fn do_stuff(Path((name, age)): Path<(String, i32)>) {}

    let result = DoStuffAction {
        name: "Bob".to_owned(),
        age: 42,
    }
    .render();
    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/do_stuff/Bob/42')"#
    );
}

#[test]
fn action_explicit_path() {
    struct NotPath;

    impl<S: Sync> FromRequestParts<S> for NotPath {
        type Rejection = ();

        async fn from_request_parts(
            _: &mut axum::http::request::Parts,
            _: &S,
        ) -> Result<Self, Self::Rejection> {
            Ok(NotPath)
        }
    }

    #[action(PUT)]
    async fn my_handler(#[path] _: NotPath) {}

    let result = MyHandlerAction {}.render();
    assert_eq!(result.as_inner(), r#"@put('/cheers/actions/my_handler')"#);
}

#[test]
#[allow(dead_code)]
fn action_form_generics() {
    #[derive(Cheers)]
    struct Stuff<'a, S> {
        #[form]
        whatever: &'a S,
    }

    impl<'a, S: Render> Render for Stuff<'a, S> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let StuffFormNames { form_whatever } = self.form_names();

            html! {
                form {
                    input name=(form_whatever);
                    p { (self.whatever) }
                }
            }
            .render_to(buffer);
        }
    }

    #[action(PUT)]
    async fn my_handler(_: Form<StuffForm<String>>) {}

    let result = MyHandlerAction {}.render();
    assert_eq!(
        result.as_inner(),
        r#"@put('/cheers/actions/my_handler',{contentType:'form'})"#
    );

    let stuff = Stuff {
        whatever: &"hello".to_owned(),
    };
    let result = stuff.render().into_inner();
    assert_eq!(
        result,
        r#"<form><input name="whatever"><p>hello</p></form>"#
    );
}

#[test]
fn action_explicit_form() {
    struct NotForm;

    impl<S: Sync> FromRequest<S> for NotForm {
        type Rejection = ();

        async fn from_request(_: axum::extract::Request, _: &S) -> Result<Self, Self::Rejection> {
            Ok(NotForm)
        }
    }

    #[action(POST)]
    async fn my_handler(#[form] _: NotForm) {}

    let result = MyHandlerAction {}.render();
    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/my_handler',{contentType:'form'})"#
    );
}

#[test]
fn action_options_retry() {
    #[action(GET)]
    async fn my_handler() {}

    let result = MyHandlerAction {}
        .options(ActionOptions::new().retry(ActionRetry::Never))
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@get('/cheers/actions/my_handler',{retry:'never'})"#
    );
}

#[test]
fn action_options_render_after_form_defaults() {
    #[action(POST)]
    async fn my_handler(_: Form<String>) {}

    let result = MyHandlerAction {}
        .options(ActionOptions::new().retry(ActionRetry::Error))
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/my_handler',{contentType:'form',retry:'error'})"#
    );
}

#[test]
fn action_options_render_retry_timing_options() {
    #[action(GET)]
    async fn my_handler() {}

    let result = MyHandlerAction {}
        .options(
            ActionOptions::new()
                .retry(ActionRetry::Error)
                .retry_interval(250)
                .retry_scaler(1.5)
                .retry_max_wait(4000)
                .retry_max_count(3),
        )
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@get('/cheers/actions/my_handler',{retry:'error',retryInterval:250,retryScaler:1.5,retryMaxWait:4000,retryMaxCount:3})"#
    );
}

#[test]
fn action_options_render_headers_visibility_and_cancellation() {
    #[action(POST)]
    async fn my_handler(_: Form<String>) {}

    let result = MyHandlerAction {}
        .options(
            ActionOptions::new()
                .retry(ActionRetry::Never)
                .request_cancellation(ActionCancellation::Cleanup)
                .open_when_hidden(false)
                .header("X-Trigger", "it's \"here\"")
                .header("X-Other", "1")
                .header("x-trigger", "save"),
        )
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/my_handler',{contentType:'form',headers:{'X-Other':'1','x-trigger':'save'},openWhenHidden:false,requestCancellation:'cleanup',retry:'never'})"#
    );
}

#[test]
fn action_options_render_every_cancellation() {
    #[action(GET)]
    async fn my_handler() {}

    for (cancellation, rendered) in [
        (ActionCancellation::Auto, "auto"),
        (ActionCancellation::Cleanup, "cleanup"),
        (ActionCancellation::Disabled, "disabled"),
    ] {
        let result = MyHandlerAction {}
            .options(
                ActionOptions::new()
                    .open_when_hidden(true)
                    .request_cancellation(cancellation),
            )
            .render();
        assert_eq!(
            *result.as_inner(),
            format!(
                "@get('/cheers/actions/my_handler',{{openWhenHidden:true,requestCancellation:'{rendered}'}})"
            )
        );
    }
}

#[test]
fn action_option_header_values_are_escaped_for_the_attribute() {
    #[action(GET)]
    async fn my_handler() {}

    let result = MyHandlerAction {}
        .options(ActionOptions::new().header("X-Note", "</script>'\\"))
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@get('/cheers/actions/my_handler',{headers:{'X-Note':'&lt;/script&gt;\'\\'}})"#
    );
}

#[test]
fn action_option_header_values_keep_datastar_action_syntax_literal() {
    #[action(GET)]
    async fn my_handler() {}

    let result = MyHandlerAction {}
        .options(ActionOptions::new().header("X-Tag", "user@team(eng)"))
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@get('/cheers/actions/my_handler',{headers:{'X-Tag':'user\x40team(eng)'}})"#
    );
}

#[test]
#[should_panic(expected = "is set by Datastar")]
fn action_option_header_rejects_datastar_headers() {
    let _ = ActionOptions::new().header("Datastar-Request", "false");
}

#[test]
fn action_option_header_rejects_headers_browsers_drop() {
    for (name, value) in [
        ("Cookie", "1"),
        ("origin", "1"),
        ("Sec-Fetch-Site", "1"),
        ("Proxy-Authorization", "1"),
        ("X-HTTP-Method", "trace"),
        ("X-HTTP-Method-Override", "GET, CONNECT"),
    ] {
        let result = std::panic::catch_unwind(|| ActionOptions::new().header(name, value));
        assert!(result.is_err(), "{name}: {value} should be rejected");
    }
    let _ = ActionOptions::new().header("X-HTTP-Method-Override", "PATCH");
}

#[test]
fn action_option_header_rejects_invalid_names() {
    for name in ["X Bad", "__proto__", ""] {
        let result = std::panic::catch_unwind(|| ActionOptions::new().header(name, "1"));
        assert!(result.is_err(), "{name:?} should be rejected");
    }
}

#[test]
fn action_option_header_rejects_values_browsers_change() {
    for value in ["a\nb", "東京", "José", " padded", "padded ", "tab\there"] {
        let result = std::panic::catch_unwind(|| ActionOptions::new().header("X-Value", value));
        assert!(result.is_err(), "{value:?} should be rejected");
    }
    let _ = ActionOptions::new().header("X-Value", "inner space, \"quotes\" and <tags>");
}

#[test]
fn action_options_render_content_type_selector_retry_order() {
    #[action(POST)]
    async fn my_handler(_: Form<String>) {}

    let result = MyHandlerAction {}
        .options(
            ActionOptions::new()
                .retry(ActionRetry::Always)
                .form_selector("form.search[data-name='main']"),
        )
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/my_handler',{contentType:'form',selector:'form.search[data-name=\'main\']',retry:'always'})"#
    );
}

#[test]
fn action_form_selector_targets_explicit_form() {
    #[action(POST)]
    async fn my_handler(_: Form<String>) {}

    let result = MyHandlerAction {}
        .options(ActionOptions::new().form_selector("form.search[data-name='main']"))
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/my_handler',{contentType:'form',selector:'form.search[data-name=\'main\']'})"#
    );
}

#[test]
fn action_form_id_targets_generated_form_id() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct HomeSearch {
        #[id]
        id: u64,
    }

    #[action(POST)]
    async fn my_handler(_: Form<String>) {}

    let result = MyHandlerAction {}
        .options(ActionOptions::new().form_id(HomeSearch::id(7)))
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/my_handler',{contentType:'form',selector:'#home_search-7'})"#
    );
}

#[test]
fn action_form_id_css_escapes_generated_form_id() {
    #[derive(Cheers)]
    #[expect(dead_code)]
    struct HomeSearch {
        #[id]
        id: String,
    }

    #[action(POST)]
    async fn my_handler(_: Form<String>) {}

    let result = MyHandlerAction {}
        .options(ActionOptions::new().form_id(HomeSearch::id("a.b:c[0]".to_owned())))
        .render();

    assert_eq!(
        result.as_inner(),
        r#"@post('/cheers/actions/my_handler',{contentType:'form',selector:'#home_search-a\\.b\\:c\\[0\\]'})"#
    );
}

#[test]
fn action_form_selector_renders_inside_html_macro() {
    #[action(POST)]
    async fn my_handler(_: Form<String>) {}

    let result = html! {
        button
            !on:click((
                MyHandlerAction {}
                    .options(ActionOptions::new().form_selector("#external-form"))
            ))
        { "Search" }
    }
    .render();

    assert_eq!(
        result.as_inner(),
        r#"<button data-on:click="@post('/cheers/actions/my_handler',{contentType:'form',selector:'#external-form'})">Search</button>"#
    );
}

#[test]
fn action_form_serde() {
    fn default_whatever() -> String {
        String::from("lol")
    }

    #[expect(dead_code)]
    #[derive(Cheers, PartialEq)]
    struct Stuff {
        #[signal]
        #[form(serde(default = "default_whatever"))]
        whatever: String,
    }

    let result: StuffForm = serde_json::from_str("{}").expect("form JSON should deserialize");
    assert_eq!(result.whatever, String::from("lol"));
}

#[test]
fn form_without_field() {
    #[derive(Cheers)]
    #[form(keepsake: String, serde(default))]
    struct Ghost<'a> {
        name: &'a str,
    }

    impl<'a> Render for Ghost<'a> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let GhostFormNames { form_keepsake } = self.form_names();

            html! {
                form {
                    input name=(form_keepsake);
                    p { (self.name) }
                }
            }
            .render_to(buffer);
        }
    }

    impl<'a> Ghost<'a> {
        fn assert_form_names(&self) {
            let GhostFormNames { form_keepsake } = self.form_names();
            assert_eq!(
                Render::<AttributeValue>::render(&form_keepsake).into_inner(),
                "keepsake"
            );
        }
    }

    Ghost { name: "whatever" }.assert_form_names();

    let result: GhostForm = serde_json::from_str("{}").expect("form JSON should deserialize");
    assert_eq!(result.keepsake, String::from(""));

    let result = Ghost { name: "and" }.render();
    assert_eq!(
        result.as_inner(),
        r#"<form><input name="keepsake"><p>and</p></form>"#
    );
}

#[test]
fn raw_form_names_drop_their_prefix() {
    #[derive(Cheers)]
    #[form(r#type: String)]
    struct Filter {
        #[form]
        #[expect(dead_code)]
        r#match: String,
    }

    let FilterFormNames {
        form_type,
        form_match,
    } = Filter {
        r#match: String::new(),
    }
    .form_names();
    assert_eq!(
        html! { input name=form_type; input name=form_match; }
            .render()
            .as_inner(),
        r#"<input name="type"><input name="match">"#
    );

    let got: FilterForm =
        serde_json::from_str(r#"{ "type": "a", "match": "b" }"#).expect("form should deserialize");
    assert_eq!((got.r#type.as_str(), got.r#match.as_str()), ("a", "b"));
}

#[test]
#[allow(dead_code)]
fn form_names_remains_const_without_flatten() {
    #[derive(Cheers)]
    #[form(name: String)]
    struct Simple;

    const NAMES: SimpleFormNames = Simple.form_names();

    assert_eq!(
        Render::<AttributeValue>::render(&NAMES.form_name).into_inner(),
        "name"
    );
}

#[test]
#[allow(dead_code)]
fn form_names_remains_const_with_flatten() {
    #[derive(Cheers)]
    #[form(value: String)]
    struct Child;

    #[expect(dead_code)]
    #[derive(Cheers)]
    struct Parent {
        #[form(flatten)]
        child: Child,
    }

    const NAMES: ParentFormNames = Parent { child: Child }.form_names();

    assert_eq!(
        Render::<AttributeValue>::render(&NAMES.form_child.form_value).into_inner(),
        "value"
    );
}

#[test]
fn form_flatten_deserializes_and_nests_names() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, PartialEq)]
    struct KnownBy {
        #[form]
        known_by_scope: String,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, PartialEq)]
    struct BodyPart {
        #[form]
        id: String,
        #[form(flatten)]
        known_by: KnownBy,
    }

    let result: BodyPartForm = serde_json::from_str(
        r#"{
            "id": "body-1",
            "known_by_scope": "selected"
        }"#,
    )
    .expect("flattened form JSON should deserialize");
    assert_eq!(
        result,
        BodyPartForm {
            id: String::from("body-1"),
            known_by: KnownByForm {
                known_by_scope: String::from("selected"),
            },
        }
    );

    let BodyPartFormNames { form_known_by, .. } = BodyPart {
        id: String::from("body-1"),
        known_by: KnownBy {
            known_by_scope: String::from("selected"),
        },
    }
    .form_names();
    assert_eq!(
        Render::<AttributeValue>::render(&form_known_by.form_known_by_scope).into_inner(),
        "known_by_scope"
    );
}

#[test]
fn form_flatten_supports_generic_child_components() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, Clone, PartialEq)]
    struct Child<'a, T: Clone> {
        label: &'a str,
        #[form]
        value: &'a T,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, Clone, PartialEq)]
    struct Parent<'a, T: Clone> {
        #[form(flatten)]
        child: Child<'a, T>,
    }

    let result: ParentForm<'static, String> =
        serde_json::from_str(r#"{"value":"hello"}"#).expect("generic flattened form should parse");
    let cloned = result.clone();
    assert_eq!(cloned, result);
    assert_eq!(
        format!("{result:?}"),
        r#"ParentForm { child: ChildForm { value: "hello" } }"#
    );
    assert_eq!(result.child.value, String::from("hello"));

    let value = String::from("rendered");
    let names = Parent {
        child: Child {
            label: "label",
            value: &value,
        },
    }
    .form_names();
    assert_eq!(
        Render::<AttributeValue>::render(&names.form_child.form_value).into_inner(),
        "value"
    );
}

#[test]
fn form_flatten_supports_referenced_child_components() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, PartialEq)]
    struct Child {
        #[form]
        name: String,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, PartialEq)]
    struct Parent<'a> {
        #[form(flatten)]
        child: &'a Child,
    }

    let result: ParentForm =
        serde_json::from_str(r#"{"name":"Ada"}"#).expect("referenced child form should parse");
    assert_eq!(
        result,
        ParentForm {
            child: ChildForm {
                name: String::from("Ada"),
            },
        }
    );

    let child = Child {
        name: String::from("Ada"),
    };
    let names = Parent { child: &child }.form_names();
    assert_eq!(
        Render::<AttributeValue>::render(&names.form_child.form_name).into_inner(),
        "name"
    );
}

#[tokio::test]
async fn action_form_flatten_accepts_urlencoded_payload() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    struct KnownBy {
        #[form]
        known_by_scope: String,
    }

    #[expect(dead_code)]
    #[derive(Cheers)]
    struct BodyPart {
        #[form]
        id: String,
        #[form(flatten)]
        known_by: KnownBy,
    }

    #[action(POST)]
    async fn submit_flattened_known_by(Form(form): Form<BodyPartForm>) -> String {
        format!("{}:{}", form.id, form.known_by.known_by_scope)
    }

    let app = axum::Router::new().action::<SubmitFlattenedKnownByAction>();
    let request = axum::http::Request::builder()
        .method("POST")
        .uri("/cheers/actions/submit_flattened_known_by")
        .header(header::HOST, "example.com")
        .header(header::ORIGIN, "https://example.com")
        .header("content-type", "application/x-www-form-urlencoded")
        .body(Body::from("id=body-1&known_by_scope=selected"))
        .expect("request should build");

    let response = app.oneshot(request).await.expect("router should respond");
    assert_eq!(response.status(), StatusCode::OK);
    let body = read_axum_body(response).await;
    assert_eq!(body, "body-1:selected");
}

#[test]
fn action_def_path_and_method() {
    #[action(POST)]
    #[expect(unused_variables)]
    async fn do_stuff(Path(name): Path<String>) {}

    assert_eq!(DoStuffAction::PATH, "/cheers/actions/do_stuff/{name}");
    assert_eq!(DoStuffAction::METHOD, axum::http::Method::POST);
}

#[test]
fn raw_action_names_drop_their_prefix() {
    #[action(POST)]
    #[expect(unused_variables)]
    async fn r#move(Path(r#type): Path<String>) {}

    assert_eq!(MoveAction::PATH, "/cheers/actions/move/{type}");
}

#[test]
fn action_def_no_path() {
    #[action(DELETE)]
    async fn remove_thing() {}

    assert_eq!(RemoveThingAction::PATH, "/cheers/actions/remove_thing");
    assert_eq!(RemoveThingAction::METHOD, axum::http::Method::DELETE);
}

#[test]
fn form_with_derive() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, Default, PartialEq)]
    struct Simple {
        #[form]
        name: String,
    }

    assert_eq!(
        SimpleForm::default(),
        SimpleForm {
            name: String::new()
        }
    );
}

#[test]
fn form_derive_without_fields_generates_only_form_type() {
    #[expect(dead_code)]
    #[derive(Cheers)]
    #[form_derive(Debug, Default, PartialEq)]
    struct Empty;

    assert_eq!(EmptyForm::default(), EmptyForm {});
}
