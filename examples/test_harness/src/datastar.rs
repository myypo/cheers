//! Behaviour of the vendored Datastar that Cheers documents or relies on.

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Form, Router,
    body::{Body, Bytes},
    extract::State,
    http::header::CONTENT_TYPE,
    response::{IntoResponse, Response},
    routing::get,
};
use cheers::{
    components::{Doctype, Scripts},
    prelude::*,
    test::DiagnosticKind,
};
use futures::StreamExt as _;
use thirtyfour::{prelude::*, stringmatch::StringMatchable};
use tokio::sync::Semaphore;

const RETRY_INTERVAL: Duration = Duration::from_millis(500);
const STABLE_AFTER: Duration = Duration::from_millis(50);

#[derive(Clone)]
struct Ctx {
    calls: Arc<AtomicUsize>,
    gate: Arc<Semaphore>,
}

impl Ctx {
    fn new() -> Self {
        Self {
            calls: Arc::default(),
            gate: Arc::new(Semaphore::new(0)),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    async fn wait_for_calls(&self, count: usize) {
        tokio::time::timeout(Duration::from_secs(20), async {
            while self.calls() < count {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the action should be requested in time");
    }
}

/// An event stream whose connection breaks before it ends.
fn broken_stream() -> Response {
    let chunks = [
        Ok(Bytes::from_static(b": connected\n\n")),
        Err(io::Error::other("the connection broke")),
    ];
    (
        [(CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(futures::stream::iter(chunks)),
    )
        .into_response()
}

#[derive(Cheers)]
struct DropConnection {
    options: ActionOptions,
}

impl Render for DropConnection {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        scoped_signal!(signal_requesting: bool);
        html! {
            button
                type="button"
                !on:click((DropConnectionAction.options(self.options.clone())))
                !indicator(signal_requesting)
                !attr("disabled": signal_requesting)
            { "Drop" }
        }
        .render_to(buffer);
    }
}

#[action(POST)]
async fn drop_connection(State(ctx): State<Ctx>) -> Response {
    ctx.calls.fetch_add(1, Ordering::SeqCst);
    broken_stream()
}

/// Breaks the first connection and keeps the others open.
#[action(GET)]
async fn subscribe(State(ctx): State<Ctx>) -> Response {
    if ctx.calls.fetch_add(1, Ordering::SeqCst) == 0 {
        return broken_stream();
    }
    EventStream::from_stream(futures::stream::pending::<PatchElements>()).into_response()
}

/// Stays connected for a while each time before breaking.
#[action(GET)]
async fn unstable(State(ctx): State<Ctx>) -> Response {
    ctx.calls.fetch_add(1, Ordering::SeqCst);
    let chunks = futures::stream::once(async { Ok(Bytes::from_static(b": connected\n\n")) }).chain(
        futures::stream::once(async {
            tokio::time::sleep(STABLE_AFTER * 2).await;
            Err(io::Error::other("the connection broke"))
        }),
    );
    (
        [(CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(chunks),
    )
        .into_response()
}

#[derive(Cheers)]
#[id]
#[form(name: String)]
struct Signup;

impl Render for Signup {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let SignupIds { id } = self.ids();
        let SignupFormNames { form_name } = self.form_names();
        scoped_signal!(signal_requesting: bool);
        let action = SignUpAction.options(
            ActionOptions::new()
                .form_id(Signup::id())
                .retry_interval(20)
                .retry_max_count(3),
        );
        html! {
            form id=id action="/" {
                input name=form_name required;
            }
            button
                type="button"
                !on:click(action)
                !indicator(signal_requesting)
                !attr("disabled": signal_requesting)
            { "Sign up" }
        }
        .render_to(buffer);
    }
}

/// Breaks the first connection and accepts the second.
#[action(POST)]
async fn sign_up(State(ctx): State<Ctx>, Form(form): Form<SignupForm>) -> Response {
    assert_eq!(form.name, "Balin");
    if ctx.calls.fetch_add(1, Ordering::SeqCst) == 0 {
        return broken_stream();
    }
    EventBatch::new().into_response()
}

#[derive(Cheers)]
#[form(row: u32)]
struct Row<'a> {
    #[id]
    id: u32,
    text: &'a str,
}

impl Render for Row<'_> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let RowIds { id } = self.ids();
        let RowFormNames { form_row } = self.form_names();
        html! {
            form id=id {
                input type="hidden" name=form_row value=(self.id);
                button type="button" !on:click(SaveRowAction) { (self.text) }
            }
        }
        .render_to(buffer);
    }
}

#[action(POST)]
async fn save_row(State(ctx): State<Ctx>, Form(form): Form<RowForm>) -> PatchElements {
    ctx.calls.fetch_add(1, Ordering::SeqCst);
    let _permit = ctx.gate.acquire().await;
    PatchElements::new().element(Row {
        id: form.row,
        text: "saved",
    })
}

#[derive(Cheers)]
#[id]
struct Rename<'a> {
    text: &'a str,
}

impl Render for Rename<'_> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let RenameIds { id } = self.ids();
        html! {
            form id=id {
                input type="hidden" name="id" value="7";
                button type="button" !on:click(RenameAction) { (self.text) }
            }
        }
        .render_to(buffer);
    }
}

#[action(POST)]
async fn rename() -> PatchElements {
    PatchElements::new().element(Rename { text: "Renamed" })
}

#[derive(Cheers)]
#[id]
struct Refreshed<'a> {
    text: &'a str,
}

