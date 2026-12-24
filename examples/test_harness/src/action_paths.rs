//! Path arguments of actions, as a browser sends them.

use std::sync::{Arc, Mutex};

use axum::{
    Router,
    extract::{Path, State},
    response::IntoResponse,
    routing::get,
};
use cheers::{
    components::{Doctype, Scripts},
    prelude::*,
};
use thirtyfour::prelude::*;

type Calls = Arc<Mutex<Vec<String>>>;

const VALUES: [&str; 6] = ["..", ".", "", "~", "a/../b", "%2e%2e"];

#[action(POST)]
async fn rename(
    Path((from, to)): Path<(String, String)>,
    State(calls): State<Calls>,
) -> PatchElements {
    calls
        .lock()
        .expect("lock the calls")
        .push(format!("rename {from:?} {to:?}"));
    PatchElements::new().element(Done {})
}

#[action(POST)]
async fn wipe(State(calls): State<Calls>) -> PatchElements {
    calls.lock().expect("lock the calls").push("wipe".into());
    PatchElements::new().element(Done {})
}

#[derive(Cheers)]
#[id]
struct Done {}

impl Render for Done {
    fn render_to(&self, buffer: &mut Buffer<Element>) {
        let DoneIds { id } = self.ids();
        html! {
            p id=id { "done" }
        }
        .render_to(buffer);
    }
}

fn cases() -> impl Iterator<Item = (&'static str, &'static str)> {
    VALUES
        .into_iter()
        .flat_map(|value| [(value, "wipe"), ("wipe", value)])
}

async fn page(Path(index): Path<usize>) -> impl IntoResponse {
    let (from, to) = cases().nth(index).expect("a known case");
    html! {
        Doctype;
        html lang="en" {
            head {
                title { "Rename" }
            }
            body {
                p id=(Done::id()) { "waiting" }
                button
                    type="button"
                    !on:click((
                        RenameAction {
                            from: from.to_owned(),
                            to: to.to_owned(),
                        }
                    ))
                { "Rename" }
                Scripts;
            }
        }
    }
}

#[tokio::test]
async fn any_path_value_reaches_its_own_action() {
    let calls = Calls::default();
    let router = cheers::router::new(
        Router::new()
            .route("/{index}", get(page))
            .action::<RenameAction>()
            .action::<WipeAction>(),
        cheers::router::Config::default(),
    )
    .expect("create app")
    .with_state(calls.clone());

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            for (index, (from, to)) in cases().enumerate() {
                app.goto(app.url(format!("/{index}"))).await?;
                app.query(By::XPath("//button[text()='Rename']"))
                    .and_clickable()
                    .first()
                    .await?
                    .click()
                    .await?;
                app.query(By::Id(Done::id().to_string()))
                    .with_text("done")
                    .first()
                    .await?;
                let called = std::mem::take(&mut *calls.lock().expect("lock the calls"));
                assert_eq!(called, [format!("rename {from:?} {to:?}")]);
            }
            Ok(())
        })
        .await
        .expect("rename every value");
}
