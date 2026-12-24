# Cheers

Cheers is an experimental **alpha-quality** fullstack hypermedia framework for Rust
inspired by [Datastar](https://data-star.dev).

It is designed from the ground up to solve issues I encountered when trying to
model highly dynamic and hierarchical data with
[Leptos](https://github.com/leptos-rs/leptos) and [Dioxus](https://github.com/dioxuslabs/dioxus),
then I stumbled on Datastar and after a quick evaluation, to my surprise
it fit my use-case so well that I begun building abstractions on top of it
and (back then) Jinja-like templates.

Cheers relates to Datastar the way Next.js relates to React - sorry for the jumpscare.
However, it is not guaranteed that it is going to stay this way as Cheers may eventually switch
to a completely custom JS solution or even WASM (very unlikely considering all of its downsides).

It uses [Maud](https://github.com/lambda-fairy/maud)-like macros for HTML templating,
[Datastar](https://github.com/starfederation/datastar) for client-side reactivity and
[Axum](https://github.com/tokio-rs/axum) as the HTTP server library

The repository currently contains:

- `cheers` - public library API
- `cargo-cheers` - Cargo subcommand with `cargo cheers fmt` and `cargo cheers subsecond` hot reload support
- Other crates in the repo are for internal-use only

## Minimal app

- `@async { ... } @else { ... }` suspense while the initial records load
- `scoped_signal!` for a component-local in-flight indicator
- `#[form(name: String)]` for a generated `DwarfListForm` type without storing form state
- `#[action(POST)]` plus `PatchElementsMode::Append` to add a new record into the list

<!-- readme-app:start -->
```rust no_run
use std::time::Duration;

use axum::{
    Router,
    extract::{Form, State},
    routing::get,
};
use cheers::{
    components::{Doctype, Scripts},
    prelude::*,
};

#[derive(Clone)]
struct Ctx;

#[derive(Cheers)]
struct Dwarf {
    name: String,
}

impl Render for Dwarf {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        html! {
            p {
                "Engraved name: "
                strong { (self.name) }
            }
        }
        .render_to(buffer);
    }
}

#[derive(Cheers)]
#[id]
#[form(name: String)]
struct DwarfList {
    dwarfs: Vec<Dwarf>,
}

impl Render for DwarfList {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let DwarfListIds { id } = self.ids();
        let DwarfListFormNames { form_name } = self.form_names();

        scoped_signal!(signal_forging: bool);

        html! {
            section {
                h2 { "Add Dwarf Record" }
                form {
                    label {
                        "Dwarf Name"
                        input name=form_name;
                    }
                    button
                        type="submit"
                        !on:click((ForgeRecordAction {}))
                        !indicator(signal_forging)
                        !attr("disabled": signal_forging)
                    { "Engrave" }
                }
                h2 { "Dwarf List" }
                ul id=id {
                    @for d in &self.dwarfs {
                        li { (d) }
                    }
                }
            }
        }
        .render_to(buffer);
    }
}

async fn hall_of_ancestors(_: State<Ctx>) -> AsyncLazy<impl AsyncRender> {
    let thorin = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        Dwarf {
            name: String::from("Thorin Ironmantle"),
        }
    };

    html! {
        Doctype;
        html {
            body {
                main {
                    h1 { "⛏ The Deep Halls" }
                    @async {
                        @let dwarfs = vec![thorin.await];
                        DwarfList dwarfs;
                    } @else {
                        p { "Consulting the elder runes..." }
                    }
                }
                Scripts;
            }
        }
    }
}

#[action(POST)]
async fn forge_record(_: State<Ctx>, Form(form): Form<DwarfListForm>) -> PatchElements {
    tokio::time::sleep(Duration::from_millis(500)).await;

    let new_record = Dwarf { name: form.name };

    PatchElements::new()
        .id(DwarfList::id())
        .mode(PatchElementsMode::Append)
        .element(html! {
            li { (new_record) }
        })
}

fn app(ctx: Ctx) -> Result<Router, cheers::router::Error> {
    let router = cheers::router::new(
        Router::new()
            .route("/", get(hall_of_ancestors))
            .action::<ForgeRecordAction>(),
        cheers::router::Config::default(),
    )?;
    Ok(router.with_state(ctx))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let app = cheers::subsecond::router(Ctx, app)?;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use thirtyfour::{prelude::*, stringmatch::StringMatchable};

    use super::*;

    #[tokio::test]
    async fn forge_record_action_updates_the_page() {
        let app = cheers::test::App::new(app(Ctx).expect("create test app"))
            .await
            .expect("start browser app");

        app.run(|app| async move {
            app.goto(app.url("/")).await?;

            app.query(By::Css("li"))
                .with_text("Engraved name: Thorin Ironmantle".match_full())
                .first()
                .await?;

            app.find(By::Css("input[name='name']"))
                .await?
                .send_keys("Balin Stonehelm")
                .await?;

            app.query(By::Css("button"))
                .with_text("Engrave".match_full())
                .and_clickable()
                .first()
                .await?
                .click()
                .await?;

            let new_record = app
                .query(By::Css("li"))
                .with_text("Engraved name: Balin Stonehelm".match_full())
                .first()
                .await?;

            assert_eq!(new_record.text().await?, "Engraved name: Balin Stonehelm");

            Ok(())
        })
        .await
        .expect("action should update the page");
    }
}
```
<!-- readme-app:end -->

## Hot reload

In debug builds, open pages follow the files you save: stylesheets are swapped in place, and changed
scripts and rebuilt apps reload the page. Rebuilding is up to you, for example with `cargo watch`.

`cargo cheers subsecond` also rebuilds. It patches the running app without restarting it, and pages
keep their signals and inputs. It needs [`dioxus-cli`](https://crates.io/crates/dioxus-cli), and the
app has to create its router with `cheers::subsecond::router`, as above. Restart it after changing
the type of the router's state or a type inside it, which can crash the running app.

## Tracking

With a `TrackConfig`, every page that renders `Scripts` reports its page view and uncaught
exceptions to a route of your app. `TrackAction` adds events of your own:

```rust
use axum::{Router, http::StatusCode, routing::post};
use cheers::{
    prelude::*,
    track::{Item, TrackConfig, TrackRequest},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum LedgerEvent {
    VaultOpened { vault_id: u64 },
}

fn open_vault_button(vault_id: u64) -> impl Render {
    html! {
        button !on:click((TrackAction(LedgerEvent::VaultOpened { vault_id }))) { "Open vault" }
    }
}

async fn ingest(track: TrackRequest<LedgerEvent>) -> StatusCode {
    for item in track.batch.items {
        match item {
            Item::PageView(view) => println!("viewed {}", view.context.pathname),
            Item::Analytics(event) => match event.props {
                LedgerEvent::VaultOpened { vault_id } => println!("opened vault {vault_id}"),
            },
            Item::Exception(exception) => println!("failed: {}", exception.message),
        }
    }
    StatusCode::ACCEPTED
}

fn app() -> Result<Router, cheers::router::Error> {
    let track = TrackConfig::new("/_track").service("guild-ledger");

    cheers::router::new(
        Router::new().route("/_track", post(ingest)),
        cheers::router::Config::default().track(track),
    )
}
```

Failed batches are sent again, so an item can arrive twice or out of order. See
[`examples/track`](examples/track/src/main.rs) for a complete app.

## Content Security Policy

`Config::csp` sends pages with a strict [Content Security Policy], so browsers run only the scripts
your app rendered, and Datastar works without `unsafe-eval`:

```rust
use cheers::{csp::Csp, router::Config};

let config = Config::default().csp(Csp::strict().directive("frame-ancestors", "'none'"));
```

Scripts rendered with `html!` get the nonce the policy asks for. The `cheers::csp` docs cover other
scripts, pages added after `cheers::router::new`, and what the policy doesn't protect from.

[Content Security Policy]: https://developer.mozilla.org/en-US/docs/Web/HTTP/Guides/CSP

## Acknowledgements

See [NOTICE.md](NOTICE.md) for third-party license notices.

- Cheers uses and vendors [Datastar](https://github.com/starfederation/datastar) modified runtime code.
- Most of the current templating code was taken from [vidhanio/hypertext](https://github.com/vidhanio/hypertext).
- `cargo cheers fmt` formatter is based on [Jeosas/maudfmt](https://github.com/Jeosas/maudfmt).
- `skills/cheers-design` adapts ideas and structure from [pbakaus/impeccable](https://github.com/pbakaus/impeccable).
