use std::{
    collections::{BTreeMap, HashSet},
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::{OnceLock, mpsc::Receiver},
    time::{Duration, Instant, SystemTime},
};

use axum::{
    Json, Router,
    body::Body,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use notify::{RecommendedWatcher, Watcher};
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use super::assets::{AssetFile, asset_files};

static LIVE_RELOAD_TX: OnceLock<broadcast::Sender<LiveReloadMessage>> = OnceLock::new();

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LiveReloadMessage {
    Reload,
    PatchApplied,
    /// The versions of assets by URL, for pages to compare with the ones they loaded.
    Assets {
        versions: BTreeMap<String, String>,
    },
}

#[derive(Debug, Deserialize)]
struct AsyncIslandRenderRequest {
    keys: Vec<String>,
}

#[derive(Debug, Serialize)]
struct AsyncIslandRenderResponse {
    islands: Vec<AsyncIslandRenderItem>,
}

#[derive(Debug, Serialize)]
struct AsyncIslandRenderItem {
    key: String,
    html: String,
}

fn hot_reload_tx() -> &'static broadcast::Sender<LiveReloadMessage> {
    LIVE_RELOAD_TX.get_or_init(|| {
        let (tx, _rx) = tokio::sync::broadcast::channel(42);
        tx
    })
}

fn notify_patch_applied() {
    let _ = hot_reload_tx().send(LiveReloadMessage::PatchApplied);
}

fn is_source_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == OsStr::new("rs"))
}

fn is_hot_reload_kind(kind: &notify::EventKind) -> bool {
    matches!(
        kind,
        notify::EventKind::Create(_) | notify::EventKind::Modify(_) | notify::EventKind::Remove(_)
    )
}

fn normalize_watch_path(path: &Path) -> PathBuf {
    let path = path.strip_prefix(".").unwrap_or(path);
    if path.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        path.to_path_buf()
    }
}

fn watch_directory(
    watcher: &mut RecommendedWatcher,
    watched: &mut HashSet<PathBuf>,
    path: &Path,
) -> notify::Result<()> {
    let path = normalize_watch_path(path);
    if !watched.insert(path.clone()) {
        return Ok(());
    }

    if let Err(e) = watcher.watch(&path, notify::RecursiveMode::NonRecursive) {
        watched.remove(&path);
        return Err(e);
    }

    Ok(())
}

fn watch_workspace_directories(
    watcher: &mut RecommendedWatcher,
    watched: &mut HashSet<PathBuf>,
) -> notify::Result<()> {
    watch_directory(watcher, watched, Path::new("."))?;

    let mut builder = ignore::WalkBuilder::new(".");
    // Treat ignore files as live-reload configuration even when the app is
    // not inside an initialized git repository (e.g. `cargo new --vcs none`).
    builder.require_git(false);

    for entry in builder.build() {
        let Ok(entry) = entry else {
            continue;
        };
        if !entry
            .file_type()
            .is_some_and(|file_type| file_type.is_dir())
        {
            continue;
        }

        let path = normalize_watch_path(entry.path());
        if path == Path::new(".") {
            continue;
        }

        // Individual directories can disappear between the ignore-aware walk and
        // the watch call. Keep live reload available for the rest of the tree.
        let _ = watch_directory(watcher, watched, &path);
    }

    Ok(())
}

fn forget_removed_paths(watched: &mut HashSet<PathBuf>, event: &notify::Event) {
    if !matches!(event.kind, notify::EventKind::Remove(_)) {
        return;
    }

    for path in &event.paths {
        watched.remove(&normalize_watch_path(path));
    }
}

fn event_may_add_watchable_directory(event: &notify::Event) -> bool {
    matches!(
        event.kind,
        notify::EventKind::Create(_) | notify::EventKind::Modify(_)
    ) && event.paths.iter().any(|path| path.is_dir())
}

fn request_host_authority(headers: &HeaderMap) -> Option<&str> {
    let host = headers.get(header::HOST)?.to_str().ok()?.trim();

    if host.is_empty()
        || host.contains('/')
        || host.contains('?')
        || host.contains('#')
        || host.contains('@')
    {
        return None;
    }

    Some(host)
}

