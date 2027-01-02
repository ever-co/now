// SPDX-License-Identifier: Apache-2.0
//! The request's own deadline is the one that applies, over a real socket.
//!
//! An integration test rather than a unit test only so that it can share the fake in `support`
//! with `log_targets.rs`, which has to run in a binary of its own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; a discarded attempt must say so where the operator reads"
)]

mod support;

use core::time::Duration;

use ever_now_model_gateway_api::{
    ChatMessage, ChatRequest, FinishReason, GatewayError, ModelGateway as _, Purpose, Usage,
};
use serde_json::{Value, json};
use support::FakeOpenRouter;

/// A multi-turn assistant request: an instruction, a question, the model's earlier reply, and a
/// follow-up.
fn assistant_request() -> ChatRequest {
    ChatRequest {
        purpose: Purpose::Assistant,
        model: "deepseek/deepseek-v4.1-flash".to_owned(),
        messages: vec![
            ChatMessage::system("be brief"),
            ChatMessage::user("first question"),
            ChatMessage::assistant("an earlier reply"),
            ChatMessage::user("a follow-up"),
        ],
        max_output_tokens: 2048,
        temperature: 0.0,
        json_schema: None,
        timeout: Duration::from_secs(20),
    }
}

/// A body `deepseek/deepseek-v4.1-flash` answers with, in the fields the
/// measurement kept (the first
/// V4.1 Flash turn: Together, `stop`, 597 prompt tokens, 261 output of which 138 reasoning,
/// USD 0.00033835428).
fn flash_answer() -> Value {
    json!({
        "id": "gen-fake",
        "model": "deepseek/deepseek-v4.1-flash",
        "provider": "Together",
        "choices": [{
            "finish_reason": "stop",
            "message": { "role": "assistant", "content": "Here is what I found." }
        }],
        "usage": {
            "prompt_tokens": 597,
            "completion_tokens": 261,
            "total_tokens": 858,
            "cost": 0.000_338_354_28,
            "completion_tokens_details": { "reasoning_tokens": 138 }
        }
    })
}

/// How many times the pair may be sent when one of its requests never reaches the fake.
const ATTEMPTS: u32 = 3;

/// 🔑 The request's own deadline is the one that applies. The same fake takes eight seconds to
/// answer: a six-second request times out, and a twenty-second request, sent at the same moment,
/// gets the answer. A crate that ignored `ChatRequest::timeout` would give every call the
/// client's fixed six seconds, and the second one would time out too.
///
/// An attempt counts only when **both** requests reached the fake. On a loaded Windows workstation
/// a loopback connection is occasionally still not accepted when the six-second connect deadline
/// expires (measured: about 1 connection in 4,000 with four copies of a suite running;
/// see `log_targets.rs`). A request that never arrived proves nothing: a six-second `Timeout` for
/// it would pass the first assertion without testing the deadline at all. So that attempt is
/// discarded, with a notice, and the pair is sent again to a fresh fake. Every attempt that
/// reached the fake is asserted in full.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_request_deadline_applies_a_slow_answer_times_out_at_six_seconds_and_arrives_at_twenty()
{
    for attempt in 1..=ATTEMPTS {
        let fake = FakeOpenRouter::start(200, &flash_answer(), Duration::from_secs(8));
        let gateway = fake.gateway();

        let mut short = assistant_request();
        short.timeout = Duration::from_secs(6);
        let mut long = assistant_request();
        long.timeout = Duration::from_secs(20);

        let timed = |request: ChatRequest| {
            let gateway = &gateway;
            async move {
                let started = std::time::Instant::now();
                let result = gateway.chat(&request).await;
                (result, started.elapsed())
            }
        };
        let ((short_result, short_elapsed), (long_result, long_elapsed)) =
            tokio::join!(timed(short), timed(long));

        let arrived = fake.bodies().len();
        if arrived < 2 && attempt < ATTEMPTS {
            eprintln!(
                "attempt {attempt} of {ATTEMPTS}: only {arrived} of 2 requests reached the fake \
                 (a loopback connect outlasted its deadline), so the pair is sent again"
            );
            continue;
        }
        assert_eq!(arrived, 2, "both calls reached the fake");

        assert_eq!(
            short_result.expect_err("an 8 s answer against a 6 s deadline"),
            GatewayError::Timeout
        );
        // Not an instant failure dressed as a timeout: the six seconds were actually waited.
        assert!(
            short_elapsed >= Duration::from_millis(5_500),
            "the six-second deadline fired after {short_elapsed:?}"
        );

        // The control: the same slow fake, with room to answer, answers. Without it the timeout
        // above could be a fake that never answers anyone.
        let answer = long_result.expect("a 20 s deadline outlives an 8 s answer");
        assert!(long_elapsed >= Duration::from_secs(8), "{long_elapsed:?}");
        assert_eq!(answer.content, "Here is what I found.");
        // And what the assistant needs from the answer crossed the HTTP path intact.
        assert_eq!(answer.provider.as_deref(), Some("Together"));
        assert_eq!(answer.finish_reason, Some(FinishReason::Stop));
        assert_eq!(
            answer.usage,
            Some(Usage {
                prompt_tokens: Some(597),
                completion_tokens: Some(261),
                reasoning_tokens: Some(138),
                cost_usd_micros: Some(339),
            })
        );
        return;
    }
}

/// An answer the deadline cuts off half way is a timeout. Read as a parse failure it would send an
/// operator looking for a model that answers badly, when it is one that answers slowly.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_still_arriving_at_the_deadline_is_a_timeout() {
    let fake = FakeOpenRouter::start_halfway(&flash_answer(), Some(Duration::from_secs(30)));
    let mut request = assistant_request();
    request.timeout = Duration::from_secs(3);

    let error = fake
        .gateway()
        .chat(&request)
        .await
        .expect_err("half an answer");

    assert_eq!(error, GatewayError::Timeout);
}

/// An answer whose connection closes half way is a lost connection, for the same reason.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_cut_off_by_its_connection_is_a_transport_failure() {
    let fake = FakeOpenRouter::start_halfway(&flash_answer(), None);

    let error = fake
        .gateway()
        .chat(&assistant_request())
        .await
        .expect_err("half an answer");

    assert!(matches!(error, GatewayError::Transport(_)), "{error:?}");
}
