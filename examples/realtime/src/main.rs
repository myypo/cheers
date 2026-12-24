use std::{collections::BTreeMap, sync::Mutex, time::Duration};

use axum::{
    Router,
    extract::{Path, State},
    routing::get,
};
use cheers::{
    components::{CssBundle, Doctype, Scripts, SvgSpritePreload, SvgSymbol},
    prelude::*,
};
use rand::RngExt as _;
use tokio::sync::broadcast::error::RecvError;

#[derive(Clone)]
struct Ctx {
    stocks: &'static Mutex<BTreeMap<String, (String, u32)>>,
    stocks_tx: tokio::sync::broadcast::Sender<(String, String, u32)>,
}

type StockRows = Vec<(String, String, u32)>;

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
                    SvgSpritePreload;
                    (MAIN_CSS)
                }
                body {
                    main { (self.children) }
                    Scripts;
                }
            }
        }
        .render_to(buffer);
    }
}

#[derive(Cheers)]
struct Stock<'a> {
    #[id]
    id: &'a str,
    name: &'a str,
    #[signal]
    price_cents: u32,
}

impl<'a> Render for Stock<'a> {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let StockSignals { signal_price_cents } = self.signals();
        let StockIds { id } = self.ids();

        let increment_action = IncrementStockAction {
            stock_id: self.id.to_owned(),
        };
        let dollar_price = format!("${:.2}", self.price_cents as f64 / 100.0);
        html! {
            section id=id {
                h3 { (SvgSymbol("icon-stock")) " " (self.name) }
                button
                    type="button"
                    aria:label={ "Increase " (self.name) " stock price by $1.00" }
                    !on:click(increment_action)
                {
                    "Price: "
                    output
                        aria:label={ (self.name) " current price" }
                        !signals(signal_price_cents: self.price_cents)
                    { (dollar_price) }
                    " (+$1.00)"
                }
            }
        }
        .render_to(buffer);
    }
}

async fn home_page(ctx: State<Ctx>) -> AsyncLazy<impl AsyncRender> {
    let get_stocks = async move || {
        tokio::time::sleep(Duration::from_millis(500)).await;
        ctx.stocks
            .lock()
            .expect("lock")
            .iter()
            .map(|(id, (name, price_cents))| (id.clone(), name.clone(), *price_cents))
            .collect::<StockRows>()
    };

    html! {
        Base {
            article !init(CreateSubscriptionAction) {
                @async {
                    @let stocks = get_stocks().await;
                    h1 { "Dwarven Stock Exchange" }
                    @for (id, name, price_cents) in stocks.iter() {
                        Stock id=(id.as_str()) name=(name.as_str()) price_cents=(*price_cents);
                    }
                    h2 { "Total Value" }
                    p   !text({
                            "'$' + ("
                            0
                            @for (id, _, _) in stocks.iter() {
                                "+"
                                (Stock::signal_price_cents(id.as_str()))
                            }
                            ") / 100"
                        }) {}
                } @else {
                    p { "Loading stocks..." }
                }
            }
        }
    }
}

#[action(PATCH)]
async fn increment_stock(Path(stock_id): Path<String>, ctx: State<Ctx>) -> PatchElements {
    let mut stocks = ctx.stocks.lock().expect("lock");
    let (name, price_cents) = stocks.get_mut(&stock_id).expect("stock exists");
    *price_cents += 100;
    if let Err(e) = ctx
        .stocks_tx
        .send((stock_id.clone(), name.clone(), *price_cents))
    {
        eprintln!("error sending stock update: {e}");
    };

    let stock = Stock {
        id: &stock_id,
        name,
        price_cents: *price_cents,
    };
    PatchElements::new().element(stock)
}

#[action(POST)]
async fn create_subscription(ctx: State<Ctx>) -> EventStream {
    println!("creating new subscription");
    EventStream::spawn(|tx| async move {
        let mut stocks_rx = ctx.stocks_tx.subscribe();
        loop {
            let (id, name, price_cents) = match stocks_rx.recv().await {
                Ok(update) => update,
                Err(RecvError::Lagged(skipped)) => {
                    eprintln!("subscription skipped {skipped} stock updates");
                    continue;
                }
                Err(RecvError::Closed) => return Ok::<_, SendError>(()),
            };
            let stock = Stock {
                id: &id,
                name: &name,
                price_cents,
            };
            tx.send(PatchElements::new().id(Stock::id(&id)).element(stock))?;
            println!("sent stock update for {id}: {name}");
        }
    })
}

