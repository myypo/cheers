//! Live reload of a page whose assets and sources change on disk.
//!
//! Has one test only, because it changes the current directory of its process.
#![cfg(debug_assertions)]

use std::{fs, time::Duration};

use axum::{Router, response::Html, routing::get};
use cheers::{
    __internal::{
        assets::{AssetSourceLocation, CssBundleRegistration, JsBundleRegistration},
        inventory,
    },
    Raw,
    components::{CssBundle, Doctype, JsBundle, Scripts},
    csp::{self, Csp},
    prelude::*,
};
use thirtyfour::prelude::*;

/// Resolves assets against the current directory, which the test points at a temporary one.
const LOCATION: AssetSourceLocation = AssetSourceLocation {
    manifest_dir: "",
    file: "page.rs",
    line: 1,
    column: 1,
};

const PAGE_CSS_FILE: &str = "dist/css/page.css";

inventory::submit! { CssBundleRegistration { location: LOCATION, css_file: "base.css", contents: "" } }
inventory::submit! { CssBundleRegistration { location: LOCATION, css_file: PAGE_CSS_FILE, contents: "" } }
inventory::submit! { CssBundleRegistration { location: LOCATION, css_file: "late/late.css", contents: "" } }
inventory::submit! { JsBundleRegistration { location: LOCATION, js_file: "page.js", contents: "" } }
inventory::submit! { JsBundleRegistration { location: LOCATION, js_file: "other.js", contents: "" } }

const BASE_CSS: CssBundle = CssBundle::__new(LOCATION, "base.css", "");
const PAGE_CSS: CssBundle = CssBundle::__new(LOCATION, PAGE_CSS_FILE, "");
const LATE_CSS: CssBundle = CssBundle::__new(LOCATION, "late/late.css", "");
const PAGE_JS: JsBundle = JsBundle::__new(LOCATION, "page.js", "");

/// Counts page loads and lets the test cut the live-reload connection.
const PREPARE: &str = r#"<script>
sessionStorage.loads = Number(sessionStorage.loads ?? 0) + 1;
window.logged = [];
console.error = (...args) => window.logged.push(args.join(" "));
const NativeWebSocket = window.WebSocket;
window.WebSocket = class extends NativeWebSocket {
  constructor(url) {
    super(window.offline ? "ws://127.0.0.1:1" : url);
    window.socket = this;
  }
};
</script>"#;

/// Runs once the stylesheets before it have loaded and before the page connects.
const SAVE_BEFORE_CONNECTING: &str = r#"<script>
const request = new XMLHttpRequest();
request.open("GET", "/save", false);
request.send();
</script>"#;

const STATE: &str = "const style = getComputedStyle(document.querySelector('p')); \
    return [style.color, style.backgroundColor, window.fromScript, Number(sessionStorage.loads), \
    [...document.querySelectorAll('link')].map((it) => it.getAttribute('href')), \
    window.logged.filter((it) => it.startsWith('Cheers could not')).join()];";

const CUT_CONNECTION: &str = "window.offline = true; window.socket.close();";
const RESTORE_CONNECTION: &str = "window.offline = false;";

#[derive(Debug)]
struct State {
    color: String,
    background: String,
    from_script: u32,
    loads: u32,
    stylesheets: Vec<String>,
    logged: String,
}

async fn state(app: &WebDriver) -> WebDriverResult<State> {
    let (color, background, from_script, loads, stylesheets, logged) =
        app.execute(STATE, vec![]).await?.convert()?;
    Ok(State {
        color,
        background,
        from_script,
        loads,
        stylesheets,
        logged,
    })
}

