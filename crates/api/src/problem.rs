// SPDX-License-Identifier: Apache-2.0
//! RFC 9457 `application/problem+json` error bodies (spec 020 US1).
//!
//! # Why a layer and not a hundred and fifty return sites
//!
//! Every refusal in this API is a `(StatusCode, String)` and the String is a SENTENCE — "that is
//! longer than any name here", "sign in to manage webhook endpoints", "a webhook endpoint is an
//! absolute https URL". Those sentences are the product's voice and they are the thing an
//! integrator actually reads. Rewriting a hundred and fifty of them into a struct would put the
//! envelope where the words are and risk losing some in the process.
//!
//! So the envelope is applied once, here, to whatever the handlers produced. The sentence becomes
//! `detail` unchanged. And — the reason this is a layer rather than a helper — **the hundred and
//! fifty-first refusal cannot forget to use it**, because nothing opts in.
//!
//! # What is rewritten, and what is deliberately left alone
//!
//! Only a **4xx or 5xx** whose body is `text/plain` (or carries no content type). Anything else is
//! passed through untouched, and each exclusion is a real response:
//!
//! * **2xx of any shape** — including the SSE stream, which must never be buffered.
//! * **A response that is already JSON.** `POST /v1/webhooks/stripe` answers the rail with a body
//!   Stripe's shape, and `/mcp` answers JSON-RPC in an envelope the protocol defines. Rewriting
//!   either would break the thing that shape was chosen for.
//! * **A body over [`MAX_BODY`]** — an error body that large is not a sentence, and buffering an
//!   unbounded response inside a middleware is how a layer becomes an outage.
//!
//! # The taxonomy that already existed, as a field instead of a string prefix
//!
//! Some refusals here already begin with a stable machine token — `payment_required: …`,
//! `console_only: …`, `cap_exceeded: …` — and `checkout_required.rs` asserts one, with the reason
//! written into its own message: *"an agent needs a stable token to branch on"*. That is a problem
//! taxonomy. It was just being carried as the first word of a sentence, where the only way to read
//! it is `starts_with`, and where a future edit that improved the prose would silently break every
//! client branching on it.
//!
//! So the token is lifted into a `code` member and the sentence is left **exactly** as it was,
//! token and all. Nothing that read the prefix is worse off; anything that reads `code` can branch
//! on a field. [`TOKEN`] is the shape it must match, and a sentence that does not match simply has
//! no `code` — inventing one for every refusal would be minting the taxonomy by accident, which is
//! the thing the next section refuses to do on purpose.
//!
//! # What this still does NOT do, said plainly
//!
//! `type` is `about:blank` — RFC 9457 §4.2.1's value for "no additional semantics beyond the HTTP
//! status code". Turning each `code` into a dereferenceable type URI is a further step and a real
//! design act: every URI is a promise about a category, published, and a category invented to fill
//! a field is one that will be wrong about the next refusal that nearly fits it. Three tokens is
//! not yet a taxonomy, and pretending otherwise in a field clients are invited to branch on would
//! be worse than the string prefix this replaces.
//!
//! `x-ever-now-problem-types` says which of the two states this deployment is in, in the body, so a
//! reader learns it from the bytes rather than from this comment.

use axum::{
    body::Body,
    extract::Request,
    http::{StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

/// The largest error body this layer will buffer and rewrite.
///
/// A refusal is a sentence. Anything larger is not one, and buffering an unbounded response inside
/// a middleware — where the caller cannot see it happening and no timeout covers it — is how a
/// helpful layer becomes an outage under a payload nobody expected.
const MAX_BODY: usize = 16 * 1024;

/// Splits a leading machine token off a refusal, or `None`.
///
/// The shape is deliberately narrow: lower-case and underscores only, then a colon and a space, at
/// position 0. "Any word before a colon" would pick up ordinary prose — a refusal reading
/// "Payment Required: pay first" would acquire a `code` nobody minted and a client would branch on
/// it. An unmatched sentence carries no `code`, which is the honest answer for a refusal nobody
/// has classified.
///
/// Returns the token only — the sentence is passed through UNCHANGED, token included, so anything
/// reading the prefix keeps working. This adds a way to read it; it takes nothing away.
fn code_of(detail: &str) -> Option<&str> {
    // Two shapes, because the codebase mints two. `payment_required: this deployment takes …` is a
    // token and a sentence; `handle_gone` is a token and nothing else, and `retired-handle.spec.ts`
    // asserted that bare form for exactly the reason this function exists — something has to be
    // stable to branch on. A splitter that insisted on a following sentence would have given the
    // sentenced refusals a `code` and left the barest ones, the most machine-shaped of the lot,
    // without one.
    let candidate = detail.split_once(": ").map_or(detail, |(head, _)| head);
    let shaped = !candidate.is_empty()
        && candidate.len() <= 40
        && candidate
            .chars()
            .all(|c| c.is_ascii_lowercase() || c == '_')
        && candidate.starts_with(|c: char| c.is_ascii_lowercase());
    shaped.then_some(candidate)
}

/// The canonical reason phrase, which RFC 9457 wants in `title`.
///
/// Derived from the status rather than from the sentence: `title` is "a short, human-readable
/// summary of the problem TYPE" and must not change from occurrence to occurrence, while `detail`
/// is the one that describes *this* occurrence. Putting our sentence in both would collapse the
/// distinction the specification draws, and a client keying on `title` would key on prose.
fn title_for(status: StatusCode) -> &'static str {
    status.canonical_reason().unwrap_or("Error")
}

/// Wraps a plain-text refusal in an RFC 9457 body.
///
/// Applied as an axum middleware over the whole API. See the module header for what it leaves
/// alone and why.
pub async fn problem_json(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    let status = response.status();
    if !(status.is_client_error() || status.is_server_error()) {
        return response;
    }

    // A response that already chose a media type chose it for a reason.
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    if !(content_type.is_empty() || content_type.starts_with("text/plain")) {
        return response;
    }

    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY).await else {
        // Over the cap, or the body could not be read. Either way this layer has no business
        // rewriting it, and it must not swallow the response — so the status is preserved and the
        // body is replaced with the one thing that is certainly true about it.
        return (
            parts.status,
            [(header::CONTENT_TYPE, "application/problem+json")],
            problem(parts.status, "").to_string(),
        )
            .into_response();
    };
    let detail = String::from_utf8_lossy(&bytes).trim().to_owned();

    parts.headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/problem+json"),
    );
    // The length changed, and a stale one truncates the body at the client.
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(problem(status, &detail).to_string()))
}