impl Render for Refreshed<'_> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let RefreshedIds { id } = self.ids();
        html! {
            section id=id {
                div {
                    template { (self.text) }
                }
                @if self.text == "new" {
                    div {
                        script {
                            "window.runs = (window.runs ?? 0) + 1;"
                            "window.sawNextElement = document.querySelector('output') !== null;"
                        }
                        output { "Refreshed" }
                    }
                }
            }
        }
        .render_to(buffer);
    }
}

#[action(POST)]
async fn refresh() -> PatchElements {
    PatchElements::new().element(Refreshed { text: "new" })
}

#[derive(Cheers)]
struct Counters;

impl Render for Counters {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        scoped_signal!(signal_watched: u32);
        scoped_signal!(signal_other: u32);
        scoped_signal!(signal_patches: u32);
        html! {
            div !signals(signal_watched: 0, signal_other: 0, signal_patches: 0) {
                div !on_signal_patch({ (signal_patches) "++" })
                    !on_signal_patch_filter("{include: /watched/}") {}
                button type="button" !on:click({ (signal_other) "++" }) { "Other" }
                button type="button" !on:click({ (signal_watched) "++" }) { "Watched" }
                output !text(signal_patches) {}
            }
        }
        .render_to(buffer);
    }
}

#[derive(Cheers)]
struct Amount;

impl Render for Amount {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        scoped_signal!(signal_amount: u32);
        html! {
            div !signals(signal_amount: 5) {
                input type="number" !bind(signal_amount);
                output !text(signal_amount) {}
                button type="button" !on:click({ (signal_amount) " = ''" }) { "Clear" }
            }
        }
        .render_to(buffer);
    }
}

#[derive(Cheers)]
struct Debounced;

impl Render for Debounced {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        scoped_signal!(signal_edits: u32);
        html! {
            div !signals(signal_edits: 0) {
                input !on:input[debounce("1s")]({ (signal_edits) "++" });
                output !text(signal_edits) {}
            }
        }
        .render_to(buffer);
    }
}

#[derive(Cheers)]
struct Page<T> {
    children: T,
}

impl<T: Render> Render for Page<T> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        html! {
            Doctype;
            html lang="en" {
                head {
                    title { "Datastar" }
                }
                body {
                    (self.children)
                    Scripts;
                }
            }
        }
        .render_to(buffer);
    }
}

