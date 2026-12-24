//! Pages under the policy of `Csp::strict`, alone and with Trusted Types.

use std::time::Duration;

use axum::{
    Router,
    http::{StatusCode, header::CONTENT_TYPE},
    routing::{get, post},
};
use cheers::{
    Raw,
    components::{Doctype, Scripts},
    csp::Csp,
    prelude::*,
    track::{Item, TrackAction, TrackConfig},
};
use thirtyfour::prelude::*;

#[derive(Cheers)]
#[id]
struct Greeting<'a> {
    text: &'a str,
}

impl Render for Greeting<'_> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let GreetingIds { id } = self.ids();
        scoped_signal!(signal_clicks: u32);
        html! {
            div id=id !signals(signal_clicks: 0) {
                button type="button" !on:click({ (signal_clicks) "++" }) { "Count" }
                button type="button" !on:click(GreetAction) { "Greet" }
                output !text(signal_clicks) {}
                p { (self.text) }
                script { "window.runs = (window.runs ?? 0) + 1;" }
                // XSS SAFETY: static test markup
                (Raw::<_, Element>::dangerously_create(INJECTED))
            }
        }
        .render_to(buffer);
    }
}

#[action(POST)]
async fn greet() -> EventBatch {
    EventBatch::new()
        .with(PatchElements::new().element(Greeting { text: "Hello" }))
        .with(PatchElements::new().element(html! {
            div id="patched" {
                iframe title="Frame" srcdoc="new" {}
                script { "window.inlineRuns = (window.inlineRuns ?? 0) + 1;" }
                script src="/added.js" {}
            }
        }))
        .with(ExecuteScript::new(js_script! {
            "document.body.dataset.executed = 'yes';"
        }))
}

/// Markup an attacker got into the page.
const INJECTED: &str = "<script>window.injected = true;</script>\
    <img src=\"data:,\" onerror=\"window.injected = true\">";

async fn load(text: &'static str) -> &'static str {
    tokio::time::sleep(Duration::from_millis(20)).await;
    text
}

fn app(csp: Csp) -> Router {
    let page = || async {
        html! {
            Doctype;
            html lang="en" {
                head {
                    title { "CSP" }
                    script {
                        "window.violations = [];"
                        "document.addEventListener('securitypolicyviolation', (event) => {"
                        "  window.violations.push(event.effectiveDirective);"
                        "});"
                        "try { Function('')(); window.evalAllowed = true; }"
                        "catch { window.evalAllowed = false; }"
                    }
                    Scripts;
                }
                body {
                    div id="patched" {
                        iframe title="Frame" srcdoc="old" {}
                    }
                    button type="button" !on:click((TrackAction(serde_json::json!({ "id": 7 })))) {
                        "Track"
                    }
                    @async {
                        section id="outer" {
                            Greeting text=(load("Streamed").await);
                            @async {
                                p id="inner" { (load("Nested").await) }
                            } @else {
                                p { "Loading nested" }
                            }
                        }
                    } @else {
                        section { "Loading" }
                    }
                }
            }
        }
    };
    cheers::router::new(
        Router::new()
            .route("/", get(page))
            .route(
                "/added.js",
                get(|| async {
                    (
                        [(CONTENT_TYPE, "text/javascript")],
                        "document.body.dataset.inlineRuns = window.inlineRuns;",
                    )
                }),
            )
            .route("/_track", post(async || StatusCode::ACCEPTED))
            .action::<GreetAction>(),
        cheers::router::Config::default()
            .csp(csp)
            .track(TrackConfig::new("/_track")),
    )
    .expect("router should build")
}

#[tokio::test]
async fn a_streamed_page_works_without_eval_and_blocks_scripts_without_the_nonce() {
    page_works_and_blocks_scripts(Csp::strict(), "script-src").await;
}

#[tokio::test]
async fn a_streamed_page_works_with_trusted_types() {
    let csp = Csp::strict()
        .directive("require-trusted-types-for", "'script'")
        .directive("trusted-types", "datastar");
    page_works_and_blocks_scripts(csp, "require-trusted-types-for").await;
}

async fn page_works_and_blocks_scripts(csp: Csp, eval_blocked_by: &'static str) {
    cheers::test::App::new(app(csp))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_datastar().await?;
            app.query(By::Css("#outer #inner")).first().await?;

            let count = app.query(By::XPath("//button[.='Count']")).first().await?;
            count.click().await?;
            app.query(By::Tag("output")).with_text("1").first().await?;

            let greet = app.query(By::XPath("//button[.='Greet']")).first().await?;
            greet.click().await?;
            app.query(By::XPath("//p[.='Hello']")).first().await?;
            app.query(By::Css("body[data-executed]")).first().await?;
            app.query(By::Css("#patched iframe[srcdoc='new']"))
                .first()
                .await?;
            app.query(By::Css("body[data-inline-runs='1']"))
                .first()
                .await?;

            let track = app.query(By::XPath("//button[.='Track']")).first().await?;
            track.click().await?;
            app.wait_for_tracked(|items| {
                items.iter().find_map(|item| match item {
                    Item::Analytics(event) if event.props["id"] == 7 => Some(()),
                    _ => None,
                })
            })
            .await?;

            let state = app
                .execute(
                    "return [window.injected === true, window.runs, window.evalAllowed, \
                     document.documentElement.hasAttribute('data-nonce'), window.violations];",
                    vec![],
                )
                .await?;
            let (injected, runs, eval_allowed, nonce_exposed, violations): (
                bool,
                u32,
                bool,
                bool,
                Vec<String>,
            ) = state.convert()?;
            assert!(!injected, "a script without the nonce should not run");
            assert_eq!(runs, 1, "a patch should not run a script again");
            assert!(!nonce_exposed, "Datastar should remove the nonce");
            assert!(!eval_allowed, "the policy should block `Function`");
            // `Function`, the injected script, and the injected handler on load and in the patch.
            assert_eq!(
                violations,
                [
                    eval_blocked_by,
                    "script-src-elem",
                    "script-src-attr",
                    "script-src-attr"
                ]
            );
            Ok(())
        })
        .await
        .expect("run the app");
}