const MAIN_CSS: CssBundle = include_css!("./main.css");
include_svg_sprite! {
    svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16" {
        symbol id="icon-stock" viewBox="0 0 16 16" {
            path d="M2 13h12v1H2z";
            path d="M3 11V6h2v5z";
            path d="M7 11V3h2v8z";
            path d="M11 11V8h2v3z";
        }
    }
}

fn app(ctx: Ctx) -> Result<Router, cheers::router::Error> {
    let router = cheers::router::new(
        Router::new()
            .route("/", get(home_page))
            .action::<IncrementStockAction>()
            .action::<CreateSubscriptionAction>(),
        cheers::router::Config::default(),
    )?;
    Ok(router.with_state(ctx))
}

#[tokio::main]
async fn main() {
    tokio::spawn(async {
        let stocks_tx = tokio::sync::broadcast::channel(16).0;
        let stocks = Box::leak(Box::new(Mutex::new(BTreeMap::from([
            (
                "IRONFIST".to_owned(),
                ("Ironfist Mining Co.".to_owned(), 15000),
            ),
            (
                "STONEBREW".to_owned(),
                ("Stonebrew Ale & Spirits".to_owned(), 28000),
            ),
            (
                "DEEPFORGE".to_owned(),
                ("Deepforge Steel Works".to_owned(), 37500),
            ),
            (
                "GEMBEARD".to_owned(),
                ("Gembeard Jewelers".to_owned(), 25000),
            ),
            (
                "MOUNTAINHEART".to_owned(),
                ("Mountainheart Excavations".to_owned(), 17500),
            ),
        ]))));

        let ctx = Ctx {
            stocks_tx: stocks_tx.clone(),
            stocks,
        };

        let update_ctx = ctx.clone();
        tokio::spawn(async move {
            use rand::rngs::StdRng;

            let stock_ids = [
                "IRONFIST",
                "STONEBREW",
                "DEEPFORGE",
                "GEMBEARD",
                "MOUNTAINHEART",
            ];
            let mut rng: StdRng = rand::make_rng();

            loop {
                tokio::time::sleep(Duration::from_millis(250)).await;

                let stock_id = stock_ids[rng.random_range(0..stock_ids.len())];
                let change: i64 = loop {
                    let c = rng.random_range(-10..=10);
                    if c != 0 {
                        break c;
                    }
                };

                let mut stocks = update_ctx.stocks.lock().expect("lock");
                if let Some((name, price)) = stocks.get_mut(stock_id) {
                    let new_price = (*price as i64 + change).max(1) as u32;
                    *price = new_price;

                    if let Err(e) =
                        update_ctx
                            .stocks_tx
                            .send((stock_id.to_owned(), name.clone(), new_price))
                    {
                        eprintln!("error sending stock update: {e}");
                    }
                }
            }
        });

        let app = cheers::subsecond::router(ctx, app).expect("create app");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:8080")
            .await
            .unwrap();
        axum::serve(listener, app).await.unwrap();
    })
    .await
    .unwrap();
}

#[cfg(test)]
mod tests {
    use cheers::test::{DiagnosticKind, PatchTarget};
    use thirtyfour::{prelude::*, stringmatch::StringMatchable};

    use super::*;

