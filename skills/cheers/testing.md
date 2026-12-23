# Testing Cheers apps

Prefer the smallest test layer that proves the behavior.

## Layers

1. **Render tests, no browser**: instantiate a component, call `.render().into_inner()`, assert important markup/text/accessibility. Use for pure `Render`, component shape, generated ids/forms, and static semantics.
2. **Handler/router tests with injected state**: build the app router with deterministic `.with_state(...)` doubles. Use when behavior depends on state, use cases, extractors, or routing.
3. **Browser tests with `cheers::test::App`**: use only for client behavior: actions, Datastar patches, signals, form submission, navigation, timing, or page-shell integration.

## Render tests

```rust
#[test]
fn component_renders_expected_markup() {
    let html = MineShiftBriefing {
        briefing: briefing_fixture(),
    }
    .render()
    .into_inner();
    assert!(html.contains("<h1>Mine shift briefing</h1>"));
    assert!(html.contains("aria-label=\"Shift details\""));
}
```

Assert contracts, not incidental whitespace or attribute order. Avoid snapshots unless exact serialization is the behavior under test.

## Injected state

Use the app's normal state shape with deterministic doubles. Generic state and `Arc<dyn Trait>` state both work; choose whichever matches the app architecture:

```rust
struct ScriptedCrew {
    briefing: ShiftBriefing,
}
impl StaffTheMiningCrew for ScriptedCrew {
    fn briefing(&self) -> ShiftBriefing {
        self.briefing.clone()
    }
}
```

## Browser app

```rust
#[tokio::test]
async fn page_uses_injected_state() -> Result<(), Box<dyn std::error::Error>> {
    let app = cheers::router::new(
        Router::new().route("/", get(page)),
        cheers::router::Config::default(),
    )?
    .with_state(test_ctx());
    let app = cheers::test::App::new(app).await?;

    app.run(|app| async move {
        app.goto(app.url("/")).await?;
        let heading = app.find(By::Tag("h1")).await?;
        assert!(heading.text().await?.contains("Mine shift briefing"));
        Ok(())
    })
    .await?;
    Ok(())
}
```

Build tests with `cheers::router::new(...)`. Register any generated actions on the Axum router with `.action::<SomeAction>()` before `.with_state(...)`. Include `Scripts` on pages that exercise actions, signals, patches, or streams.

`App` connects to the WebDriver at `WEBDRIVER_URL`. When `CHEERS_TEST_BROWSER_POOL` names a directory, each `App` borrows a running Chromium from it, in a fresh browser context, instead of starting its own; whoever sets the variable stops those browsers after the run, as `scripts/nextest-chromedriver.sh` does for nextest. Open extra tabs and windows with the session's `new_tab` and `new_window`, which keep them in that context.

An `invalid session id` error on a page with an `input` or `textarea` usually means the machine has no fonts, which crashes Chromium. Install one, such as DejaVu.

## Actions and patches

Navigate, wait for the initial target, fill inputs by semantic selectors, click the real control, wait for the patched DOM, then assert final text/structure.

```rust
app.find(By::Css("input[name='name']"))
    .await?
    .send_keys("Balin")
    .await?;
app.query(By::Css("button"))
    .with_text("Save")
    .and_clickable()
    .first()
    .await?
    .click()
    .await?;
let row = app.find(By::Css("tbody tr:last-child")).await?;
assert!(row.text().await?.contains("Balin"));
```

Prefer clicking user-facing controls over invoking generated action URLs directly.

## Requests in flight

To check the page while an action request is pending (an indicator, a disabled button, a later
request overtaking it), hold it on the server instead of patching `window.fetch`:

```rust
let held = app.hold_action::<SaveAction>();
app.query(By::Css("button"))
    .with_text("Save")
    .and_clickable()
    .first()
    .await?
    .click()
    .await?;
held.reached().await?;
assert!(!app.find(By::Css("button")).await?.is_enabled().await?);
held.release();
```

`hold_action` runs the handler and withholds its response; `hold_action_request` holds the request
before the handler, so the server handles requests sent meanwhile first. Each call holds the next
request to that action; dropping the `HeldAction` releases it. A streaming response is held
before its body is produced, so the stream's own work hasn't run when `reached()` returns.

## Tracked items

`app.tracked()` returns the items the page posted to the endpoint set with
`Config::track(TrackConfig::new(path))` once the app's ingest route accepted them, and
`app.wait_for_tracked(|items| ..)` waits until a closure finds one. Mount an ingest route in the
router passed to `cheers::router::new`, such as `.route("/_track", post(|| async {
StatusCode::ACCEPTED }))`; a route added to the router it returns is not captured.

```rust
let props = app
    .wait_for_tracked(|items| {
        items.iter().find_map(|item| match item {
            Item::Analytics(event) => Some(event.props.clone()),
            _ => None,
        })
    })
    .await?;
```

## Diagnostics

In debug builds the runtime reports problems it finds in a page to the server, which logs them
with `tracing::warn!`: a patch whose targets are not on the page (unless marked
`PatchElements::optional`), a patch element with neither an id nor a selector to target, a form an action submits outside its `!on:submit`, a missing async
stream target, and uncaught errors and promise rejections, including Datastar expression errors.
`App::run` fails a test whose pages reported one, so fix the page rather than the test. A test that
expects a diagnostic takes it with `app.take_diagnostics()`, which first has the current page run
its pending checks and waits for every report the tab sent, including from the pages before it. Match on its `kind`, a `cheers::test::DiagnosticKind`, rather than on
its message:

```rust
use cheers::test::DiagnosticKind;

app.goto(app.url("/search")).await?;
let diagnostics = app.take_diagnostics().await?;
assert!(matches!(
    diagnostics[0].kind,
    DiagnosticKind::FormSubmittedOutsideOnSubmit { .. }
));
```

## Isolated browser component routes

When browser behavior matters but the full page is noise, mount a focused route:

```rust
async fn component_route(ctx: State<Ctx>) -> Rendered<String> {
    html! {
        Doctype;
        html {
            body {
                MyComponent data=(ctx.usecase.load());
            }
        }
    }
    .render()
}

Router::new()
    .route("/", get(page))
    .route("/components/my-component", get(component_route))
```

## Selector preference

Prefer selectors in this order:

1. Semantic HTML/accessibility: headings, landmarks, labels, captions, row/column headers, `aria-label`, `aria-labelledby`.
2. Generated Cheers ids when stable ids are already part of the component.
3. CSS classes or app-owned attributes that are part of the app contract.
4. `data-testid` only when no meaningful user-facing hook exists.
5. XPath only when CSS cannot express the relationship cleanly or while debugging.

```rust
let section = format!("section[aria-labelledby='{}']", MyComponent::id_title());
app.find(By::Css(&section)).await?;

let row = app
    .find(By::Css(
        "table[aria-label='Crew assignments'] tbody tr:nth-of-type(1)",
    ))
    .await?;
let text = row.text().await?;
assert!(text.contains("Mockli Gemfinder"));
assert!(text.contains("Gem QA face"));
```

Use exact text equality for narrow, stable text nodes. Avoid strict full-text matches for rows, cards, list items, or composite elements.

## Debugging WebDriver failures

Check that the route is mounted, test state has expected data, `Scripts` is present when client behavior is required, and assertions wait for a stable parent. Temporarily inspect `app.source().await?` if available. Prefer narrow selectors plus `contains` assertions over broad strict text waits.
