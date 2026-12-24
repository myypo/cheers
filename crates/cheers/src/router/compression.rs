use std::io::{self, Write as _};

use axum::{
    Router,
    body::{Body, Bytes, HttpBody as _},
    http::{Extensions, HeaderMap, HeaderValue, StatusCode, Version, header},
    middleware::map_response,
    response::Response,
    routing::{MethodRouter, get},
};
use brotli::enc::BrotliEncoderParams;
use flate2::{Compression, write::GzEncoder};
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

/// Serves `contents` from copies compressed here, at levels too slow to use for each response.
///
/// There is no Zstandard copy: Brotli's is smaller, and browsers that accept Zstandard accept
/// Brotli too. Other clients get theirs from [`compress`].
pub fn precompressed<S>(headers: HeaderMap, contents: String) -> io::Result<MethodRouter<S>>
where
    S: Clone + Send + Sync + 'static,
{
    let mut gzip = GzEncoder::new(Vec::new(), Compression::best());
    gzip.write_all(contents.as_bytes())?;
    let gzip = Bytes::from(gzip.finish()?);

    let mut brotli = Vec::new();
    brotli::BrotliCompress(
        &mut contents.as_bytes(),
        &mut brotli,
        &BrotliEncoderParams::default(),
    )?;
    let brotli = Bytes::from(brotli);

    let contents = Bytes::from(contents);
    let select_copy = move |mut response: Response| {
        let encoding = response.headers().get(header::CONTENT_ENCODING);
        let copy = match encoding.map(HeaderValue::as_bytes) {
            Some(b"gzip") => Some(gzip.clone()),
            Some(b"br") => Some(brotli.clone()),
            _ => None,
        };
        if let Some(copy) = copy {
            *response.body_mut() = Body::from(copy);
        }
        async { response }
    };

    Ok(get(async move || (headers, contents))
        // Only picks the encoding: it compresses a body as it is read, and this one never is.
        .route_layer(
            CompressionLayer::new()
                .no_zstd()
                .compress_when(SizeAbove::new(0)),
        )
        .route_layer(map_response(select_copy)))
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

pub fn mime_type(headers: &HeaderMap) -> &str {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim()
}

fn is_compressible(headers: &HeaderMap) -> bool {
    let mime_type = mime_type(headers);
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
    use std::{convert::Infallible, sync::Arc, time::Duration};

    use async_compression::tokio::bufread::{BrotliDecoder, GzipDecoder, ZstdDecoder};
    use axum::{
        body::{BodyDataStream, to_bytes},
        http::{Method, Request},
        response::IntoResponse,
    };
    use tokio::{
        io::{AsyncRead, AsyncReadExt as _},
        sync::Semaphore,
    };
    use tower::ServiceExt as _;

    use super::*;
    use crate::prelude::*;

    const ENCODINGS: [&str; 3] = ["gzip", "br", "zstd"];
    const GZIP_HEADER_LEN: usize = 10;
    const PAGE: &str = "<p>A page long enough to be worth compressing</p>";

    async fn respond<R>(
        accept_encoding: &str,
        response: impl Fn() -> R + Clone + Send + Sync + 'static,
    ) -> Response
    where
        R: IntoResponse + 'static,
    {
        let app = compress(Router::new().route("/", get(async move || response())));
        request(app, accept_encoding).await
    }

    async fn request(app: Router, accept_encoding: &str) -> Response {
        app.oneshot(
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

    /// Decodes as much as possible of a body that may not be complete yet.
    async fn decode(encoding: &str, received: &[u8]) -> String {
        let mut decoder: Box<dyn AsyncRead + Unpin + Send + '_> = match encoding {
            "gzip" => Box::new(GzipDecoder::new(received)),
            "br" => Box::new(BrotliDecoder::new(received)),
            "zstd" => Box::new(ZstdDecoder::new(received)),
            _ => panic!("unexpected encoding: {encoding}"),
        };
        let mut decoded = Vec::new();
        while let Ok(1..) = decoder.read_buf(&mut decoded).await {}
        String::from_utf8(decoded).expect("the body should be UTF-8")
    }

    async fn receive_until(
        want: &str,
        encoding: &str,
        chunks: &mut BodyDataStream,
        received: &mut Vec<u8>,
    ) {
        while !decode(encoding, received).await.contains(want) {
            let chunk = tokio::time::timeout(Duration::from_secs(5), chunks.next())
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "{encoding}: {want:?} should be sent while the body is pending, got {} bytes",
                        received.len()
                    )
                })
                .expect("the body should still be open")
                .expect("the body should not fail");
            received.extend_from_slice(&chunk);
        }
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
    async fn precompressed_assets_are_served_in_the_encoding_the_client_prefers() {
        let script = include_str!("assets/track-plugin.ts").to_owned();
        let headers = HeaderMap::from_iter([(
            header::CONTENT_TYPE,
            HeaderValue::from_static("text/javascript"),
        )]);
        let asset = precompressed(headers, script.clone()).expect("asset should compress");
        let app = compress(Router::new().route("/", asset));

        for (accept_encoding, want) in [
            ("gzip, deflate, br, zstd", Some("br")),
            ("gzip, br;q=0.5", Some("gzip")),
            ("gzip", Some("gzip")),
            ("zstd", Some("zstd")),
            ("identity", None),
        ] {
            let response = request(app.clone(), accept_encoding).await;

            assert_eq!(encoding(&response), want, "{accept_encoding:?}");
            assert_eq!(response.headers()[header::CONTENT_TYPE], "text/javascript");
            let vary: Vec<_> = response.headers().get_all(header::VARY).iter().collect();
            assert_eq!(vary, ["accept-encoding"], "{accept_encoding:?}");

            let length = response.headers().get(header::CONTENT_LENGTH).cloned();
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("the body should not fail");
            let Some(want) = want else {
                assert_eq!(body, script);
                continue;
            };
            assert_eq!(decode(want, &body).await, script, "{accept_encoding:?}");
            // Only a body compressed before the request has a known length.
            let want_length = (want != "zstd").then(|| HeaderValue::from(body.len()));
            assert_eq!(length, want_length, "{accept_encoding:?}");
        }
    }

    #[tokio::test]
    async fn precompressed_assets_answer_other_methods_without_their_body() {
        let asset =
            precompressed(HeaderMap::new(), PAGE.repeat(10)).expect("asset should compress");
        let app = compress(Router::new().route("/", asset));

        for (method, want_status, want_encoding) in [
            (Method::HEAD, StatusCode::OK, Some("br")),
            (Method::POST, StatusCode::METHOD_NOT_ALLOWED, None),
        ] {
            let request = Request::builder()
                .method(&method)
                .uri("/")
                .header(header::ACCEPT_ENCODING, "br")
                .body(Body::empty())
                .expect("request should build");
            let response = app
                .clone()
                .oneshot(request)
                .await
                .expect("router should respond");

            assert_eq!(response.status(), want_status, "{method}");
            assert_eq!(encoding(&response), want_encoding, "{method}");
            let body = to_bytes(response.into_body(), usize::MAX)
                .await
                .expect("the body should not fail");
            assert!(body.is_empty(), "{method}");
        }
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
        use std::io::{Read as _, Write as _};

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

        for accept_encoding in ["identity", "gzip", "br", "zstd"] {
            // Not a tokio stream: the blocked body can stop the runtime from polling I/O.
            let mut client = std::net::TcpStream::connect(addr).expect("client should connect");
            let request = format!(
                "GET / HTTP/1.1\r\nHost: localhost\r\nAccept-Encoding: {accept_encoding}\r\nConnection: close\r\n\r\n"
            );
            client
                .write_all(request.as_bytes())
                .expect("request should be sent");

            let mut response = Vec::new();
            let mut buffer = [0; 1024];
            loop {
                let read = client
                    .read(&mut buffer)
                    .expect("response should be readable");
                assert_ne!(read, 0, "{accept_encoding}: the response ended early");
                response.extend_from_slice(&buffer[..read]);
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
            for accept_encoding in ENCODINGS {
                let response = respond(accept_encoding, move || {
                    let chunk = Ok::<_, Infallible>(Bytes::from_static(PAGE.as_bytes()));
                    let body = stream::iter([chunk]).chain(stream::pending());
                    (
                        [(header::CONTENT_TYPE, content_type)],
                        Body::from_stream(body),
                    )
                })
                .await;
                assert_eq!(encoding(&response), Some(accept_encoding), "{content_type}");

                let mut chunks = response.into_body().into_data_stream();
                receive_until(PAGE, accept_encoding, &mut chunks, &mut Vec::new()).await;
            }
        }
    }

    #[tokio::test]
    async fn async_blocks_are_sent_as_they_resolve() {
        let first = Arc::new(Semaphore::new(0));
        let second = Arc::new(Semaphore::new(0));
        let page = {
            let (first, second) = (first.clone(), second.clone());
            get(async move || {
                let resolve = async |gate: Arc<Semaphore>, data: &'static str| {
                    gate.acquire()
                        .await
                        .expect("semaphore should be open")
                        .forget();
                    data
                };
                let first = resolve(first.clone(), "First data");
                let second = resolve(second.clone(), "Second data");
                html! {
                    main {
                        @async {
                            @let data = first.await;
                            p { (data) }
                        } @else {
                            p { "First fallback" }
                        }
                        @async {
                            @let data = second.await;
                            p { (data) }
                        } @else {
                            p { "Second fallback" }
                        }
                    }
                }
            })
        };
        let app = crate::router::new(
            Router::new().route("/", page),
            crate::router::Config::default(),
        )
        .expect("router should build");

        for accept_encoding in ENCODINGS {
            let response = request(app.clone(), accept_encoding).await;
            assert_eq!(encoding(&response), Some(accept_encoding));

            let mut chunks = response.into_body().into_data_stream();
            let mut received = Vec::new();
            receive_until(
                "Second fallback",
                accept_encoding,
                &mut chunks,
                &mut received,
            )
            .await;
            first.add_permits(1);
            receive_until("First data", accept_encoding, &mut chunks, &mut received).await;
            second.add_permits(1);
            receive_until("Second data", accept_encoding, &mut chunks, &mut received).await;
        }
    }
}