fn app(ctx: Ctx) -> Router {
    let fast_retries = || {
        ActionOptions::new()
            .retry_interval(20)
            .retry_scaler(1.0)
            .retry_max_count(3)
    };
    cheers::router::new(
        Router::new()
            .route(
                "/never",
                get(move || async move {
                    html! {
                        Page {
                            DropConnection options=(fast_retries().retry(ActionRetry::Never));
                        }
                    }
                }),
            )
            .route(
                "/bounded",
                get(move || async move {
                    html! {
                        Page {
                            DropConnection options=(fast_retries());
                        }
                    }
                }),
            )
            .route(
                "/subscribe",
                get(|| async {
                    let subscribe = SubscribeAction.options(
                        ActionOptions::new().retry_interval(RETRY_INTERVAL.as_millis() as u64),
                    );
                    html! {
                        Page {
                            button type="button" !on:click(subscribe) { "Subscribe" }
                        }
                    }
                }),
            )
            .route(
                "/rows",
                get(|| async {
                    html! {
                        Page {
                            Row id=1 text="first";
                            Row id=2 text="second";
                        }
                    }
                }),
            )
            .route(
                "/rename",
                get(|| async {
                    html! {
                        Page {
                            Rename text="Rename";
                        }
                    }
                }),
            )
            .route(
                "/app-names",
                get(|| async {
                    html! {
                        Page {
                            script { "let a, e, i, l, n, o, r, s, t; function c() {}" }
                            Refreshed text="old";
                        }
                    }
                }),
            )
            .route(
                "/scripts-twice",
                get(|| async {
                    html! {
                        Page {
                            script {
                                "window.requests = 0;"
                                "document.addEventListener('datastar-fetch', (e) => {"
                                "  if (e.detail.type === 'started') window.requests += 1;"
                                "});"
                            }
                            button type="button" !on:click(RefreshAction) { "Refresh" }
                            Refreshed text="old";
                            Scripts;
                        }
                    }
                }),
            )
            .route(
                "/refresh",
                get(|| async {
                    html! {
                        Page {
                            button type="button" !on:click(RefreshAction) { "Refresh" }
                            Refreshed text="old";
                        }
                    }
                }),
            )
            .route(
                "/counters",
                get(|| async {
                    html! {
                        Page {
                            Counters;
                        }
                    }
                }),
            )
            .route(
                "/amount",
                get(|| async {
                    html! {
                        Page {
                            Amount;
                        }
                    }
                }),
            )
            .route(
                "/sign_up",
                get(|| async {
                    html! {
                        Page {
                            Signup;
                        }
                    }
                }),
            )
            .route(
                "/debounced",
                get(|| async {
                    html! {
                        Page {
                            Debounced;
                        }
                    }
                }),
            )
            .route(
                "/unstable",
                get(|| async {
                    let subscribe = UnstableAction.options(
                        ActionOptions::new()
                            .retry_interval(10)
                            .retry_max_wait(STABLE_AFTER.as_millis() as u64)
                            .retry_max_count(2),
                    );
                    html! {
                        Page {
                            button type="button" !on:click(subscribe) { "Subscribe" }
                        }
                    }
                }),
            )
            .route(
                "/quotes",
                get(|| async {
                    html! {
                        Page {
                            Rename text="Rename";
                            button
                                type="button"
                                !on:click({
                                    "/* don't */ el.title.replace(/'/g, ''); // it's next\n"
                                    (RenameAction)
                                })
                            { "Quotes" }
                        }
                    }
                }),
            )
            .action::<RefreshAction>()
            .action::<UnstableAction>()
            .action::<SignUpAction>()
            .action::<DropConnectionAction>()
            .action::<SubscribeAction>()
            .action::<SaveRowAction>()
            .action::<RenameAction>(),
        cheers::router::Config::default(),
    )
    .expect("create app")
    .with_state(ctx)
}

async fn click(app: &WebDriver, label: &str) -> WebDriverResult<()> {
    app.query(By::XPath(format!("//button[text()='{label}']")))
        .and_clickable()
        .first()
        .await?
        .click()
        .await
}

async fn wait_for_output(app: &WebDriver, text: &str) -> WebDriverResult<()> {
    app.query(By::Css("output"))
        .with_text(text.match_full())
        .first()
        .await?;
    Ok(())
}

async fn is_true(app: &WebDriver, expression: &str) -> WebDriverResult<bool> {
    app.execute(format!("return {expression};"), vec![])
        .await?
        .convert()
}

/// Runs `script` in the page when a request is about to be retried.
async fn on_retrying(app: &WebDriver, script: &str) -> WebDriverResult<()> {
    app.execute(
        format!(
            "document.addEventListener('datastar-fetch', ({{ detail }}) => {{ \
                 if (detail.type === 'retrying') {{ {script} }} \
             }})"
        ),
        vec![],
    )
    .await?;
    Ok(())
}