/// The body itself.
#[must_use]
pub fn problem(status: StatusCode, detail: &str) -> serde_json::Value {
    let mut value = serde_json::json!({
        // RFC 9457 §4.2.1: the value for "no additional semantics beyond the status code". See the
        // module header — minting type URIs is a design act, not a field to fill.
        "type": "about:blank",
        "title": title_for(status),
        "status": status.as_u16(),
        // Which of the two states this deployment is in, said in the bytes: `code` carries the
        // tokens that already exist, and `type` is not yet a published URI per kind.
        "x-ever-now-problem-types": false,
    });
    if !detail.is_empty() {
        value["detail"] = serde_json::Value::String(detail.to_owned());
        if let Some(code) = code_of(detail) {
            value["code"] = serde_json::Value::String(code.to_owned());
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::{code_of, problem, title_for};
    use axum::http::StatusCode;

    #[test]
    fn a_machine_token_becomes_a_field_and_stays_in_the_sentence() {
        let value = problem(
            StatusCode::PAYMENT_REQUIRED,
            "payment_required: this deployment takes payment at the checkout.",
        );
        assert_eq!(value["code"], "payment_required");
        // The sentence keeps its token prefix. Anything that reads the prefix keeps working; the
        // `code` field is a second way to read it and takes nothing away from the clients the
        // token was minted for.
        assert_eq!(
            value["detail"],
            "payment_required: this deployment takes payment at the checkout."
        );
    }

    #[test]
    fn ordinary_prose_does_not_acquire_a_code_nobody_minted() {
        // The danger of "any word before a colon": a refusal that happens to contain one would
        // hand a client a code to branch on that nobody ever promised to keep.
        for sentence in [
            // Spaces disqualify: ordinary prose is not a token, whether or not it has a colon.
            "sign in to manage webhook endpoints",
            "That is longer than 64 characters: try a shorter one",
            "no such live endpoint",
            "Payment Required: pay first",
            // Capitals and punctuation disqualify too, so a sentence that happens to be short
            // cannot be mistaken for a code now that a bare string is eligible.
            "Gone",
            "not found.",
        ] {
            assert!(
                code_of(sentence).is_none(),
                "{sentence:?} acquired a code — only lower_case_underscored followed by a colon \
                 and a space, at position 0, should"
            );
        }
        // THE CONTROL: the real tokens DO match, so the refusals above are about their shape and
        // not about a matcher that never matches.
        for sentence in [
            "payment_required: x",
            "console_only: x",
            "cap_exceeded: x",
            // The bare form, which is the one a splitter requiring a sentence would have dropped.
            "handle_gone",
        ] {
            assert!(code_of(sentence).is_some(), "{sentence:?} lost its code");
        }
        assert_eq!(code_of("handle_gone"), Some("handle_gone"));
    }

    #[test]
    fn the_title_is_the_status_and_the_detail_is_the_sentence() {
        let value = problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            "a webhook endpoint is an absolute https URL",
        );
        // `title` summarises the TYPE and must not vary between occurrences; `detail` describes
        // this one. Putting the sentence in both collapses the distinction RFC 9457 draws, and a
        // client keying on `title` would then be keying on prose.
        assert_eq!(value["title"], "Unprocessable Entity");
        assert_eq!(value["status"], 422);
        assert_eq!(
            value["detail"],
            "a webhook endpoint is an absolute https URL"
        );
        assert_eq!(value["type"], "about:blank");
    }

    #[test]
    fn a_refusal_with_no_sentence_carries_no_empty_detail() {
        // An empty string is worse than an absent field: a client rendering `detail` would show a
        // blank line where it expected a reason, which reads as a bug in their code.
        let value = problem(StatusCode::NOT_FOUND, "");
        assert!(value.get("detail").is_none(), "{value}");
        assert_eq!(value["title"], "Not Found");
    }

    #[test]
    fn every_status_this_api_returns_has_a_title() {
        // `canonical_reason` is `None` for unregistered codes, and the fallback must not be the
        // empty string — a `title` of "" is a field that exists and says nothing.
        for code in [400, 401, 403, 404, 409, 410, 413, 422, 429, 500, 503] {
            let status = StatusCode::from_u16(code).expect("a real status");
            assert!(!title_for(status).is_empty(), "{code} has no title");
        }
    }
}