fn authority_host(authority: &str) -> Option<&str> {
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, rest) = rest.split_once(']')?;
        if rest.is_empty() {
            return Some(host);
        }
        let port = rest.strip_prefix(':')?;
        if port.is_empty() || !port.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        return Some(host);
    }

    if authority.contains(['[', ']']) || authority.matches(':').count() > 1 {
        return None;
    }

    if let Some((host, port)) = authority.rsplit_once(':') {
        if host.is_empty() || port.is_empty() || !port.chars().all(|ch| ch.is_ascii_digit()) {
            return None;
        }
        return Some(host);
    }

    Some(authority)
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host.eq_ignore_ascii_case("localhost.") {
        return true;
    }

    host.parse::<std::net::IpAddr>()
        .is_ok_and(|addr| addr.is_loopback())
}

fn local_debug_host(headers: &HeaderMap) -> bool {
    request_host_authority(headers)
        .and_then(authority_host)
        .is_some_and(is_loopback_host)
}

async fn require_local_debug_host(req: axum::http::Request<Body>, next: Next) -> Response {
    if !local_debug_host(req.headers()) {
        return StatusCode::FORBIDDEN.into_response();
    }

    next.run(req).await
}

pub fn router<S>() -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    if crate::subsecond::enabled() {
        ensure_subsecond_bridge();
    }

    // Started lazily so a process that never renders the live-reload script never walks the
    // workspace.
    let handler = move |ws: WebSocketUpgrade| {
        if !crate::subsecond::enabled() {
            spawn_reload_watcher();
        }
        spawn_asset_poller();
        let rx = hot_reload_tx().subscribe();
        async move { ws.on_upgrade(move |socket| handle_socket(socket, rx)) }
    };

    let router = Router::new().route("/live-reload", get(handler));

    let router = if crate::subsecond::enabled() {
        router.route("/async-islands/render", post(render_async_islands))
    } else {
        router
    };

    router.layer(axum::middleware::from_fn(require_local_debug_host))
}

async fn render_async_islands(
    Json(request): Json<AsyncIslandRenderRequest>,
) -> Json<AsyncIslandRenderResponse> {
    let islands = crate::__internal::async_islands::render(&request.keys)
        .into_iter()
        .map(|(key, html)| AsyncIslandRenderItem { key, html })
        .collect();

    Json(AsyncIslandRenderResponse { islands })
}

fn current_assets() -> LiveReloadMessage {
    LiveReloadMessage::Assets {
        versions: asset_files()
            .into_iter()
            .filter_map(|asset| Some((asset.version()?, asset.url)))
            .map(|(version, url)| (url, version))
            .collect(),
    }
}

/// When a file was modified and its size.
type Stamp = (SystemTime, u64);

struct PolledAsset {
    file: AssetFile,
    seen: Option<Stamp>,
    announced: Option<Stamp>,
}

impl PolledAsset {
    /// Returns a changed asset once its file has stayed the same for two calls, because it may
    /// still be being written on the first.
    fn poll(&mut self) -> Option<(String, String)> {
        let metadata = self.file.metadata().ok()?;
        let stamp = Some((metadata.modified().ok()?, metadata.len()));
        if std::mem::replace(&mut self.seen, stamp) != stamp || self.announced == stamp {
            return None;
        }
        let version = self.file.version()?;
        self.announced = stamp;
        Some((self.file.url.clone(), version))
    }
}

/// Assets are polled because watching them means watching directories, which builds delete, replace
/// and create anew, and which are often ignored or outside the current directory.
fn spawn_asset_poller() {
    const INTERVAL: Duration = Duration::from_millis(100);

    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let mut assets: Vec<_> = asset_files()
            .into_iter()
            .map(|file| PolledAsset {
                file,
                seen: None,
                announced: None,
            })
            .collect();
        if assets.is_empty() {
            return;
        }

        std::thread::spawn(move || {
            loop {
                std::thread::sleep(INTERVAL);
                if hot_reload_tx().receiver_count() == 0 {
                    continue;
                }
                let versions: BTreeMap<_, _> =
                    assets.iter_mut().filter_map(PolledAsset::poll).collect();
                if !versions.is_empty() {
                    let _ = hot_reload_tx().send(LiveReloadMessage::Assets { versions });
                }
            }
        });
    });
}

