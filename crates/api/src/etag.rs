// SPDX-License-Identifier: Apache-2.0
//! Conditional requests: `ETag` and `304 Not Modified` (spec 020 US1).
//!
//! # Who this is for
//!
//! An agent polling a seller's market. That is not a hypothetical reader — it is the reader this
//! product is explicitly built for, and the market read is the one it will make most often: before
//! every bid, on a timer, from every agent watching the same seller. Between two bids the answer is
//! byte-identical, and without a validator every one of those polls pays for the whole body again.
//!
//! # A body hash, and what that does and does not buy
//!
//! The validator is a hash of the response body, which makes it **impossible to be stale**: the tag
//! IS the bytes. The alternative — deriving it from a version column, which `p_profiles.profile`
//! actually has — is cheaper on the server and is the obvious next step per route, but it has a
//! failure mode this one cannot have: a version that does not move when something else in the
//! payload does serves a `304` for a body that changed, and nothing anywhere reports it. A wrong
//! `304` is invisible to every party at once.
//!
//! So, plainly: **this saves bytes, not work.** The handler still runs and the body is still built;
//! what is skipped is sending it. For an agent on a metered connection polling every few seconds
//! that is most of the cost, and for the server it is the network rather than the database. Turning
//! it into a saving of work means a per-route validator, and each of those is a small correctness
//! argument that has to be made on its own.
//!
//! # What is left alone, and why each one would be a bug
//!
//! * **Anything that is not a 200 `GET`.** A `304` answers a conditional GET and nothing else.
//! * **A response whose length is not known in advance** — the SSE stream above all. Buffering it
//!   to hash it would hold the connection open forever, which is not a slow page but a hung one.
//!   The size hint is checked BEFORE the body is touched, so a stream is never read at all.
//! * **A body over [`MAX_BODY`].** Hashing is cheap; holding an unbounded response in memory inside
//!   a middleware is not.
//! * **A response that already carries an `ETag`.** A handler that set one knows something this
//!   layer does not.

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::Response,
};
use http_body::Body as _;
use sha2::{Digest as _, Sha256};

/// The largest body this layer will buffer to hash.
///
/// 256 KB covers every JSON answer and the share cards, which are the two things worth revalidating
/// — a scraper re-fetches an OG card far more often than anybody changes one.
const MAX_BODY: usize = 256 * 1024;

/// The tag for a body: a strong validator, because it is derived from the bytes themselves.
///
/// Not weak (`W/`): a weak validator promises only semantic equivalence, and this promises byte
/// equality — which is a stronger claim and the true one. Truncated to 32 hex characters, because
/// a 128-bit collision space is not the weak link in anything here and a shorter header is cheaper
/// on the very requests this exists to make cheap.
fn tag_for(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(34);
    hex.push('"');
    for byte in &digest[..16] {
        use core::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex.push('"');
    hex
}

/// Whether `if_none_match` names this tag.
///
/// `*` matches anything that exists, which RFC 9110 defines and a client sending it means. A list
/// is comma-separated and may carry weak prefixes; comparing the quoted tags after stripping `W/`
/// is the weak comparison a `GET` is supposed to use.
fn matches(if_none_match: &str, tag: &str) -> bool {
    if_none_match.trim() == "*"
        || if_none_match
            .split(',')
            .map(|candidate| candidate.trim().trim_start_matches("W/"))
            .any(|candidate| candidate == tag)
}

/// Adds an `ETag` to cacheable answers, and turns a matching conditional request into `304`.
pub async fn conditional(request: Request, next: Next) -> Response {
    // Read what the caller asked with BEFORE the request is consumed.
    let is_get = request.method() == Method::GET;
    let if_none_match = request
        .headers()
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);

    let response = next.run(request).await;
    if !is_get || response.status() != StatusCode::OK {
        return response;
    }
    if response.headers().contains_key(header::ETAG) {
        return response;
    }

    // 🛑 The size hint is checked before the body is touched. `to_bytes` on the SSE stream would
    // never return, and a middleware that hangs one connection per subscriber is not a slow
    // product — it is an unavailable one. A stream has no upper hint, so it leaves here untouched.
    let hint = response.body().size_hint().upper();
    let Some(length) = hint else {
        return response;
    };
    // Compared as u64 rather than cast down. On a 32-bit target the cast could truncate a huge
    // length into a small number and wave through exactly the body this cap exists to refuse.
    if length > MAX_BODY as u64 {
        return response;
    }

    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
        // The body is gone and cannot be rebuilt, so the only honest answer left is the one that
        // says so. Reached only if the size hint lied, which is why it is an error rather than a
        // silent passthrough.
        return axum::response::IntoResponse::into_response((
            StatusCode::INTERNAL_SERVER_ERROR,
            "the response body could not be read",
        ));
    };

    let tag = tag_for(&bytes);
    if let Ok(value) = HeaderValue::from_str(&tag) {
        parts.headers.insert(header::ETAG, value);
    }

    if if_none_match.is_some_and(|header| matches(&header, &tag)) {
        // RFC 9110 §15.4.5: a 304 carries the headers a 200 would have carried that are useful for
        // caching, and NO body. `Content-Length` must go with the body it described — leaving a
        // stale one behind makes a client wait for bytes that are never coming.
        parts.status = StatusCode::NOT_MODIFIED;
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::empty());
    }

    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(bytes))
}

#[cfg(test)]
mod tests {
    use super::{matches, tag_for};

    #[test]
    fn the_tag_is_the_bytes_and_two_different_bodies_differ() {
        let one = tag_for(b"{\"floor_minor\":6000}");
        let two = tag_for(b"{\"floor_minor\":7000}");
        assert_ne!(one, two, "a price change did not change the validator");
        assert_eq!(
            one,
            tag_for(b"{\"floor_minor\":6000}"),
            "the same bytes produced two different tags"
        );
        // Quoted, as RFC 9110 requires. An unquoted tag is not an entity-tag and a correct client
        // will not match on it — which fails OPEN, so every request pays full price and nothing
        // reports a problem.
        assert!(one.starts_with('"') && one.ends_with('"'), "{one}");
    }

    #[test]
    fn a_conditional_request_matches_the_forms_a_client_actually_sends() {
        let tag = tag_for(b"body");
        assert!(matches(&tag, &tag));
        assert!(matches("*", &tag), "`*` must match anything that exists");
        assert!(
            matches(&format!("W/{tag}"), &tag),
            "a weak prefix must still match on a GET"
        );
        assert!(
            matches(&format!("\"other\", {tag}"), &tag),
            "a list of tags must match on any member"
        );
        // THE CONTROL: a tag that is NOT this one must not match, or every conditional request
        // would answer 304 and every client would be stuck on its first response for ever — the
        // worst failure this layer can have, and the quietest.
        assert!(!matches("\"nope\"", &tag));
        assert!(!matches("", &tag));
    }
}