async fn wait_until_enabled(app: &WebDriver) -> WebDriverResult<()> {
    app.query(By::Css("button")).and_enabled().first().await?;
    Ok(())
}

/// Returns how often the action on `path` was requested by the time it gave up.
async fn requests_until_giving_up(path: &'static str) -> usize {
    let ctx = Ctx::new();
    cheers::test::App::new(app(ctx.clone()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url(path)).await?;
            click(&app, "Drop").await?;
            ctx.wait_for_calls(1).await;
            wait_until_enabled(&app).await?;

            let diagnostics = app.take_diagnostics().await?;
            if cfg!(debug_assertions) {
                assert!(
                    matches!(
                        &*diagnostics,
                        [diagnostic] if matches!(
                            &diagnostic.kind,
                            DiagnosticKind::UnhandledRejection { message }
                                if message.starts_with("FetchFailed")
                        )
                    ),
                    "{diagnostics:?}"
                );
            }
            Ok(ctx.calls())
        })
        .await
        .expect("give up on the request")
}

#[tokio::test]
async fn an_action_told_never_to_retry_is_requested_once() {
    assert_eq!(requests_until_giving_up("/never").await, 1);
}

#[tokio::test]
async fn reconnecting_does_not_reset_the_retry_count() {
    assert_eq!(requests_until_giving_up("/bounded").await, 4);
}

#[tokio::test]
async fn showing_the_page_during_a_retry_delay_opens_one_connection() {
    let ctx = Ctx::new();
    cheers::test::App::new(app(ctx.clone()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/subscribe")).await?;
            // Chromedriver can't hide a tab for real.
            on_retrying(
                &app,
                "setTimeout(() => { \
                     for (const hidden of [true, false]) { \
                         Object.defineProperty(document, 'hidden', { value: hidden, configurable: true }); \
                         document.dispatchEvent(new Event('visibilitychange')); \
                     } \
                 });",
            )
            .await?;
            click(&app, "Subscribe").await?;
            ctx.wait_for_calls(2).await;
            tokio::time::sleep(RETRY_INTERVAL * 3).await;
            assert_eq!(ctx.calls(), 2);
            Ok(())
        })
        .await
        .expect("resume the subscription");
}

#[tokio::test]
async fn elements_sharing_an_action_do_not_abort_each_others_requests() {
    let ctx = Ctx::new();
    cheers::test::App::new(app(ctx.clone()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/rows")).await?;
            click(&app, "first").await?;
            click(&app, "second").await?;
            ctx.wait_for_calls(2).await;
            ctx.gate.add_permits(2);
            for id in [1, 2] {
                app.query(By::Id(Row::id(id).to_string()))
                    .with_text("saved".match_full())
                    .first()
                    .await?;
            }
            Ok(())
        })
        .await
        .expect("save both rows");
}

#[tokio::test]
async fn a_form_with_a_field_named_id_is_patched() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/rename")).await?;
            click(&app, "Rename").await?;
            app.query(By::XPath("//button[text()='Renamed']"))
                .first()
                .await?;
            Ok(())
        })
        .await
        .expect("patch the form");
}

#[tokio::test]
async fn a_patch_runs_its_new_scripts_once_and_updates_templates() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/refresh")).await?;
            for _ in 0..2 {
                click(&app, "Refresh").await?;
                wait_for_output(&app, "Refreshed").await?;
            }
            assert!(is_true(&app, "window.runs === 1 && window.sawNextElement").await?);
            assert!(
                is_true(
                    &app,
                    "document.querySelector('template').innerHTML === 'new'"
                )
                .await?
            );
            Ok(())
        })
        .await
        .expect("refresh the section");
}

#[tokio::test]
async fn the_runtime_leaves_top_level_names_to_the_app() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/app-names")).await?;
            assert!(
                is_true(
                    &app,
                    "typeof window.__ssrStream === 'function' && typeof c === 'function'"
                )
                .await?
            );
            Ok(())
        })
        .await
        .expect("load the runtime after a script of the app");
}

#[tokio::test]
async fn rendering_the_scripts_twice_starts_one_runtime() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/scripts-twice")).await?;
            click(&app, "Refresh").await?;
            wait_for_output(&app, "Refreshed").await?;
            assert!(is_true(&app, "window.requests === 1").await?);
            Ok(())
        })
        .await
        .expect("refresh the section once");
}