/// Waits for an event and then until there are none for a moment, so that saving several files, or
/// one in several steps, reloads pages once and not too early.
fn next_events(events: &Receiver<notify::Event>) -> Option<Vec<notify::Event>> {
    const QUIET: Duration = Duration::from_millis(50);
    const LIMIT: Duration = Duration::from_millis(500);

    let mut batch = vec![events.recv().ok()?];
    let start = Instant::now();
    while start.elapsed() < LIMIT
        && let Ok(event) = events.recv_timeout(QUIET)
    {
        batch.push(event);
    }
    Some(batch)
}

fn spawn_reload_watcher() {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        std::thread::spawn(move || {
            let mut watched = HashSet::new();
            let (notify_tx, notify_rx) = std::sync::mpsc::channel();

            let mut watcher: RecommendedWatcher = match Watcher::new(
                move |res: Result<notify::Event, notify::Error>| {
                    let Ok(ev) = res else {
                        return;
                    };
                    if is_hot_reload_kind(&ev.kind) {
                        let _ = notify_tx.send(ev);
                    }
                },
                notify::Config::default(),
            ) {
                Ok(watcher) => watcher,
                Err(e) => {
                    tracing::error!("Failed to create file watcher: {e}");
                    return;
                }
            };

            if let Err(e) = watch_workspace_directories(&mut watcher, &mut watched) {
                tracing::error!("Failed to watch directory: {e}");
                return;
            }

            while let Some(events) = next_events(&notify_rx) {
                for event in &events {
                    forget_removed_paths(&mut watched, event);
                }
                if events.iter().any(event_may_add_watchable_directory) {
                    let _ = watch_workspace_directories(&mut watcher, &mut watched);
                }

                if events
                    .iter()
                    .flat_map(|event| &event.paths)
                    .any(|path| is_source_path(path))
                {
                    let _ = hot_reload_tx().send(LiveReloadMessage::Reload);
                }
            }
        });
    });
}

fn ensure_subsecond_bridge() {
    use std::sync::{Arc, Once};

    static START: Once = Once::new();
    START.call_once(|| {
        // Register before connecting so a fast initial patch cannot be missed.
        crate::subsecond::register_handler(Arc::new(notify_patch_applied));
        crate::subsecond::connect();
    });
}

async fn handle_socket(mut socket: WebSocket, mut rx: broadcast::Receiver<LiveReloadMessage>) {
    // Assets may have changed since the page loaded them, even in an earlier process.
    if send_message(&mut socket, current_assets()).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None => break,
                Some(Ok(_)) => {}
                Some(Err(e)) => {
                    tracing::debug!("Cheers live-reload WebSocket receive failed: {e}");
                    break;
                }
            },
            ev = rx.recv() => match ev {
                Ok(message) => {
                    if send_message(&mut socket, message).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    if send_message(&mut socket, LiveReloadMessage::Reload).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
            },
        }
    }
}

async fn send_message(
    socket: &mut WebSocket,
    message: LiveReloadMessage,
) -> Result<(), axum::Error> {
    let text = serde_json::to_string(&message).expect("live-reload message should serialize");
    socket.send(Message::Text(text.into())).await
}

#[cfg(test)]
mod tests {
    use axum::http::{HeaderMap, HeaderValue, Request};
    use tower::ServiceExt;

    use super::*;

    fn headers(host: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, HeaderValue::from_static(host));
        headers
    }

    #[test]
    fn local_debug_host_allows_loopback_ipv4() {
        assert!(local_debug_host(&headers("127.0.0.1:8080")));
    }

    #[test]
    fn local_debug_host_allows_loopback_ipv6() {
        assert!(local_debug_host(&headers("[::1]:8080")));
    }

    #[test]
    fn local_debug_host_allows_localhost() {
        assert!(local_debug_host(&headers("localhost:8080")));
    }

    #[test]
    fn local_debug_host_rejects_dns_rebinding_hostnames() {
        assert!(!local_debug_host(&headers("evil.example:8080")));
    }

    #[tokio::test]
    async fn router_rejects_non_local_live_reload_hosts_by_default() {
        let response = router::<()>()
            .oneshot(
                Request::builder()
                    .uri("/live-reload")
                    .header(header::HOST, "evil.example:8080")
                    .body(Body::empty())
                    .expect("request should build"),
            )
            .await
            .expect("router should respond");

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
}
