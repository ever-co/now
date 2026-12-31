// SPDX-License-Identifier: Apache-2.0
//! 🛑 The D85 alert, log half: a screen that cannot answer logs under `ever_now.moderation`.
//!
//! # Why this is the only test in its binary
//!
//! **Do not add another test to this file, and do not move this one back into `src/lib.rs`.** The
//! capture below installs a subscriber for this thread only (`tracing::subscriber::set_default`).
//! With exactly one such subscriber registered, tracing-core decides a callsite's cached interest
//! from the default of **whichever thread reaches that callsite first**. The library's unit tests
//! reach the alert's callsite from other threads with no subscriber, so one of them can cache
//! `never` for the whole process, and the alert line is then dropped before any subscriber sees it.
//! The test reads `[]` and fails, and the screen is not at fault.
//!
//! As a unit test beside the others this fails often (86 times in 150 runs, measured). Cargo runs each file under `tests/` as a
//! process of its own, so a binary with one test has no other thread to race.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point; a failed expect IS the test failing"
)]

use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use ever_now_model_gateway_api::{
    ChatRequest, ChatResponse, GatewayError, MODERATION_LOG_TARGET, ModelGateway, Purpose,
};
use ever_now_moderation_api::{
    ALERT_TARGET, ModerationScreen as _, PolicySource, ScreenRequest, Surface,
};
use ever_now_plugin_moderation_ai::{AiScreen, MODEL};

/// The library crate whose events are captured. Spelled out rather than `CARGO_CRATE_NAME`,
/// which in this file names the test binary. A wrong spelling captures nothing, and the count
/// assertion below then fails, so a typo cannot pass.
const SCREEN_CRATE: &str = "ever_now_plugin_moderation_ai";

#[derive(Debug)]
struct StubPolicy;

// `unnecessary_literal_bound` wants `&'static str` here, which a trait impl cannot promise: the
// trait signature ties the return to `&self`.
#[allow(
    clippy::unnecessary_literal_bound,
    reason = "the trait ties the lifetime to &self; a stub cannot widen it"
)]
impl PolicySource for StubPolicy {
    fn prefix(&self) -> &str {
        "THE POLICY"
    }
    fn version(&self) -> &str {
        "test-policy-1"
    }
    fn embargoed_regions(&self) -> &[String] {
        &[]
    }
}

/// A gateway that answers every call the same way.
#[derive(Debug)]
struct StubGateway(Result<String, GatewayError>);

#[async_trait]
impl ModelGateway for StubGateway {
    async fn chat(&self, _: &ChatRequest) -> Result<ChatResponse, GatewayError> {
        self.0.clone().map(|content| ChatResponse {
            content,
            model: MODEL.to_owned(),
            provider: Some("stub".to_owned()),
            latency_ms: 1,
            finish_reason: None,
            usage: None,
        })
    }
}

fn screen(answer: Result<&str, GatewayError>) -> AiScreen {
    AiScreen::new(
        Arc::new(StubGateway(answer.map(str::to_owned))),
        Arc::new(StubPolicy),
    )
}

/// Records the target of every event the screen crate emits while it is the thread's subscriber.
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
        if metadata
            .module_path()
            .is_some_and(|path| path.split("::").next() == Some(SCREEN_CRATE))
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

/// 🛑 The D85 alert, log half, matches on `ever_now.moderation`. A screen that cannot answer (a gateway
/// failure, or an answer that is not a verdict) logs there. The assertion is against the literal,
/// so renaming either constant, or moving the target to a runtime value, fails here rather than
/// silently disarming the alert.
///
/// Current-thread runtime on purpose: the capturing subscriber is this thread's default, and the
/// screen's events come from the future this thread polls.
#[tokio::test]
async fn a_screen_that_cannot_answer_logs_under_ever_now_moderation() {
    assert_eq!(ALERT_TARGET, "ever_now.moderation");
    assert_eq!(
        MODERATION_LOG_TARGET, ALERT_TARGET,
        "the gateway's moderation target is the alert's"
    );
    assert_eq!(Purpose::Moderation.log_target(), ALERT_TARGET);

    let request = ScreenRequest::new(Surface::ProfileBio, "handle", "maria", "I fix bicycles.");
    for (label, failing) in [
        ("timeout", screen(Err(GatewayError::Timeout))),
        ("rate limit", screen(Err(GatewayError::RateLimited))),
        ("not a verdict", screen(Ok("Looks fine to me!"))),
    ] {
        let targets = Targets::default();
        let guard = tracing::subscriber::set_default(targets.clone());
        let verdict = failing.screen(&request).await;
        drop(guard);

        assert!(!verdict.publishes(), "{label}");
        let seen = targets.seen();
        // Not vacuous: the failure logged once, so an empty capture cannot pass for a right one.
        assert_eq!(seen.len(), 1, "{label}: one alert line, got {seen:?}");
        assert_eq!(seen[0], "ever_now.moderation", "{label}");
    }

    // An account without credit logs that it needs a top-up, then the hold, both where the alert
    // listens.
    let broke = screen(Err(GatewayError::ClientError { status: 402 }));
    let targets = Targets::default();
    let guard = tracing::subscriber::set_default(targets.clone());
    assert!(!broke.screen(&request).await.publishes());
    drop(guard);
    assert_eq!(
        targets.seen(),
        ["ever_now.moderation", "ever_now.moderation"]
    );

    // The control: a screen that answers logs nothing, so the lines above are the failures'.
    let clean = screen(Ok(r#"{"verdict":"pass","categories":[]}"#));
    let targets = Targets::default();
    let guard = tracing::subscriber::set_default(targets.clone());
    assert!(clean.screen(&request).await.publishes());
    drop(guard);
    assert_eq!(targets.seen(), Vec::<String>::new());
}
