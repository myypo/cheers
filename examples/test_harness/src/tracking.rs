//! Delivery of tracked items by the client runtime.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    http::{StatusCode, header::RETRY_AFTER},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use cheers::{
    components::{Doctype, Scripts},
    prelude::*,
    track::{Batch, Item, TrackAction, TrackConfig},
};
use serde_json::{Value, json};
use thirtyfour::prelude::*;
use tokio::sync::watch;

fn props(items: &[Item<Value>]) -> Vec<Value> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Analytics(event) => Some(event.props.clone()),
            _ => None,
        })
        .collect()
}

fn viewed(items: &[Item<Value>], pathname: &str) -> Option<()> {
    items
        .iter()
        .any(|item| matches!(item, Item::PageView(view) if view.context.pathname == pathname))
        .then_some(())
}

/// An app with a page of buttons that each track their props, posting to `ingest`.
fn track_app<F>(
    buttons: Vec<(&'static str, Value)>,
    ingest: impl Fn(Batch<Value>) -> F + Clone + Send + Sync + 'static,
) -> Router
where
    F: Future<Output: IntoResponse> + Send + 'static,
{
    let page = get(move || {
        let buttons = buttons.clone();
        async move {
            html! {
                Doctype;
                html lang="en" {
                    head {
                        title { "Vault" }
                    }
                    body {
                        @for (label, props) in &buttons {
                            button type="button" !on:click((TrackAction(props))) { (label) }
                        }
                        Scripts;
                    }
                }
            }
        }
    });
    cheers::router::new(
        Router::new()
            .route("/", page)
            .route(
                "/left",
                get(|| async {
                    html! {
                        Doctype;
                        html lang="en" {
                            head {
                                title { "Left" }
                            }
                            body {
                                Scripts;
                            }
                        }
                    }
                }),
            )
            .route(
                "/_track",
                post(move |Json(batch): Json<Batch<Value>>| ingest(batch)),
            ),
        cheers::router::Config::default().track(TrackConfig::new("/_track")),
    )
    .expect("create app")
}

async fn click(app: &WebDriver, label: &str) -> WebDriverResult<()> {
    app.query(By::XPath(format!("//button[text()='{label}']")))
        .and_clickable()
        .first()
        .await?
        .click()
        .await
}

async fn click_all_at_once(app: &WebDriver) -> WebDriverResult<()> {
    app.execute(
        "document.querySelectorAll('button').forEach((button) => button.click())",
        vec![],
    )
    .await?;
    Ok(())
}

/// Has the page see its tab hidden, which chromedriver cannot do for real.
async fn hide(app: &WebDriver) -> WebDriverResult<()> {
    app.execute(
        "Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true }); \
         document.dispatchEvent(new Event('visibilitychange')); \
         delete document.visibilityState;",
        vec![],
    )
    .await?;
    Ok(())
}

/// Hides the tab over and over until the ingest route has counted `count` posts.
async fn hide_until(
    app: &WebDriver,
    posts: &watch::Receiver<usize>,
    count: usize,
) -> WebDriverResult<()> {
    tokio::time::timeout(Duration::from_secs(20), async {
        while *posts.borrow() < count {
            hide(app).await?;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Ok(())
    })
    .await
    .expect("hiding the tab should post what is queued")
}

async fn wait_for_props(app: &cheers::test::Session, expected: &[&str]) -> WebDriverResult<()> {
    app.wait_for_tracked(|items| {
        let props = props(items);
        expected
            .iter()
            .all(|expected| props.contains(&json!(expected)))
            .then_some(())
    })
    .await
}

async fn wait_for<T>(rx: &mut watch::Receiver<T>, f: impl FnMut(&T) -> bool) {
    tokio::time::timeout(Duration::from_secs(20), rx.wait_for(f))
        .await
        .expect("the ingest route should get there in time")
        .expect("the ingest route should still be mounted");
}

#[tokio::test]
async fn a_rejected_batch_is_dropped_without_blocking_later_items() {
    let (rejections, mut rejected) = watch::channel(0);
    let router = track_app(
        vec![("Bad", json!("bad")), ("Good", json!("good"))],
        move |batch| {
            let bad = props(&batch.items).contains(&json!("bad"));
            if bad {
                rejections.send_modify(|count| *count += 1);
            }
            async move {
                if bad {
                    StatusCode::UNPROCESSABLE_ENTITY
                } else {
                    StatusCode::ACCEPTED
                }
            }
        },
    );

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;

            click(&app, "Bad").await?;
            wait_for(&mut rejected, |count| *count == 1).await;
            click(&app, "Good").await?;
            app.wait_for_tracked(|items| props(items).contains(&json!("good")).then_some(()))
                .await?;

            assert_eq!(*rejected.borrow(), 1);
            Ok(())
        })
        .await
        .expect("drop the rejected batch");
}