    #[tokio::test]
    async fn stock_increments() {
        let id = "whatever";
        let price_cents = 69;

        let stocks = Box::leak(Box::new(Mutex::new(BTreeMap::from([(
            id.to_owned(),
            ("yep".to_owned(), price_cents),
        )]))));
        let ctx = Ctx {
            stocks,
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };

        let app = cheers::router::new(
            Router::new()
                .route(
                    "/",
                    get(move || async move {
                        html! {
                            Base {
                                Stock id name="yep" price_cents;
                            }
                        }
                    }),
                )
                .action::<IncrementStockAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx);

        let app = cheers::test::App::new(app).await.unwrap();

        let button_selector = "//button[@aria-label='Increase yep stock price by $1.00']";
        let price_selector = "//*[@aria-label='yep current price']";
        app.run(|app| async move {
            app.goto(app.url("/")).await?;

            app.query(By::XPath(price_selector))
                .with_text("$0.69".match_full())
                .first()
                .await?;

            app.query(By::XPath(button_selector))
                .and_clickable()
                .first()
                .await?
                .click()
                .await?;

            let price = app
                .query(By::XPath(price_selector))
                .with_text("$1.69".match_full())
                .first()
                .await?;
            assert_eq!(price.text().await?, "$1.69");

            Ok(())
        })
        .await
        .expect("increment stock in browser");
    }