#[tokio::test]
async fn a_signal_patch_filter_leaves_out_other_signals() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/counters")).await?;
            wait_for_output(&app, "0").await?;
            click(&app, "Other").await?;
            click(&app, "Watched").await?;
            wait_for_output(&app, "1").await
        })
        .await
        .expect("count the watched patches");
}

#[tokio::test]
async fn a_bound_number_keeps_its_value_while_the_input_is_incomplete() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/amount")).await?;
            wait_for_output(&app, "5").await?;
            let input = app.find(By::Css("input")).await?;
            input.send_keys("e").await?;
            wait_for_output(&app, "5").await?;
            input.send_keys("1").await?;
            wait_for_output(&app, "50").await?;

            input.send_keys("e").await?;
            click(&app, "Clear").await?;
            wait_for_output(&app, "").await?;
            assert!(!is_true(&app, "document.querySelector('input').validity.badInput").await?);
            Ok(())
        })
        .await
        .expect("type an exponent");
}

#[tokio::test]
async fn a_stream_that_stayed_connected_keeps_reconnecting() {
    let ctx = Ctx::new();
    cheers::test::App::new(app(ctx.clone()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/unstable")).await?;
            click(&app, "Subscribe").await?;
            ctx.wait_for_calls(6).await;
            Ok(())
        })
        .await
        .expect("keep the subscription");
}

#[tokio::test]
async fn a_form_that_became_invalid_ends_its_request() {
    let ctx = Ctx::new();
    cheers::test::App::new(app(ctx.clone()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/sign_up")).await?;
            click(&app, "Sign up").await?;
            wait_until_enabled(&app).await?;
            assert_eq!(ctx.calls(), 0);

            on_retrying(&app, "document.querySelector('input').value = '';").await?;
            app.find(By::Css("input")).await?.send_keys("Balin").await?;
            click(&app, "Sign up").await?;
            ctx.wait_for_calls(1).await;
            wait_until_enabled(&app).await?;
            assert_eq!(ctx.calls(), 1);
            Ok(())
        })
        .await
        .expect("end the request");
}

#[tokio::test]
async fn a_form_removed_during_a_retry_delay_fails_its_request() {
    let ctx = Ctx::new();
    cheers::test::App::new(app(ctx.clone()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/sign_up")).await?;
            on_retrying(&app, "document.querySelector('form').remove();").await?;
            app.find(By::Css("input")).await?.send_keys("Balin").await?;
            click(&app, "Sign up").await?;
            ctx.wait_for_calls(1).await;
            wait_until_enabled(&app).await?;
            assert_eq!(ctx.calls(), 1);
            app.take_diagnostics().await?;
            Ok(())
        })
        .await
        .expect("fail the request");
}

#[tokio::test]
async fn a_retried_action_leaves_its_form_submittable() {
    let ctx = Ctx::new();
    cheers::test::App::new(app(ctx.clone()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/sign_up")).await?;
            app.find(By::Css("input")).await?.send_keys("Balin").await?;
            click(&app, "Sign up").await?;
            ctx.wait_for_calls(2).await;
            wait_until_enabled(&app).await?;
            assert!(
                is_true(
                    &app,
                    "document.querySelector('form') \
                         .dispatchEvent(new SubmitEvent('submit', { cancelable: true }))",
                )
                .await?
            );
            Ok(())
        })
        .await
        .expect("sign up on the second attempt");
}

#[tokio::test]
async fn moving_an_element_keeps_its_debounced_event() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/debounced")).await?;
            wait_for_output(&app, "0").await?;
            app.execute(
                "const input = document.querySelector('input'); \
                 input.dispatchEvent(new Event('input')); \
                 input.parentElement.append(input);",
                vec![],
            )
            .await?;
            wait_for_output(&app, "1").await
        })
        .await
        .expect("count the edit");
}

#[tokio::test]
async fn a_quote_in_a_comment_or_regex_does_not_hide_an_action() {
    cheers::test::App::new(app(Ctx::new()))
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/quotes")).await?;
            click(&app, "Quotes").await?;
            app.query(By::XPath("//button[text()='Renamed']"))
                .first()
                .await?;
            Ok(())
        })
        .await
        .expect("run the action");
}