#[tokio::test]
async fn a_failing_endpoint_is_retried_less_and_less_often() {
    const FAILURES: usize = 4;

    let attempts = Arc::new(Mutex::new(Vec::new()));
    let recorded = attempts.clone();
    let router = track_app(vec![], move |batch| {
        let mut attempts = recorded.lock().expect("lock attempts");
        // The page posts nothing but its page view.
        assert_eq!(batch.items.len(), 1);
        attempts.push(Instant::now());
        let status = if attempts.len() > FAILURES {
            StatusCode::ACCEPTED
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
        async move { status }
    });

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            Ok(())
        })
        .await
        .expect("deliver after the endpoint recovers");

    let attempts = attempts.lock().expect("lock attempts");
    assert_eq!(attempts.len(), FAILURES + 1);
    let last_gap = attempts[FAILURES] - attempts[FAILURES - 1];
    assert!(last_gap >= Duration::from_secs(3), "{last_gap:?}");
}

#[tokio::test]
async fn leaving_the_page_during_a_send_loses_nothing() {
    let (received, mut receiving) = watch::channel(false);
    let (release, released) = watch::channel(false);
    let router = track_app(vec![("Open", json!("open"))], move |batch| {
        let from_vault = viewed(&batch.items, "/").is_some();
        if from_vault {
            received.send_replace(true);
        }
        let mut released = released.clone();
        async move {
            if from_vault {
                let _ = released.wait_for(|released| *released).await;
            }
            StatusCode::ACCEPTED
        }
    });

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            wait_for(&mut receiving, |received| *received).await;
            click(&app, "Open").await?;
            app.goto(app.url("/left")).await?;
            release.send_replace(true);

            app.wait_for_tracked(|items| {
                viewed(items, "/")?;
                props(items).contains(&json!("open")).then_some(())
            })
            .await?;
            Ok(())
        })
        .await
        .expect("deliver what the page had tracked");
}

#[tokio::test]
async fn a_batch_leaves_room_for_other_requests_outliving_the_page() {
    // Two bytes per character, so counting characters would let more of these share a batch.
    let large = "é".repeat(4_000);
    let sizes = Arc::new(Mutex::new(Vec::new()));
    let recorded = sizes.clone();
    let router = track_app(vec![("Large", json!(large)); 5], move |batch| {
        let size = serde_json::to_vec(&batch.items).expect("serialize").len();
        recorded.lock().expect("lock sizes").push(size);
        async { StatusCode::ACCEPTED }
    });

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            click_all_at_once(&app).await?;
            app.wait_for_tracked(|items| (props(items).len() == 5).then_some(()))
                .await?;
            Ok(())
        })
        .await
        .expect("deliver every item");

    let sizes = sizes.lock().expect("lock sizes");
    assert!(sizes.iter().all(|size| *size <= 30_000), "{sizes:?}");
}

#[tokio::test]
async fn only_the_rejected_item_of_a_batch_is_dropped() {
    let router = track_app(
        vec![
            ("A", json!("a")),
            ("Bad", json!("bad")),
            ("B", json!("b")),
            ("C", json!("c")),
        ],
        |batch| {
            let bad = props(&batch.items).contains(&json!("bad"));
            async move {
                if bad {
                    StatusCode::UNPROCESSABLE_ENTITY
                } else {
                    StatusCode::ACCEPTED
                }
            }
        },
    );

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            click_all_at_once(&app).await?;
            wait_for_props(&app, &["a", "b", "c"]).await?;
            assert_eq!(props(&app.tracked()).len(), 3);
            Ok(())
        })
        .await
        .expect("deliver the valid items");
}

#[tokio::test]
async fn a_batch_that_keeps_failing_does_not_hold_back_later_items() {
    const FAILURES: usize = 4;

    let (failures, mut failed) = watch::channel(0);
    let router = track_app(
        vec![("Bad", json!("bad")), ("Good", json!("good"))],
        move |batch| {
            let bad = props(&batch.items).contains(&json!("bad"));
            if bad {
                failures.send_modify(|count| *count += 1);
            }
            async move {
                if bad {
                    StatusCode::INTERNAL_SERVER_ERROR
                } else {
                    StatusCode::ACCEPTED
                }
            }
        },
    );

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            click(&app, "Bad").await?;
            wait_for(&mut failed, |count| *count == FAILURES).await;

            click(&app, "Good").await?;
            wait_for_props(&app, &["good"]).await?;
            assert_eq!(*failed.borrow(), FAILURES);
            Ok(())
        })
        .await
        .expect("deliver the later item first");
}

