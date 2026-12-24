//! Encoding of action arguments as URL path segments.
//!
//! Bytes other than unreserved URL characters are written as `~XX` instead of `%XX`. Browsers and
//! reverse proxies decode percent-encoding and then resolve `.` and `..` segments, so an argument
//! could otherwise change which action a request reaches.

use std::{borrow::Cow, fmt::Write, mem};

use axum::{
    Router,
    body::Body,
    extract::{FromRequestParts, MatchedPath, OriginalUri, RawPathParams, Request},
    http::{Extensions, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
    routing::any,
};
use tower::ServiceExt;

const ESCAPE: u8 = b'~';

pub fn __push_url_path_segment<T: ToString + ?Sized>(dst: &mut String, segment: &T) {
    let segment = segment.to_string();
    if segment.is_empty() {
        // Routes don't match an empty segment.
        dst.push(ESCAPE.into());
        return;
    }

    let dots = segment == "." || segment == "..";
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_') || (byte == b'.' && !dots) {
            dst.push(byte.into());
        } else {
            write!(dst, "~{byte:02X}").expect("writing to a String is infallible");
        }
    }
}

/// Reverses [`__push_url_path_segment`], or returns `None` when `segment` isn't its output.
fn unescape(segment: &str) -> Option<String> {
    if segment.as_bytes() == [ESCAPE] {
        return Some(String::new());
    }

    let mut parts = segment.split(char::from(ESCAPE));
    let mut bytes = parts.next()?.as_bytes().to_vec();
    for part in parts {
        let (digits, rest) = part.split_at_checked(2)?;
        if !digits.bytes().all(|digit| digit.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
        bytes.extend_from_slice(rest.as_bytes());
    }
    String::from_utf8(bytes).ok()
}

/// Unescapes the last `ARGS` path parameters, which are the action's own, for every extractor that
/// runs after this middleware. Earlier ones belong to a router that the action is nested in.
pub async fn __unescape_action_path<const ARGS: usize>(req: Request, next: Next) -> Response {
    let (mut parts, body) = req.into_parts();
    let Ok(params) = RawPathParams::from_request_parts(&mut parts, &()).await else {
        // The handler's extractor rejects the request with the same error.
        return next.run(Request::from_parts(parts, body)).await;
    };

    let outer = params.iter().count().saturating_sub(ARGS);
    if params
        .iter()
        .skip(outer)
        .any(|(_, value)| value.as_bytes().contains(&ESCAPE))
    {
        let mut unescaped = Vec::new();
        for (idx, (name, value)) in params.iter().enumerate() {
            let value = if idx < outer {
                Cow::Borrowed(value)
            } else if let Some(value) = unescape(value) {
                Cow::Owned(value)
            } else {
                return (StatusCode::BAD_REQUEST, "Invalid `~` escape in the URL").into_response();
            };
            unescaped.push((name, value));
        }
        match path_params(&unescaped).await {
            Ok(params) => parts.extensions.extend(params),
            Err(status) => return status.into_response(),
        }
    }

    next.run(Request::from_parts(parts, body)).await
}

/// Builds the request extension that axum's path extractors read. Its type is private to axum, so
/// it has to come from routing a request whose path holds `params`.
async fn path_params(params: &[(&str, Cow<'_, str>)]) -> Result<Extensions, StatusCode> {
    let mut route = String::new();
    let mut uri = String::new();
    for (name, value) in params {
        write!(route, "/{{{name}}}").expect("writing to a String is infallible");
        uri.push('/');
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() {
                uri.push(byte.into());
            } else {
                write!(uri, "%{byte:02X}").expect("writing to a String is infallible");
            }
        }
    }

    // An empty parameter only matches when another segment follows it.
    let request = Request::builder()
        .uri(format!("/params{uri}/end"))
        .body(Body::empty())
        .map_err(|_| StatusCode::URI_TOO_LONG)?;
    let mut response = Router::new()
        .route(
            &format!("/params{route}/end"),
            any(|req: Request| async move {
                let mut response = Response::new(Body::empty());
                *response.extensions_mut() = req.into_parts().0.extensions;
                response
            }),
        )
        .oneshot(request)
        .await
        .unwrap_or_else(|never| match never {});
    if response.status() != StatusCode::OK {
        return Err(StatusCode::INTERNAL_SERVER_ERROR);
    }

    let mut extensions = mem::take(response.extensions_mut());
    extensions.remove::<MatchedPath>();
    extensions.remove::<OriginalUri>();
    Ok(extensions)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{__push_url_path_segment, unescape};

    fn escape(segment: &str) -> String {
        let mut escaped = String::new();
        __push_url_path_segment(&mut escaped, segment);
        escaped
    }

    #[test]
    fn escapes_only_what_a_url_could_change() {
        for (segment, escaped) in [
            ("7", "7"),
            ("-1.5", "-1.5"),
            ("a_b.txt", "a_b.txt"),
            ("", "~"),
            (".", "~2E"),
            ("..", "~2E~2E"),
            ("...", "..."),
            ("~", "~7E"),
            ("a/../b", "a~2F..~2Fb"),
            ("%2e", "~252e"),
            ("é", "~C3~A9"),
        ] {
            assert_eq!(escape(segment), escaped);
        }
    }

    #[test]
    fn rejects_malformed_escapes() {
        for segment in ["~2", "a~", "~~", "~zz", "~+1", "~é", "~FF"] {
            assert_eq!(unescape(segment), None, "{segment}");
        }
    }

    proptest! {
        #[test]
        fn escaped_segments_round_trip(segment in any::<String>()) {
            let escaped = escape(&segment);
            prop_assert!(!matches!(escaped.as_str(), "" | "." | ".."));
            let unreserved = escaped.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')
            });
            prop_assert!(unreserved, "{}", escaped);
            prop_assert_eq!(unescape(&escaped), Some(segment));
        }
    }
}
