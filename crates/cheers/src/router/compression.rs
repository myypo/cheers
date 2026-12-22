use axum::{
    Router,
    body::{Body, HttpBody as _},
    http::{Extensions, HeaderMap, StatusCode, Version, header},
    middleware::map_response,
    response::Response,
};
use futures::{StreamExt as _, stream};
use tower_http::compression::{CompressionLayer, Predicate, predicate::SizeAbove};

/// Compresses the responses the client accepts compressed.
///
/// A chunk of a streamed body, such as an event or the first part of an `@async` page, is sent
/// before the body is polled for the next one, which may take long or fail. The encoder and the
/// connection each hold on to what they have for as long as the body they read is ready, so both
/// are given a body that is pending between chunks.
pub fn compress<S>(router: Router<S>) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    router
        .layer(map_response(pace_streamed_body))
        .layer(
            CompressionLayer::new().compress_when(SizeAbove::default().and(has_compressible_type)),
        )
        .layer(map_response(pace_encoded_body))
}

/// Marks a response whose body [`pace_streamed_body`] paced.
#[derive(Clone)]
struct Paced;

async fn pace_streamed_body(mut response: Response) -> Response {
    let buffered = response.body().size_hint().exact().is_some();
    if buffered || !is_compressible(response.headers()) {
        return response;
    }

    response.extensions_mut().insert(Paced);
    response.map(pace)
}

async fn pace_encoded_body(mut response: Response) -> Response {
    match response.extensions_mut().remove::<Paced>() {
        Some(Paced) => response.map(pace),
        None => response,
    }
}

fn pace(body: Body) -> Body {
    let chunks = stream::unfold(body.into_data_stream(), |mut chunks| async {
        tokio::task::yield_now().await;
        chunks.next().await.map(|chunk| (chunk, chunks))
    });
    // tower-http polls a body that has ended for its trailers.
    Body::from_stream(chunks.fuse())
}

fn has_compressible_type(_: StatusCode, _: Version, headers: &HeaderMap, _: &Extensions) -> bool {
    is_compressible(headers)
}

fn is_compressible(headers: &HeaderMap) -> bool {
    let mime_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim();

    mime_type.starts_with("text/")
        || matches!(
            mime_type,
            "application/javascript"
                | "application/x-javascript"
                | "application/json"
                | "application/xml"
                | "application/rss+xml"
                | "application/atom+xml"
                | "application/xhtml+xml"
                | "application/ld+json"
                | "application/manifest+json"
                | "application/x-web-app-manifest+json"
                | "image/svg+xml"
                | "font/ttf"
                | "font/otf"
                | "font/eot"
                | "application/vnd.ms-fontobject"
        )
}

#[cfg(test)]
mod tests {
    use std::{convert::Infallible, io, time::Duration};

    use axum::{body::Bytes, http::Request, response::IntoResponse, routing::get};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tower::ServiceExt as _;

    use super::*;

    const GZIP_HEADER_LEN: usize = 10;
    const PAGE: &str = "<p>A page long enough to be worth compressing</p>";

