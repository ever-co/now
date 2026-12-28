// SPDX-License-Identifier: Apache-2.0
//! `ever-now-admin moderation-smoke` run the way an operator runs it: the real binary, a child
//! environment, and a fake `OpenRouter` on a real socket.
//!
//! # Why a subprocess
//!
//! The smoke installs a global subscriber and reads the targets of its own log lines. Inside a test
//! binary that would share a process with every other test's dispatchers, which is exactly the
//! tracing-core interest race `crates/plugins/moderation-ai/tests/alert_log_target.rs` documents.
//! A child process has one dispatcher, so what it reports is what the deployed binary would. The
//! crate also forbids `unsafe`, so the environment cannot be set in-process anyway.
//!
//! # What these prove, and their controls
//!
//! The proven run is the positive case, and each other test is a control that the smoke can fail:
//! a screen that cannot answer, a forced failure that does not fail, and a deployment with no key.
//! Whether a MOVED log target is named is judged by the unit tests in `src/moderation_smoke.rs`,
//! because no environment variable can move a compiled callsite. The red controls recorded on the
//! PR moved the real callsites, one at a time, and watched the proven run below fail.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; a repeated attempt must say so where the operator reads"
)]

use std::process::{Command, Output};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};

/// Stands in for the deployment's real key. The smoke must use it for the verdict and never for the
/// forced failure.
const DEPLOYMENT_KEY: &str = "deployment-key-for-the-smoke-test";
/// `ever_now_admin::moderation_smoke::FORCED_FAILURE_KEY`, spelled out so a change to it is seen here.
const FORCED_FAILURE_KEY: &str = "ever-now-moderation-smoke-not-a-key";

/// How the fake answers one call, given the bearer token it carried.
#[derive(Clone, Copy)]
enum Upstream {
    /// A pass verdict for the deployment's key, and `401` for anything else: what the real upstream
    /// does for a working deployment.
    Healthy,
    /// `503` for the deployment's key, `401` for anything else.
    DownForTheDeploymentKey,
    /// A pass verdict whatever the key.
    PassesEverything,
}