    #[derive(Cheers)]
    struct Note<'a> {
        #[id]
        id: u32,
        text: &'a str,
    }

    impl Render for Note<'_> {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            let NoteIds { id } = self.ids();
            html! {
                p id=id { (self.text) }
            }
            .render_to(buffer);
        }
    }

    #[action(POST)]
    async fn update_notes() -> EventBatch {
        EventBatch::new()
            .with(PatchElements::new().element(Note {
                id: 1,
                text: "first updated",
            }))
            .with(PatchElements::new().element(Note {
                id: 2,
                text: "second updated",
            }))
    }

    #[tokio::test]
    async fn event_batch_applies_every_event() {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };

        let app = cheers::router::new(
            Router::new()
                .route(
                    "/",
                    get(|| async {
                        html! {
                            Base {
                                Note id=1 text="first";
                                Note id=2 text="second";
                                button type="button" !on:click(UpdateNotesAction) { "Update" }
                            }
                        }
                    }),
                )
                .action::<UpdateNotesAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx);

        let app = cheers::test::App::new(app).await.unwrap();

        app.run(|app| async move {
            app.goto(app.url("/")).await?;

            app.query(By::XPath("//button[text()='Update']"))
                .and_clickable()
                .first()
                .await?
                .click()
                .await?;

            for (id, text) in [(1, "first updated"), (2, "second updated")] {
                app.query(By::Id(Note::id(id).to_string()))
                    .with_text(text.match_full())
                    .first()
                    .await?;
            }

            Ok(())
        })
        .await
        .expect("apply every event in a batch");
    }

    #[derive(Cheers)]
    struct RunButton;

    impl Render for RunButton {
        fn render_to(&self, buffer: &mut Buffer<Element>) {
            scoped_signal!(signal_running: bool);

            html! {
                button
                    type="button"
                    !on:click(MarkScriptRanAction)
                    !indicator(signal_running)
                    !attr("disabled": signal_running)
                { "Run" }
            }
            .render_to(buffer);
        }
    }

    #[action(POST)]
    async fn mark_script_ran() -> ExecuteScript {
        ExecuteScript::new(js_script! {
            "window.scriptRan = true"
        })
    }

    #[tokio::test]
    async fn a_script_response_finishes_the_request() {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };

        let app = cheers::router::new(
            Router::new()
                .route(
                    "/",
                    get(|| async {
                        html! {
                            Base {
                                RunButton;
                            }
                        }
                    }),
                )
                .action::<MarkScriptRanAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx);

        let app = cheers::test::App::new(app).await.unwrap();

        app.run(|app| async move {
            app.goto(app.url("/")).await?;

            let button = By::XPath("//button[text()='Run']");
            app.query(button.clone())
                .and_clickable()
                .first()
                .await?
                .click()
                .await?;

            let mut ran = false;
            for _ in 0..50 {
                ran = app
                    .execute("return window.scriptRan === true;", vec![])
                    .await?
                    .convert::<bool>()?;
                if ran {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(ran, "the script response should run");

            app.query(button)
                .and_enabled()
                .wait(Duration::from_secs(2), Duration::from_millis(100))
                .first()
                .await?;

            Ok(())
        })
        .await
        .expect("clear the indicator after a script response");
    }

    #[action(POST)]
    async fn insert_init_script() -> PatchElements {
        PatchElements::new().element(html! {
            div id="init-script-slot" {
                script !init({ "(window.inits ??= []).push('direct')" }) {}
                div {
                    script !init({ "(window.inits ??= []).push('nested')" }) {}
                }
            }
        })
    }

    #[tokio::test]
    async fn a_patched_script_runs_its_init_once() {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };

        let app = cheers::router::new(
            Router::new()
                .route(
                    "/",
                    get(|| async {
                        html! {
                            Base {
                                div id="init-script-slot" {}
                                button type="button" !on:click(InsertInitScriptAction) { "Insert" }
                            }
                        }
                    }),
                )
                .action::<InsertInitScriptAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx);

        cheers::test::App::new(app)
            .await
            .unwrap()
            .run(|app| async move {
                app.goto(app.url("/")).await?;
                app.query(By::XPath("//button[text()='Insert']"))
                    .and_clickable()
                    .first()
                    .await?
                    .click()
                    .await?;
                app.query(By::Css("#init-script-slot script"))
                    .first()
                    .await?;
                let mut inits = app
                    .execute("return window.inits ?? [];", vec![])
                    .await?
                    .convert::<Vec<String>>()?;
                inits.sort();
                assert_eq!(inits, ["direct", "nested"]);
                Ok(())
            })
            .await
            .expect("run a patched script's init once");
    }

    #[action(POST)]
    async fn sign_in() -> axum::response::Redirect {
        axum::response::Redirect::to("/hall")
    }

    #[action(POST)]
    async fn open_script_url() -> axum::response::Redirect {
        axum::response::Redirect::to("javascript:window.scriptUrlRan = true")
    }

    #[action(POST)]
    async fn show_notes() -> axum::response::Redirect {
        axum::response::Redirect::to("/#notes")
    }

    fn navigation_app() -> Router {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };

        cheers::router::new(
            Router::new()
                .route(
                    "/",
                    get(|| async {
                        html! {
                            Base {
                                Note id=1 text="first page";
                                button type="button" !on:click(SignInAction) { "Sign in" }
                                button type="button" !on:click(OpenScriptUrlAction) { "Open" }
                                button type="button" !on:click(ShowNotesAction) { "Notes" }
                            }
                        }
                    }),
                )
                .route(
                    "/hall",
                    get(|| async {
                        html! {
                            Base {
                                h1 { "Hall" }
                            }
                        }
                    }),
                )
                .action::<SignInAction>()
                .action::<OpenScriptUrlAction>()
                .action::<ShowNotesAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx)
    }

    #[tokio::test]
    async fn a_redirect_from_an_action_navigates_the_browser() {
        let app = cheers::test::App::new(navigation_app()).await.unwrap();

        app.run(|app| async move {
            app.goto(app.url("/")).await?;

            app.query(By::XPath("//button[text()='Sign in']"))
                .and_clickable()
                .first()
                .await?
                .click()
                .await?;

            app.query(By::XPath("//h1[text()='Hall']")).first().await?;
            assert_eq!(app.current_url().await?.path(), "/hall");
            assert!(
                app.find_all(By::Id(Note::id(1).to_string()))
                    .await?
                    .is_empty()
            );

            Ok(())
        })
        .await
        .expect("navigate after a redirect");
    }

    #[tokio::test]
    async fn a_redirect_to_a_script_url_does_not_run_it() {
        let app = cheers::test::App::new(navigation_app()).await.unwrap();

        app.run(|app| async move {
            app.goto(app.url("/")).await?;

            app.query(By::XPath("//button[text()='Open']"))
                .and_clickable()
                .first()
                .await?
                .click()
                .await?;
            tokio::time::sleep(Duration::from_millis(500)).await;

            let ran = app
                .execute("return window.scriptUrlRan === true;", vec![])
                .await?
                .convert::<bool>()?;
            assert!(!ran, "a redirect must not run a javascript: URL");
            assert_eq!(app.current_url().await?.path(), "/");

            Ok(())
        })
        .await
        .expect("ignore a redirect to a script URL");
    }

    #[tokio::test]
    async fn a_redirect_to_the_same_page_with_a_fragment_reloads_it() {
        let app = cheers::test::App::new(navigation_app()).await.unwrap();

        app.run(|app| async move {
            app.goto(app.url("/")).await?;
            app.execute(
                "document.body.insertAdjacentHTML('beforeend', '<p id=\"stale\"></p>');",
                vec![],
            )
            .await?;

            app.query(By::XPath("//button[text()='Notes']"))
                .and_clickable()
                .first()
                .await?
                .click()
                .await?;

            assert!(app.query(By::Id("stale")).not_exists().await?);
            let url = app.current_url().await?;
            assert_eq!((url.path(), url.fragment()), ("/", Some("notes")));

            Ok(())
        })
        .await
        .expect("reload the page on a redirect to its own URL");
    }

    /// Datastar binds the page from an undelayed `setTimeout`; holding it past the load event makes
    /// a navigation that does not wait for Datastar observably early.
    const HOLD_DATASTAR_SCRIPT: &str = r#"<script>
