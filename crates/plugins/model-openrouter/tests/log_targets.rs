// SPDX-License-Identifier: Apache-2.0
//! 🛑 The gateway logs a moderation call's failures under `ever_now.moderation`, the target the D85 alert
//! matches on, and an assistant call's under `ever_now.assistant`.
//!
//! # Why this is the only test in its binary
//!
//! **Do not add another test to this file.** The capture below installs a subscriber for this
//! thread only (`tracing::subscriber::set_default`). With exactly one such subscriber registered,
//! tracing-core decides a callsite's cached interest from the default of **whichever thread reaches
//! that callsite first**. A test on another thread with no subscriber caches `never` for the whole
//! process, and the event this test is waiting for is then dropped before any subscriber sees it.
//! The test reads `[]` and fails, and the gateway is not at fault.
//!
//! That is not hypothetical. The same capture, sharing a binary with tests that reach the same
//! callsite, failed 86 times in 150 runs (`ever-now-plugin-moderation-ai`). Cargo runs
//! each file under `tests/` as a process of its own, so a binary with one test has no other thread
//! to race.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; a repeated attempt must say so where the operator reads"
)]

mod support;

use core::time::Duration;
use std::sync::{Arc, Mutex, PoisonError};

use ever_now_model_gateway_api::{
    ChatMessage, ChatRequest, ChatResponse, GatewayError, ModelGateway as _, Purpose,
};
use serde_json::{Value, json};
use support::FakeOpenRouter;

/// The library crate whose events are captured. Spelled out rather than `CARGO_CRATE_NAME`,
/// which in this file names the test binary. A wrong spelling captures nothing, and the count
/// assertion below then fails, so a typo cannot pass.
const GATEWAY_CRATE: &str = "ever_now_plugin_model_openrouter";

fn moderation_request() -> ChatRequest {
    ChatRequest {
        purpose: Purpose::Moderation,
        model: "openai/gpt-5.6-luna".to_owned(),
        messages: vec![ChatMessage::system("policy"), ChatMessage::user("content")],
        max_output_tokens: 64,
        temperature: 0.0,
        json_schema: Some(json!({ "type": "object" })),
        timeout: Duration::from_secs(6),
    }
}

/// How many fakes one call may be sent to when it times out. See [`classify_on_a_fresh_fake`].
const ATTEMPTS: u32 = 3;

/// Sends one call to a fake that answers at once, and returns what the gateway made of it with
/// every body the fakes received.
///
/// A `Timeout` from a fake that answers at once is sent again, to a **fresh** fake, at most twice
/// more. On a loaded Windows workstation a loopback connection sometimes gets a bad start. Measured
/// with the fake instrumented, running four copies of the suite at once, about 1
/// connection in 4,000 needed its SYN retransmitted (1 s, then 3 s later) and then either was
/// never accepted before the six-second deadline, or was accepted and received the body while the
/// fake's immediate answer did not reach the client in the five seconds left. A second call to the
/// same listener hit the same stall, and a fresh fake on a fresh port did not. Neither says anything
/// about how the gateway classifies or logs an answer.
///
/// Why this cannot hide a fault: only `Timeout` is sent again, and every other result is returned
/// and asserted as it came. A gateway that turned a prompt 503 or 429 into `Timeout` would do it
/// on every attempt and fail. A timed-out call logs nothing, so a repeat cannot add a captured
/// event; if that ever changed, the exact count assertion in the test would fail. Each repeat
/// prints a notice, so it cannot happen silently.
async fn classify_on_a_fresh_fake(
    status: u16,
    answer: &Value,
    chat: &ChatRequest,
) -> (Result<ChatResponse, GatewayError>, Vec<Value>) {
    let mut bodies = Vec::new();
    let mut attempt = 1;
    loop {
        let fake = FakeOpenRouter::start(status, answer, Duration::ZERO);
        let result = fake.gateway().chat(chat).await;
        bodies.extend(fake.bodies());
        if !matches!(result, Err(GatewayError::Timeout)) || attempt == ATTEMPTS {
            return (result, bodies);
        }
        eprintln!(
            "attempt {attempt} of {ATTEMPTS} to a fake answering {status} at once timed out; \
             sending it to a fresh fake (a stalled loopback connection answers there, a gateway \
             fault times out again)"
        );
        attempt += 1;
    }
}

/// Whether a body asks `OpenRouter` for a plugin, anywhere it could.
fn names_plugins(body: &Value) -> bool {
    body.get("plugins").is_some() || body["provider"].get("plugins").is_some()
}

/// Records the target of every event the gateway crate emits while it is the thread's subscriber.
#[derive(Clone, Default)]
struct Targets(Arc<Mutex<Vec<String>>>);

impl Targets {
    fn seen(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl tracing::Subscriber for Targets {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let metadata = event.metadata();
        // Only the gateway's own events: the HTTP stack underneath logs under names of its own.
        if metadata
            .module_path()
            .is_some_and(|path| path.split("::").next() == Some(GATEWAY_CRATE))
        {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(metadata.target().to_owned());
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// 🛑 The D85 alert matches on `ever_now.moderation`. A refused call and a failure tunnelled in a 200
/// body, both on a moderation request, log there. The assertion is against the literal, so a
/// renamed constant or a target moved to a runtime value fails here. The same two failures on an
/// assistant request log under `ever_now.assistant` and never reach the alert.
///
/// Current-thread runtime on purpose: the capturing subscriber is the default for this thread,
/// and the gateway's events are emitted by the future this thread polls.
#[tokio::test]
async fn moderation_failures_log_under_ever_now_moderation_and_assistant_failures_never_do() {
    let refused = json!({ "error": { "message": "no" } });
    let tunnelled =
        json!({ "id": "gen-fake", "error": { "code": 429, "message": "rate-limited upstream" } });
    let mut sent: Vec<Value> = Vec::new();

    for (purpose, target) in [
        (Purpose::Moderation, "ever_now.moderation"),
        (Purpose::Assistant, "ever_now.assistant"),
    ] {
        let targets = Targets::default();
        let guard = tracing::subscriber::set_default(targets.clone());
        let mut chat = moderation_request();
        chat.purpose = purpose;

        let (result, bodies) = classify_on_a_fresh_fake(503, &refused, &chat).await;
        assert_eq!(
            result.expect_err("a 503"),
            GatewayError::ServerError { status: 503 }
        );
        sent.extend(bodies);
        let (result, bodies) = classify_on_a_fresh_fake(200, &tunnelled, &chat).await;
        assert_eq!(
            result.expect_err("a 429 in a 200"),
            GatewayError::RateLimited
        );
        sent.extend(bodies);
        drop(guard);

        let seen = targets.seen();
        // Not vacuous: both failures logged, so an empty capture cannot pass for a right one.
        assert_eq!(
            seen.len(),
            2,
            "{purpose:?}: one event per failure, got {seen:?}"
        );
        assert!(
            seen.iter().all(|seen| seen == target),
            "{purpose:?} must log under {target}, got {seen:?}"
        );
    }

    // Nothing either purpose sent named a plugin, on the wire. Four calls were answered, so at
    // least four bodies arrived (a repeat after a stalled answer can add one).
    assert!(
        sent.len() >= 4,
        "every answered call reached a fake: {}",
        sent.len()
    );
    for body in &sent {
        assert!(!names_plugins(body), "{body}");
    }
    // The control: the check sees a planted plugins key, so its silence above is a finding.
    let mut planted = sent[0].clone();
    planted["plugins"] = json!([{ "id": "web" }]);
    assert!(names_plugins(&planted));
}