async fn wait_for(
    app: &WebDriver,
    what: &str,
    reached: impl Fn(&State) -> bool,
) -> WebDriverResult<State> {
    let mut last = None;
    for _ in 0..100 {
        // The page may be reloading.
        if let Ok(state) = state(app).await {
            if reached(&state) {
                return Ok(state);
            }
            last = Some(state);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for {what}: {last:?}");
}

/// Longer than it takes a change to reach the page.
async fn settle() {
    tokio::time::sleep(Duration::from_secs(1)).await;
}

fn color(color: &str) -> String {
    format!("p {{ color: {color}; }}")
}

fn write(path: &str, contents: impl AsRef<[u8]>) {
    fs::write(path, contents).expect("write the file");
}

fn page(scripts: &str, before_connecting: &'static str) -> String {
    // XSS SAFETY: static test scripts
    let prepare = Raw::dangerously_create(PREPARE);
    let before_connecting = Raw::dangerously_create(before_connecting);
    let scripts = Raw::dangerously_create(scripts);
    html! {
        Doctype;
        html lang="en" {
            head {
                title { "Live reload" }
                (prepare)
                (BASE_CSS)
                (LATE_CSS)
                (PAGE_CSS)
            }
            body {
                p { "Text" }
                (PAGE_JS)
                (before_connecting)
                (scripts)
            }
        }
    }
    .render()
    .into_inner()
}

/// `page` under a strict policy, with its scripts, which were rendered ahead, given the nonce.
fn strict_app(scripts: &'static str) -> Router {
    let render = async move || {
        let nonce = csp::nonce().expect("the response should have a nonce");
        let page = page(scripts, "")
            .replace("<script>", &format!("<script nonce=\"{nonce}\">"))
            .replace(
                "<script data-cheers-runtime",
                &format!("<script nonce=\"{nonce}\" data-cheers-runtime"),
            );
        Html(page)
    };
    cheers::router::new(
        Router::new().route("/", get(render)),
        cheers::router::Config::default().csp(Csp::strict()),
    )
    .expect("create the app with a policy")
}

const RED: &str = "rgb(255, 0, 0)";
const BLUE: &str = "rgb(0, 0, 255)";
const GREEN: &str = "rgb(0, 128, 0)";

#[tokio::test]
async fn a_page_follows_its_assets_and_sources() {
    let directory = std::env::temp_dir().join(format!("cheers-live-reload-{}", std::process::id()));
    fs::create_dir_all(directory.join("dist/css")).expect("create the directory");
    std::env::set_current_dir(&directory).expect("enter the directory");
    // Generated stylesheets are often ignored.
    write(".gitignore", "/dist\n/late\n");
    write("base.css", color("black"));
    write(PAGE_CSS_FILE, color("red"));
    write("page.js", "window.fromScript = 1;");
    write("other.js", "");
    write("page.rs", "");

    // Rendered before `App::new` turns live reload off.
    let scripts = Scripts.render().into_inner();
    assert!(scripts.contains("data-cheers-runtime=\"live-reload\""));
    let subsecond = scripts.contains("__cheersSubsecondLiveReloadStarted");
    let scripts: &'static str = scripts.leak();
    let cached = page(scripts, "");

    let router = cheers::router::new(
        Router::<()>::new()
            .route("/", get(move || async move { Html(page(scripts, "")) }))
            .route("/cached", get(move || async move { Html(cached) }))
            .route(
                "/saves-before-connecting",
                get(move || async move { Html(page(scripts, SAVE_BEFORE_CONNECTING)) }),
            )
            .route(
                "/save",
                get(|| async { write(PAGE_CSS_FILE, color("blue")) }),
            ),
        cheers::router::Config::default(),
    )
    .expect("create app");

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/saves-before-connecting")).await?;
            let initial = wait_for(&app, "the change made before connecting", |it| {
                it.color == BLUE && it.stylesheets.len() == 3
            })
            .await?;
            assert_eq!((initial.loads, initial.from_script), (1, 1));

            app.goto(app.url("/")).await?;
            write(PAGE_CSS_FILE, color("green"));
            let changed = wait_for(&app, "the changed stylesheet", |it| {
                it.color == GREEN && it.stylesheets.len() == 3
            })
            .await?;
            assert_eq!(changed.loads, 2);

            // Morphing the page keeps the new stylesheet when the server renders the same link.
            let link = &changed.stylesheets[2];
            let rendered = app
                .execute("return fetch('/').then((it) => it.text());", vec![])
                .await?
                .convert::<String>()?;
            assert!(rendered.contains(link), "{link} in {rendered}");

            // Saving in quick succession ends with the last contents.
            for step in 0..5 {
                write(PAGE_CSS_FILE, color(&format!("rgb({step}, 0, 0)")));
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
            write(PAGE_CSS_FILE, color("blue"));
            wait_for(&app, "the last of several changes", |it| {
                it.color == BLUE && it.stylesheets.len() == 3
            })
            .await?;

            write(PAGE_CSS_FILE, "p { color: red; } }");
            let broken = wait_for(&app, "the error", |it| !it.logged.is_empty()).await?;
            assert!(broken.logged.contains("parsing css"), "{broken:?}");
            assert_eq!(broken.color, BLUE);
            assert_eq!(broken.stylesheets.len(), 3);

            // Editors often replace a file instead of writing to it.
            write("dist/new.css", color("green"));
            fs::rename("dist/new.css", PAGE_CSS_FILE).expect("replace the file");
            wait_for(&app, "the replaced stylesheet", |it| it.color == GREEN).await?;

            // Builds often recreate their output, one level after the other.
            fs::remove_dir_all("dist").expect("remove the output");
            settle().await;
            fs::create_dir("dist").expect("create the output");
            settle().await;
            fs::create_dir("dist/css").expect("create the output");
            write(PAGE_CSS_FILE, color("red"));
            wait_for(&app, "the recreated stylesheet", |it| it.color == RED).await?;

            fs::create_dir_all("staged/css").expect("create the output");
            write("staged/css/page.css", color("blue"));
            fs::rename("dist", "previous").expect("move the output away");
            fs::rename("staged", "dist").expect("publish the output");
            wait_for(&app, "the published stylesheet", |it| it.color == BLUE).await?;
            write(PAGE_CSS_FILE, color("green"));
            wait_for(&app, "a change after publishing", |it| it.color == GREEN).await?;

            fs::create_dir("late").expect("create the directory");
            settle().await;
            write("late/late.css", "p { background-color: red; }");
            wait_for(&app, "a stylesheet missing at first", |it| {
                it.background == RED
            })
            .await?;

            write("other.js", "window.other = 1;");
            settle().await;
            assert_eq!(state(&app).await?.loads, 2);

            write("page.js", "window.fromScript = 2;");
            wait_for(&app, "the changed script", |it| {
                it.from_script == 2 && it.loads == 3 && it.color == GREEN
            })
            .await?;

            // As when the server restarts for a source file while an asset is being saved.
            app.execute(CUT_CONNECTION, vec![]).await?;
            settle().await;
            write(PAGE_CSS_FILE, color("red"));
            settle().await;
            app.execute(RESTORE_CONNECTION, vec![]).await?;
            let loads = if subsecond { 3 } else { 4 };
            wait_for(&app, "the change made while disconnected", |it| {
                it.color == RED && it.loads == loads
            })
            .await?;

            // An app may render a page once, with the URLs its assets had then.
            app.goto(app.url("/cached")).await?;
            settle().await;
            settle().await;
            let cached = state(&app).await?;
            assert!(cached.loads <= loads + 2, "{cached:?}");
            assert_eq!((cached.color.as_str(), cached.from_script), (RED, 2));
            write("page.js", "window.fromScript = 3;");
            wait_for(&app, "a changed script on a cached page", |it| {
                it.from_script == 3
            })
            .await?;

            if !subsecond {
                settle().await;
                let loads = state(&app).await?.loads;
                write("page.rs", "fn main() {}");
                wait_for(&app, "the changed source", |it| it.loads > loads).await?;
            }
            Ok(())
        })
        .await
        .expect("run the app");

    write(PAGE_CSS_FILE, color("red"));
    cheers::test::App::new(strict_app(scripts))
        .await
        .expect("start the app with a policy")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            wait_for(&app, "the initial page", |it| {
                it.color == RED && it.from_script == 3
            })
            .await?;
            settle().await;
            write(PAGE_CSS_FILE, color("blue"));
            wait_for(&app, "the changed stylesheet", |it| it.color == BLUE).await?;
            let loads = state(&app).await?.loads;
            write("page.js", "window.fromScript = 4;");
            wait_for(&app, "the changed script", |it| {
                it.from_script == 4 && it.loads > loads
            })
            .await?;
            Ok(())
        })
        .await
        .expect("run the app with a policy");

    fs::remove_dir_all(directory).expect("remove the directory");
}