/// An app whose ingest route takes page views, and anything else only once `recovered`. Counts the
/// posts of anything else, and records when it took each.
fn recovering_app(
    buttons: Vec<(&'static str, Value)>,
    recovered: watch::Receiver<bool>,
) -> (Router, watch::Receiver<usize>, Arc<Mutex<Vec<Instant>>>) {
    let (posts, posted) = watch::channel(0);
    let taken = Arc::new(Mutex::new(Vec::new()));
    let recorded = taken.clone();
    let router = track_app(buttons, move |batch| {
        let status = if props(&batch.items).is_empty() {
            StatusCode::ACCEPTED
        } else {
            posts.send_modify(|count| *count += 1);
            if *recovered.borrow() {
                recorded.lock().expect("lock taken").push(Instant::now());
                StatusCode::ACCEPTED
            } else {
                StatusCode::SERVICE_UNAVAILABLE
            }
        };
        async move { status }
    });
    (router, posted, taken)
}

#[tokio::test]
async fn hiding_the_tab_during_an_outage_does_not_use_up_the_attempts() {
    let (recover, recovered) = watch::channel(false);
    let (router, posted, _) = recovering_app(vec![("Open", json!("open"))], recovered);

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            click(&app, "Open").await?;
            hide_until(&app, &posted, 15).await?;
            recover.send_replace(true);
            wait_for_props(&app, &["open"]).await
        })
        .await
        .expect("deliver after the outage");
}

#[tokio::test]
async fn a_backlog_is_delivered_at_once_when_the_endpoint_recovers() {
    let (recover, recovered) = watch::channel(false);
    let (router, mut posted, taken) = recovering_app(
        vec![("A", json!("a")), ("B", json!("b")), ("C", json!("c"))],
        recovered,
    );

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            for label in ["A", "B", "C"] {
                click(&app, label).await?;
                hide(&app).await?;
            }
            // Three of its own sends in a row have the page wait several seconds for the next.
            let hidden = *posted.borrow();
            wait_for(&mut posted, |count| *count >= hidden + 3).await;
            recover.send_replace(true);
            wait_for_props(&app, &["a", "b", "c"]).await
        })
        .await
        .expect("deliver the backlog");

    let taken = taken.lock().expect("lock taken");
    let spread = taken[taken.len() - 1] - taken[0];
    assert!(spread < Duration::from_secs(1), "{spread:?}");
}

#[tokio::test]
async fn an_outage_of_the_network_loses_nothing() {
    let router = track_app(vec![("Open", json!("open"))], |_| async {
        StatusCode::ACCEPTED
    });

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            // Waits a hundredth of the time, so that minutes of retries take seconds.
            app.execute(
                "window.refused = 0; \
                 window.realFetch = window.fetch; \
                 window.fetch = () => { window.refused++; return Promise.reject(new TypeError()); }; \
                 const realSetTimeout = window.setTimeout; \
                 window.setTimeout = (run, ms) => realSetTimeout(run, ms / 100);",
                vec![],
            )
            .await?;
            click(&app, "Open").await?;
            tokio::time::timeout(Duration::from_secs(20), async {
                while app
                    .execute("return window.refused", vec![])
                    .await?
                    .convert::<usize>()?
                    < 25
                {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                WebDriverResult::Ok(())
            })
            .await
            .expect("keep trying while the network is down")?;

            app.execute("window.fetch = window.realFetch", vec![])
                .await?;
            wait_for_props(&app, &["open"]).await
        })
        .await
        .expect("deliver once the network is back");
}

#[tokio::test]
async fn a_batch_is_sent_when_other_requests_use_up_the_keepalive_quota() {
    let router = track_app(vec![("Open", json!("open"))], |_| async {
        StatusCode::ACCEPTED
    });

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await?;
            app.execute(
                "const realFetch = window.fetch; \
                 window.fetch = (url, init) => init?.keepalive \
                    ? Promise.reject(new TypeError()) \
                    : realFetch(url, init);",
                vec![],
            )
            .await?;
            click(&app, "Open").await?;
            wait_for_props(&app, &["open"]).await
        })
        .await
        .expect("deliver without keepalive");
}

#[tokio::test]
async fn retry_after_postpones_the_next_attempt() {
    let attempts = Arc::new(Mutex::new(Vec::new()));
    let recorded = attempts.clone();
    let router = track_app(vec![], move |_| {
        let mut attempts = recorded.lock().expect("lock attempts");
        attempts.push(Instant::now());
        let response: Response = if attempts.len() == 1 {
            (StatusCode::TOO_MANY_REQUESTS, [(RETRY_AFTER, "3")]).into_response()
        } else {
            StatusCode::ACCEPTED.into_response()
        };
        async move { response }
    });

    cheers::test::App::new(router)
        .await
        .expect("start the app")
        .run(|app| async move {
            app.goto(app.url("/")).await?;
            app.wait_for_tracked(|items| viewed(items, "/")).await
        })
        .await
        .expect("deliver after the wait");

    let attempts = attempts.lock().expect("lock attempts");
    let gap = attempts[1] - attempts[0];
    assert!(gap >= Duration::from_secs(3), "{gap:?}");
}