    async fn respond<R>(
        accept_encoding: &str,
        response: impl Fn() -> R + Clone + Send + Sync + 'static,
    ) -> Response
    where
        R: IntoResponse + 'static,
    {
        compress(Router::new().route("/", get(async move || response())))
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header(header::ACCEPT_ENCODING, accept_encoding)
                    .body(Body::empty())
                    .expect("request should build"),
            )
            .await
            .expect("router should respond")
    }

    fn encoding(response: &Response) -> Option<&str> {
        response
            .headers()
            .get(header::CONTENT_ENCODING)
            .map(|value| value.to_str().expect("encoding should be ASCII"))
    }

    #[tokio::test]
    async fn picks_the_encoding_the_client_prefers() {
        for (accept_encoding, want) in [
            ("gzip", Some("gzip")),
            ("br;q=0, gzip", Some("gzip")),
            ("gzip;q=1.0, br;q=0.1", Some("gzip")),
            ("br", Some("br")),
            ("identity", None),
            ("", None),
        ] {
            let response = respond(accept_encoding, || {
                ([(header::CONTENT_TYPE, "text/html")], PAGE)
            })
            .await;

            assert_eq!(encoding(&response), want, "{accept_encoding:?}");
        }
    }

    #[tokio::test]
    async fn compressible_responses_vary_on_accept_encoding() {
        for accept_encoding in ["gzip", "identity"] {
            let response = respond(accept_encoding, || {
                (
                    [
                        (header::CONTENT_TYPE, "text/html"),
                        (header::VARY, "Origin"),
                    ],
                    PAGE,
                )
            })
            .await;

            let vary: Vec<_> = response.headers().get_all(header::VARY).iter().collect();
            assert_eq!(vary, ["Origin", "accept-encoding"], "{accept_encoding:?}");
        }
    }

    #[tokio::test]
    async fn leaves_partial_and_incompressible_responses_alone() {
        let partial = respond("gzip", || {
            (
                StatusCode::PARTIAL_CONTENT,
                [
                    (header::CONTENT_TYPE, "text/plain"),
                    (header::CONTENT_RANGE, "bytes 0-48/100"),
                ],
                PAGE,
            )
        })
        .await;
        assert_eq!(encoding(&partial), None);

        let image = respond("gzip", || ([(header::CONTENT_TYPE, "image/png")], PAGE)).await;
        assert_eq!(encoding(&image), None);
    }

    #[tokio::test]
    async fn compresses_no_transform_responses() {
        let response = respond("gzip", || {
            (
                [
                    (header::CONTENT_TYPE, "text/html; charset=UTF-8"),
                    (header::CACHE_CONTROL, "no-transform"),
                ],
                PAGE,
            )
        })
        .await;

        assert_eq!(encoding(&response), Some("gzip"));
    }

    #[tokio::test]
    async fn a_body_that_fails_does_not_end_as_a_complete_response() {
        let response = respond("gzip", || {
            let body = stream::iter([
                Ok(Bytes::from_static(PAGE.as_bytes())),
                Err(io::Error::other("connection to the database lost")),
            ]);
            (
                [(header::CONTENT_TYPE, "text/html")],
                Body::from_stream(body),
            )
        })
        .await;

        assert_eq!(encoding(&response), Some("gzip"));
        let mut chunks = response.into_body().into_data_stream();
        let mut received = 0;
        let error = loop {
            match chunks
                .next()
                .await
                .expect("the body should end in an error")
            {
                Ok(chunk) => received += chunk.len(),
                Err(error) => break error,
            }
        };
        assert!(
            error
                .to_string()
                .contains("connection to the database lost")
        );
        assert!(
            received > GZIP_HEADER_LEN,
            "the chunk before the error should be sent"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn chunks_reach_the_client_before_the_body_blocks() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("listener should bind");
        let addr = listener
            .local_addr()
            .expect("listener should have an address");
        let (received_tx, received_rx) = std::sync::mpsc::channel::<()>();
        let received_rx = std::sync::Arc::new(std::sync::Mutex::new(received_rx));
        let page = get(async move || {
            let first = stream::iter([Ok::<_, io::Error>(Bytes::from_static(PAGE.as_bytes()))]);
            let blocking = stream::once(async move {
                received_rx
                    .lock()
                    .expect("lock should not be poisoned")
                    .recv_timeout(Duration::from_secs(5))
                    .map(|()| Bytes::from_static(b"received"))
                    .map_err(io::Error::other)
            });
            (
                [(header::CONTENT_TYPE, "text/html")],
                Body::from_stream(first.chain(blocking)),
            )
        });
        let app = compress(Router::new().route("/", page));
        let server = tokio::spawn(async move { axum::serve(listener, app).await });

        for accept_encoding in ["identity", "gzip"] {
            let mut client = tokio::net::TcpStream::connect(addr)
                .await
                .expect("client should connect");
            let request = format!(
                "GET / HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: {accept_encoding}\r\nConnection: close\r\n\r\n"
            );
            client
                .write_all(request.as_bytes())
                .await
                .expect("request should be sent");

            let mut response = Vec::new();
            loop {
                let read = client
                    .read_buf(&mut response)
                    .await
                    .expect("response should be readable");
                assert_ne!(read, 0, "{accept_encoding}: the response ended early");
                let body = response
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map_or(0, |headers| response.len() - headers - 4);
                // More than the gzip header with its chunk framing.
                if body > 2 * GZIP_HEADER_LEN {
                    break;
                }
            }
            received_tx.send(()).expect("the body should be waiting");
            client
                .read_to_end(&mut response)
                .await
                .expect("response should be readable");
            assert!(
                response.ends_with(b"0\r\n\r\n"),
                "{accept_encoding}: the first chunk arrived only after the body stopped blocking"
            );
        }

        server.abort();
    }

    #[tokio::test]
    async fn chunks_are_sent_before_the_body_ends() {
        for content_type in ["text/html", "text/event-stream"] {
            let response = respond("gzip", move || {
                let chunk = Ok::<_, Infallible>(Bytes::from_static(PAGE.as_bytes()));
                let body = stream::iter([chunk]).chain(stream::pending());
                (
                    [(header::CONTENT_TYPE, content_type)],
                    Body::from_stream(body),
                )
            })
            .await;
            assert_eq!(encoding(&response), Some("gzip"), "{content_type}");

            let mut chunks = response.into_body().into_data_stream();
            let mut received = 0;
            while received <= GZIP_HEADER_LEN {
                received += tokio::time::timeout(Duration::from_secs(5), chunks.next())
                    .await
                    .expect("the chunk should be flushed while the body is pending")
                    .expect("the body should still be open")
                    .expect("the body should not fail")
                    .len();
            }
        }
    }
}