impl Upstream {
    fn answer(self, token: &str) -> (u16, Value) {
        let pass = json!({
            "id": "gen-fake",
            "model": "openai/gpt-5.6-luna",
            "provider": "Azure",
            "choices": [{
                "finish_reason": "stop",
                "message": { "role": "assistant", "content": r#"{"verdict":"pass","categories":[]}"# }
            }]
        });
        let refused = json!({ "error": { "code": 401, "message": "No auth credentials found" } });
        match (self, token == DEPLOYMENT_KEY) {
            (Self::Healthy, true) | (Self::PassesEverything, _) => (200, pass),
            (Self::DownForTheDeploymentKey, true) => {
                (503, json!({ "error": { "code": 503, "message": "down" } }))
            }
            (Self::Healthy | Self::DownForTheDeploymentKey, false) => (401, refused),
        }
    }
}

/// One call the fake received.
#[derive(Debug, Clone)]
struct Received {
    token: String,
    body: Value,
}

/// A fake `OpenRouter` on its own OS thread and runtime, so it answers whenever the child calls.
struct FakeOpenRouter {
    base_url: String,
    received: Arc<Mutex<Vec<Received>>>,
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl FakeOpenRouter {
    fn start(upstream: Upstream) -> Self {
        let received = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&received);
        let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                    .await
                    .expect("a loopback port");
                ready_tx
                    .send(listener.local_addr().expect("an address"))
                    .expect("the test is waiting for the address");
                loop {
                    tokio::select! {
                        _ = &mut stopped => break,
                        accepted = listener.accept() => {
                            if let Ok((socket, _)) = accepted {
                                tokio::spawn(answer_one(socket, upstream, Arc::clone(&recorded)));
                            }
                        }
                    }
                }
            });
        });
        let addr = ready_rx.recv().expect("the fake binds");
        Self {
            base_url: format!("http://{addr}"),
            received,
            _stop: stop,
        }
    }

    fn received(&self) -> Vec<Received> {
        self.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// Reads one HTTP/1.1 request, records its bearer token and JSON body, and answers.
async fn answer_one(
    mut socket: tokio::net::TcpStream,
    upstream: Upstream,
    recorded: Arc<Mutex<Vec<Received>>>,
) {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let mut bytes = Vec::new();
    let mut chunk = [0_u8; 4096];
    let body_start = loop {
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(read) => bytes.extend_from_slice(&chunk[..read]),
        }
        if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let head = String::from_utf8_lossy(&bytes[..body_start]).into_owned();
    let header = |name: &str| {
        head.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let length = header("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);
    let token = header("authorization")
        .and_then(|value| value.strip_prefix("Bearer ").map(str::to_owned))
        .unwrap_or_default();
    while bytes.len() < body_start + length {
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(read) => bytes.extend_from_slice(&chunk[..read]),
        }
    }
    let body = serde_json::from_slice(&bytes[body_start..body_start + length]).unwrap_or_default();
    let (status, answer) = upstream.answer(&token);
    recorded
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(Received { token, body });
    let answer = answer.to_string();
    let response = format!(
        "HTTP/1.1 {status} FAKE\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\
         connection: close\r\n\r\n{answer}",
        answer.len()
    );
    let _ = socket.write_all(response.as_bytes()).await;
    let _ = socket.shutdown().await;
}

const ATTEMPTS: u32 = 3;

/// Runs the smoke against a fresh fake and returns its output with every call the fake received.
///
/// A run that reports `class=timeout` is run again, against a **fresh** fake, at most twice more,
/// with a notice. The fake answers at once, so a timeout here is the stalled Windows loopback
/// connection `crates/plugins/model-openrouter/tests/log_targets.rs` measured, not the smoke. This
/// cannot hide a fault: no case below expects a timeout, a smoke that timed out for a real reason
/// would do it on every attempt and fail, and every other output is asserted as it came.
fn smoke(upstream: Upstream, with_key: bool) -> (Output, Vec<Received>) {
    let mut attempt = 1;
    loop {
        let fake = FakeOpenRouter::start(upstream);
        let mut command = Command::new(env!("CARGO_BIN_EXE_ever-now-admin"));
        command
            .arg("moderation-smoke")
            // The smoke must not need a database; a deployment's pod has one, this child does not.
            .env_remove("DATABASE_URL")
            .env_remove("EVER_NOW_EMBARGOED_REGIONS")
            .env_remove("OPENROUTER_API_KEY")
            .env_remove("OPENROUTER_HTTP_REFERER")
            .env_remove("OPENROUTER_X_TITLE")
            .env("OPENROUTER_BASE_URL", &fake.base_url);
        if with_key {
            command.env("OPENROUTER_API_KEY", DEPLOYMENT_KEY);
        }
        let output = command.output().expect("the ever-now-admin binary runs");
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if !stdout.contains("class=timeout") || attempt == ATTEMPTS {
            return (output, fake.received());
        }
        eprintln!(
            "attempt {attempt} of {ATTEMPTS}: the smoke timed out against a fake that answers at \
             once; running it again against a fresh fake\n{stdout}"
        );
        attempt += 1;
    }
}

fn text(output: &Output) -> String {
    format!(
        "exit {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The positive case: a screen that answers, and a forced failure refused by the upstream, logged
/// by the gateway and by the screen under `ever_now.moderation`.
#[test]
fn the_smoke_proves_a_verdict_and_an_alert_under_ever_now_moderation() {
    let (output, received) = smoke(Upstream::Healthy, true);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{}", text(&output));
    assert!(
        stdout.contains("1. a verdict: ok — verdict pass"),
        "{}",
        text(&output)
    );
    assert!(
        stdout.contains("2. a forced failure: ok — verdict unavailable class=http_4xx"),
        "{}",
        text(&output)
    );
    // Both lines the alert depends on, printed with the target they were really logged under.
    assert!(
        stdout.contains("logged: WARN ever_now.moderation (ever_now_plugin_model_openrouter)"),
        "{}",
        text(&output)
    );
    assert!(
        stdout.contains("logged: WARN ever_now.moderation (ever_now_plugin_moderation_ai)"),
        "{}",
        text(&output)
    );
    assert!(
        stdout.contains("ok: the screen answers"),
        "{}",
        text(&output)
    );

    // Two calls: the deployment's key screened, and the forced failure never carried it.
    let tokens: Vec<&str> = received.iter().map(|call| call.token.as_str()).collect();
    assert_eq!(
        tokens,
        [DEPLOYMENT_KEY, FORCED_FAILURE_KEY],
        "{}",
        text(&output)
    );
    for call in &received {
        assert_eq!(call.body["model"], "openai/gpt-5.6-luna");
        assert_eq!(call.body["provider"]["data_collection"], "deny");
        assert_eq!(call.body["provider"]["zdr"], true);
    }
    // No line the smoke printed carries the key.
    assert!(
        !stdout.contains(DEPLOYMENT_KEY)
            && !String::from_utf8_lossy(&output.stderr).contains(DEPLOYMENT_KEY),
        "{}",
        text(&output)
    );
}

/// Control: a deployment whose screen cannot answer fails the smoke, and the forced half is still
/// reported on its own.
#[test]
fn a_screen_that_cannot_answer_fails_the_smoke() {
    let (output, received) = smoke(Upstream::DownForTheDeploymentKey, true);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(
        stdout.contains("1. a verdict: NOT PROVEN — verdict unavailable class=http_5xx"),
        "{}",
        text(&output)
    );
    assert!(
        stdout.contains("HOLDING every submission"),
        "{}",
        text(&output)
    );
    assert!(
        stdout.contains("2. a forced failure: ok"),
        "{}",
        text(&output)
    );
    assert!(
        stdout.contains("MODERATION SMOKE FAILED"),
        "{}",
        text(&output)
    );
    assert_eq!(received.len(), 2, "{}", text(&output));
}

/// Control: a forced failure that gets a verdict proves nothing, so the smoke fails.
#[test]
fn a_forced_failure_that_does_not_fail_fails_the_smoke() {
    let (output, _) = smoke(Upstream::PassesEverything, true);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(stdout.contains("1. a verdict: ok"), "{}", text(&output));
    assert!(
        stdout.contains("2. a forced failure: NOT PROVEN — verdict pass"),
        "{}",
        text(&output)
    );
    assert!(stdout.contains("did not fail"), "{}", text(&output));
}

/// Control: a process with no key has no screen, which holds everything; the smoke says so and
/// calls nothing.
#[test]
fn a_deployment_without_a_key_fails_the_smoke_and_calls_nothing() {
    let (output, received) = smoke(Upstream::Healthy, false);
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(1), "{}", text(&output));
    assert!(stdout.contains("no moderation screen"), "{}", text(&output));
    assert!(received.is_empty(), "{}", text(&output));
}