const nativeSetTimeout = window.setTimeout;
window.setTimeout = (callback, delay, ...args) =>
  nativeSetTimeout(callback, delay === undefined ? 500 : delay, ...args);
</script>"#;

    #[tokio::test]
    async fn goto_waits_for_datastar_without_live_reload() {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };

        let app = cheers::router::new(
            Router::new().route(
                "/",
                get(|| async {
                    // XSS SAFETY: static test script
                    let hold_datastar = cheers::Raw::dangerously_create(HOLD_DATASTAR_SCRIPT);
                    html! {
                        Doctype;
                        html {
                            body {
                                (hold_datastar)
                                Scripts;
                            }
                        }
                    }
                }),
            ),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx);

        let app = cheers::test::App::new(app).await.unwrap();

        app.run(|app| async move {
            app.goto(app.url("/")).await?;

            let ready = app
                .execute("return window.__cheersTestDatastarReady === true;", vec![])
                .await?
                .convert::<bool>()?;
            assert!(
                ready,
                "goto should return after Datastar has bound the page"
            );

            let live_reload_scripts = app
                .find_all(By::Css("script[data-cheers-runtime='live-reload']"))
                .await?;
            assert!(live_reload_scripts.is_empty());

            Ok(())
        })
        .await
        .expect("wait for datastar in browser");
    }

    #[action(POST)]
    async fn tag_request(headers: axum::http::HeaderMap) -> PatchElements {
        let text = match headers.get("x-trigger").map(|value| value.to_str()) {
            Some(Ok("save")) => "tagged save",
            _ => "untagged",
        };
        PatchElements::new().element(Note { id: 3, text })
    }

    #[tokio::test]
    async fn action_options_reach_the_request() {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };

        let app = cheers::router::new(
            Router::new()
                .route(
                    "/",
                    get(|| async {
                        let tag = TagRequestAction.options(
                            ActionOptions::new()
                                .header("X-Trigger", "save")
                                .open_when_hidden(true)
                                .request_cancellation(ActionCancellation::Cleanup),
                        );
                        html! {
                            Base {
                                Note id=3 text="waiting";
                                button type="button" !on:click(tag) { "Tag" }
                            }
                        }
                    }),
                )
                .action::<TagRequestAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx);

        cheers::test::App::new(app)
            .await
            .unwrap()
            .run(|app| async move {
                app.goto(app.url("/")).await?;
                app.query(By::XPath("//button[text()='Tag']"))
                    .and_clickable()
                    .first()
                    .await?
                    .click()
                    .await?;
                app.query(By::Id(Note::id(3).to_string()))
                    .with_text("tagged save".match_full())
                    .first()
                    .await?;
                Ok(())
            })
            .await
            .expect("send the action's header");
    }

    #[action(POST)]
    async fn search(axum::Form(_): axum::Form<BTreeMap<String, String>>) -> PatchElements {
        PatchElements::new().element(Note {
            id: 4,
            text: "searched",
        })
    }

    fn search_page(form: impl Render) -> axum::response::Html<String> {
        axum::response::Html(
            html! {
                Base {
                    Note id=4 text="idle";
                    (form)
                }
            }
            .render()
            .into_inner(),
        )
    }

    fn search_app() -> Router {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };
        cheers::router::new(
            Router::new()
                .route(
                    "/button",
                    get(|| async {
                        search_page(html! {
                            form {
                                input name="q";
                                button type="button" !on:click(SearchAction) { "Search" }
                            }
                        })
                    }),
                )
                .route(
                    "/outside",
                    get(|| async {
                        let search =
                            SearchAction.options(ActionOptions::new().form_id("search-form"));
                        search_page(html! {
                            form id="search-form" {
                                input name="q";
                            }
                            button type="button" !on:click(search) { "Search" }
                        })
                    }),
                )
                .route(
                    "/second",
                    get(|| async {
                        let search = SearchAction
                            .options(ActionOptions::new().form_selector("form.filters"));
                        search_page(html! {
                            form class="filters" name="tags" {
                                input name="tag";
                            }
                            form class="filters" name="query" {
                                input name="q";
                            }
                            button type="button" !on:click(search) { "Search" }
                        })
                    }),
                )
                .route(
                    "/patched",
                    get(|| async {
                        search_page(html! {
                            div id="patched" {}
                            button type="button" !on:click(PatchSearchFormAction) { "Load" }
                        })
                    }),
                )
                .route(
                    "/submit",
                    get(|| async {
                        search_page(html! {
                            form !on:submit(SearchAction) {
                                input name="q";
                                button type="submit" { "Search" }
                            }
                        })
                    }),
                )
                .route(
                    "/submit-button",
                    get(|| async {
                        search_page(html! {
                            form {
                                input name="q";
                                button type="submit" !on:click(SearchAction) { "Search" }
                            }
                        })
                    }),
                )
                .route(
                    "/no-implicit-submission",
                    get(|| async {
                        search_page(html! {
                            form {
                                input type="checkbox" name="q";
                                button type="button" !on:click(SearchAction) { "Search" }
                            }
                        })
                    }),
                )
                .route(
                    "/native",
                    get(|| async {
                        search_page(html! {
                            form action="/native" {
                                input name="q";
                                button type="button" !on:click(SearchAction) { "Search" }
                            }
                        })
                    }),
                )
                .route(
                    "/unrelated",
                    get(|| async {
                        search_page(html! {
                            Note id=3 text="waiting";
                            form {
                                input name="q" !on:input(TagRequestAction);
                                button type="submit" { "Search" }
                            }
                        })
                    }),
                )
                .action::<SearchAction>()
                .action::<PatchSearchFormAction>()
                .action::<TagRequestAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx)
    }

    #[action(POST)]
    async fn patch_search_form() -> PatchElements {
        PatchElements::new().element(html! {
            div id="patched" {
                form {
                    input name="q";
                    button type="button" !on:click(SearchAction) { "Search" }
                }
            }
        })
    }

    /// The forms the runtime warned about since the last call, by their opening tags.
    async fn form_warnings(app: &cheers::test::Session) -> WebDriverResult<Vec<String>> {
        Ok(app
            .take_diagnostics()
            .await?
            .into_iter()
            .map(|diagnostic| match diagnostic.kind {
                DiagnosticKind::FormSubmittedOutsideOnSubmit { form } => form,
                _ => panic!("expected a form warning: {diagnostic}"),
            })
            .collect())
    }

    #[tokio::test]
    async fn debug_builds_warn_about_forms_an_action_submits_outside_on_submit() {
        cheers::test::App::new(search_app())
            .await
            .unwrap()
            .run(|app| async move {
                for (path, warned) in [
                    ("/button", &["<form></form>"][..]),
                    ("/outside", &[r#"<form id="search-form"></form>"#]),
                    ("/second", &[r#"<form class="filters" name="tags"></form>"#]),
                    ("/submit", &[]),
                    ("/submit-button", &[]),
                    ("/no-implicit-submission", &[]),
                    ("/native", &[]),
                    ("/unrelated", &[]),
                ] {
                    app.goto(app.url(path)).await?;
                    let expected = if cfg!(debug_assertions) { warned } else { &[] };
                    assert_eq!(form_warnings(&app).await?, expected, "{path}");
                }

                app.goto(app.url("/patched")).await?;
                assert_eq!(form_warnings(&app).await?, [""; 0]);
                app.query(By::XPath("//button[text()='Load']"))
                    .and_clickable()
                    .first()
                    .await?
                    .click()
                    .await?;
                app.query(By::Css("#patched form")).first().await?;
                let expected = if cfg!(debug_assertions) {
                    &["<form></form>"][..]
                } else {
                    &[]
                };
                assert_eq!(form_warnings(&app).await?, expected);
                Ok(())
            })
            .await
            .expect("warn about forms an action submits outside on:submit");
    }

    #[action(POST)]
    async fn patch_absent_note() -> PatchElements {
        PatchElements::new()
            .element(Note {
                id: 3,
                text: "patched",
            })
            .element(Note {
                id: 9,
                text: "absent",
            })
    }

    #[action(POST)]
    async fn patch_absent_note_optionally() -> PatchElements {
        PatchElements::new()
            .optional()
            .element(Note {
                id: 3,
                text: "patched",
            })
            .element(Note {
                id: 9,
                text: "absent",
            })
    }

    #[action(POST)]
    async fn patch_element_without_id() -> PatchElements {
        PatchElements::new()
            .optional()
            .element(Note {
                id: 3,
                text: "patched",
            })
            .element(html! {
                p { "stray" }
            })
    }

    #[action(POST)]
    async fn patch_absent_selector() -> EventBatch {
        EventBatch::new()
            .with(
                PatchElements::new()
                    .selector("#absent")
                    .mode(PatchElementsMode::Inner)
                    .element("absent"),
            )
            .with(PatchElements::new().element(Note {
                id: 3,
                text: "patched",
            }))
    }

    fn diagnostics_app() -> Router {
        let ctx = Ctx {
            stocks: Box::leak(Box::new(Mutex::new(BTreeMap::new()))),
            stocks_tx: tokio::sync::broadcast::channel(1).0,
        };
        cheers::router::new(
            Router::new()
                .route(
                    "/",
                    get(|| async {
                        html! {
                            Base {
                                Note id=3 text="waiting";
                                button type="button" !on:click(PatchAbsentNoteAction) { "Absent" }
                                button type="button" !on:click(PatchAbsentNoteOptionallyAction) {
                                    "Optional"
                                }
                                button type="button" !on:click(PatchAbsentSelectorAction) {
                                    "Selector"
                                }
                                button type="button" !on:click(PatchElementWithoutIdAction) {
                                    "Without id"
                                }
                                button type="button" !on:click("window.cheersUndefined()") {
                                    "Throw"
                                }
                            }
                        }
                    }),
                )
                .action::<PatchAbsentNoteAction>()
                .action::<PatchAbsentNoteOptionallyAction>()
                .action::<PatchAbsentSelectorAction>()
                .action::<PatchElementWithoutIdAction>(),
            cheers::router::Config::default(),
        )
        .expect("create app")
        .with_state(ctx)
    }

    async fn click(app: &cheers::test::Session, text: &str) -> WebDriverResult<()> {
        app.query(By::XPath(format!("//button[text()='{text}']")))
            .and_clickable()
            .first()
            .await?
            .click()
            .await
    }

    async fn wait_for_patched_note(app: &cheers::test::Session) -> WebDriverResult<()> {
        app.query(By::Id(Note::id(3).to_string()))
            .with_text("patched".match_full())
            .first()
            .await?;
        Ok(())
    }

    #[tokio::test]
    async fn debug_builds_report_patches_without_a_target_unless_optional() {
        cheers::test::App::new(diagnostics_app())
            .await
            .unwrap()
            .run(|app| async move {
                app.goto(app.url("/")).await?;
                click(&app, "Optional").await?;
                wait_for_patched_note(&app).await?;
                assert_eq!(app.take_diagnostics().await?, []);

                for (button, kind) in [
                    (
                        "Absent",
                        DiagnosticKind::PatchTargetMissing {
                            target: PatchTarget::Id(Note::id(9).to_string()),
                        },
                    ),
                    (
                        "Selector",
                        DiagnosticKind::PatchTargetMissing {
                            target: PatchTarget::Selector("#absent".to_owned()),
                        },
                    ),
                    (
                        "Without id",
                        DiagnosticKind::PatchElementWithoutId {
                            element: "<p></p>".to_owned(),
                        },
                    ),
                ] {
                    app.goto(app.url("/")).await?;
                    click(&app, button).await?;
                    wait_for_patched_note(&app).await?;
                    let reported: Vec<_> = app
                        .take_diagnostics()
                        .await?
                        .into_iter()
                        .map(|diagnostic| (diagnostic.page, diagnostic.kind))
                        .collect();
                    let expected = if cfg!(debug_assertions) {
                        vec![("/".to_owned(), kind)]
                    } else {
                        Vec::new()
                    };
                    assert_eq!(reported, expected, "{button}");
                }
                Ok(())
            })
            .await
            .expect("report patches without a target");
    }

    #[tokio::test]
    async fn debug_builds_report_uncaught_errors() {
        cheers::test::App::new(diagnostics_app())
            .await
            .unwrap()
            .run(|app| async move {
                app.goto(app.url("/")).await?;
                click(&app, "Throw").await?;
                let diagnostics = app.take_diagnostics().await?;
                if cfg!(debug_assertions) {
                    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
                    assert!(
                        matches!(
                            &diagnostics[0].kind,
                            DiagnosticKind::UncaughtError { message }
                                if message.contains("cheersUndefined")
                        ),
                        "{}",
                        diagnostics[0]
                    );
                } else {
                    assert_eq!(diagnostics, []);
                }
                Ok(())
            })
            .await
            .expect("report uncaught errors");
    }

    #[tokio::test]
    async fn debug_builds_report_an_error_raised_just_before_navigating() {
        cheers::test::App::new(diagnostics_app())
            .await
            .unwrap()
            .run(|app| async move {
                app.goto(app.url("/")).await?;
                let note = Note::id(3).to_string();
                app.execute(
                    format!(
                        r#"
                        document.getElementById("{note}").remove();
                        window.dispatchEvent(
                          new ErrorEvent("error", {{ error: new Error("before navigating") }}),
                        );
                        location.assign("/");
                        "#
                    ),
                    vec![],
                )
                .await?;
                app.query(By::Id(note)).first().await?;
                app.wait_for_datastar().await?;
                let reported: Vec<_> = app
                    .take_diagnostics()
                    .await?
                    .into_iter()
                    .map(|diagnostic| (diagnostic.page, diagnostic.kind))
                    .collect();
                let expected = if cfg!(debug_assertions) {
                    vec![(
                        "/".to_owned(),
                        DiagnosticKind::UncaughtError {
                            message: "before navigating".to_owned(),
                        },
                    )]
                } else {
                    Vec::new()
                };
                assert_eq!(reported, expected);
                Ok(())
            })
            .await
            .expect("report an error raised just before navigating");
    }

    #[tokio::test]
    async fn a_test_takes_diagnostics_the_apps_middleware_turns_away() {
        let app = diagnostics_app().layer(axum::middleware::from_fn(
            |req: axum::extract::Request, next: axum::middleware::Next| async move {
                if req.uri().path() == "/cheers/diagnostics" {
                    return axum::response::IntoResponse::into_response(
                        axum::http::StatusCode::FORBIDDEN,
                    );
                }
                next.run(req).await
            },
        ));
        cheers::test::App::new(app)
            .await
            .unwrap()
            .run(|app| async move {
                app.goto(app.url("/")).await?;
                click(&app, "Absent").await?;
                wait_for_patched_note(&app).await?;
                let expected = usize::from(cfg!(debug_assertions));
                assert_eq!(app.take_diagnostics().await?.len(), expected);
                Ok(())
            })
            .await
            .expect("take diagnostics the app's middleware turns away");
    }

    #[tokio::test]
    #[cfg_attr(
        debug_assertions,
        should_panic(expected = "the app's pages reported diagnostics the test did not take")
    )]
    async fn a_test_fails_on_a_diagnostic_it_did_not_take() {
        cheers::test::App::new(diagnostics_app())
            .await
            .unwrap()
            .run(|app| async move {
                app.goto(app.url("/")).await?;
                click(&app, "Absent").await?;
                wait_for_patched_note(&app).await
            })
            .await
            .expect("run the test");
    }
}
