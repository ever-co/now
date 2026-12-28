// SPDX-License-Identifier: Apache-2.0
//! `ever-now-model-gateway-api` — the seam between "ask a model something" and *which* model.
//!
//! The shape is fixed (D85 §b): no model picker, fixed selected models, always reached through
//! `OpenRouter`, and the model dependency sits behind a plugin boundary.
//! This crate is that boundary. It knows nothing about `OpenRouter`, HTTP or retention headers —
//! that is the provider plugin's problem — and nothing above it knows there is an HTTP call at all.
//!
//! # The one design decision worth stating
//!
//! [`GatewayError`] is **classified, not stringly-typed**. A caller that had to parse an error
//! message to tell a timeout from a 400 would get it wrong, and the moderation gate's whole
//! behaviour turns on that distinction: every class here maps onto a hold, but the class is what
//! the alert and the operator see, so a provider outage and a malformed request must not arrive
//! looking the same.
//!
//! # Two callers, one contract
//!
//! The D85 moderation screen and the assistant (D104) both call through here. They share the
//! provider and nothing else they can see: each request names its [`Purpose`], and a provider logs
//! each purpose under its own compile-time target, so an assistant outage never fires the
//! moderation alert and moderation's events never leave `ever_now.moderation`.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

use core::time::Duration;

use async_trait::async_trait;

/// The service name a provider of this contract registers under. Consumers require the service,
/// never a provider — the same rule the payments contract holds.
pub const SERVICE_NAME: &str = "model-gateway";

/// Who is speaking in a chat turn.
///
/// Three roles, and the third has a narrow job. The moderation gate depends on the **separation**
/// between the instruction (`System`) and the material being judged (`User`), and it never sends
/// `Assistant`: a screen that let anything write the model's own turn would invite prefilling its
/// answer, which is the other half of a prompt-injection surface. `ever-now-plugin-moderation-ai`
/// tests that no screening request carries this role.
///
/// `Assistant` exists for multi-turn chat (D104), where a conversation replays the model's earlier
/// replies so the next turn can read them. It must carry only text a model produced in an earlier
/// turn of the same conversation — never text a person typed, because a person who can write the
/// assistant's turn can put words in its mouth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The instruction. Byte-identical across calls, which is what makes it a cacheable prefix.
    System,
    /// The material. Untrusted by construction.
    User,
    /// An earlier reply from the model, replayed as conversation history. Never sent by moderation.
    Assistant,
}

impl Role {
    /// The wire name, as every OpenAI-compatible gateway spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// One turn.
#[derive(Debug, Clone)]
pub struct ChatMessage {
    /// Who is speaking.
    pub role: Role,
    /// What they said.
    pub content: String,
}

impl ChatMessage {
    /// An instruction turn.
    #[must_use]
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: Role::System,
            content: content.into(),
        }
    }

    /// A material turn — untrusted content.
    #[must_use]
    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
        }
    }

    /// An earlier model reply, replayed as history. See [`Role::Assistant`] for what it may carry.
    #[must_use]
    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
        }
    }
}

/// The tracing target every provider event about a moderation call is logged under.
///
/// 🛑 It is the same string as `ever_now_moderation_api::ALERT_TARGET`, which the D85 alert rule
/// matches on. It cannot be imported from there (that contract depends on this one), so
/// `ever-now-plugin-moderation-ai` asserts the two are equal and asserts both against the literal.
/// Renaming it would disarm the alert without failing anything else.
pub const MODERATION_LOG_TARGET: &str = "ever_now.moderation";

/// The tracing target every provider event about an assistant call is logged under.
///
/// Distinct from [`MODERATION_LOG_TARGET`] on purpose: an assistant outage logged under the
/// moderation target would fire the D85 alert for something that holds no publication, and teach
/// whoever reads that alert to ignore it.
pub const ASSISTANT_LOG_TARGET: &str = "ever_now.assistant";

/// Which caller a request serves, and so which log target a provider logs it under.
///
/// A closed enum rather than a caller-supplied target string, and that is load-bearing: a `tracing`
/// callsite's target is **static** metadata, fixed at compile time. A target read from a request
/// at run time cannot be passed to `tracing::warn!(target: …)` at all, and a provider that worked
/// around that (by putting it in a field, say) would log under its own module path instead —
/// silently moving moderation's events off `ever_now.moderation` and disarming the D85 alert. So a
/// provider matches on this and writes one `tracing` call per arm, each with a constant target. The
/// match is exhaustive: a new purpose does not compile until someone decides where its events go.
///
/// There is deliberately no `Default`. A new caller that forgot to choose would otherwise log under
/// whichever purpose happened to be the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// The D85 pre-publication screen.
    Moderation,
    /// The assistant's chat turns (D104).
    Assistant,
}

impl Purpose {
    /// The target this purpose's events are logged under.
    ///
    /// For reading and asserting. It cannot be handed to `tracing::warn!(target: …)` — see the
    /// type's docs — so a provider matches on the purpose instead.
    #[must_use]
    pub const fn log_target(self) -> &'static str {
        match self {
            Self::Moderation => MODERATION_LOG_TARGET,
            Self::Assistant => ASSISTANT_LOG_TARGET,
        }
    }
}

/// One completion request.
///
/// `model` is a field rather than a gateway-level constant because the contract carries two fixed
/// models, moderation's and the assistant's (D104). It is never chosen by a request from outside
/// the process.
///
/// Nothing here is an assistant default. `max_output_tokens` and `timeout` are whatever the caller
/// passes: moderation passes its own constants, and the assistant's figures are proposals awaiting
/// a decision (from measurements), so they
/// belong in the assistant's configuration, not in this contract.
#[derive(Debug, Clone)]
pub struct ChatRequest {
    /// Which caller this serves. It selects the log target, and nothing else.
    pub purpose: Purpose,
    /// The pinned model slug, e.g. `openai/gpt-5.6-luna`.
    pub model: String,
    /// The turns, instruction first.
    pub messages: Vec<ChatMessage>,
    /// A ceiling on the generation, **reasoning included**.
    ///
    /// A reasoning model spends this on thinking before it writes a byte of the answer, so a
    /// ceiling sized for the answer returns an empty completion (D104 binding constraint 2): 256
    /// held clean bios on moderation, and 8 got nothing at all from `deepseek/deepseek-v4.1-flash`.
    pub max_output_tokens: u32,
    /// Sampling temperature. `0.0` for anything whose answer is supposed to be reproducible.
    pub temperature: f32,
    /// A JSON schema the provider must make the answer conform to, where it supports it.
    ///
    /// A defence, not an ergonomic: an answer that must validate against a schema cannot be the
    /// paragraph of prose an injected instruction talked the model into, and an answer that fails
    /// to validate is a [`GatewayError::Parse`] — which holds.
    pub json_schema: Option<serde_json::Value>,
    /// The whole-request deadline, from connecting until the last byte of the answer. Exceeding it
    /// is [`GatewayError::Timeout`].
    ///
    /// A provider honours it. It may cap it at a ceiling of its own, which it names and documents,
    /// so that a misconfigured caller cannot turn a stalled upstream into an unbounded wait.
    pub timeout: Duration,
}

/// Why the model stopped generating, as the provider reported it.
///
/// Carried, not interpreted. Whether a reply cut off at the ceiling or stopped by a content filter
/// counts as an answer is the caller's decision: moderation reads neither (an unreadable verdict
/// already holds), and the assistant's reading belongs to spec 021 (FR101).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinishReason {
    /// The model finished its reply.
    Stop,
    /// The output ceiling was reached. For a reasoning model this can mean it never started the
    /// answer: V4.1 Flash returns `length` and empty content at an 8-token ceiling,
    /// all eight tokens reasoning.
    Length,
    /// A content filter stopped the reply, possibly part-way through.
    ContentFilter,
    /// The model asked for a tool call.
    ToolCalls,
    /// The provider reports that generation failed.
    Error,
    /// A reason this contract does not know, spelled as the provider spelled it.
    Other(String),
}

impl FinishReason {
    /// Reads the wire spelling. Never fails: an unknown reason is kept as [`FinishReason::Other`]
    /// rather than dropped, so a new provider value is visible instead of looking like "none".
    #[must_use]
    pub fn from_wire(reason: &str) -> Self {
        match reason {
            "stop" => Self::Stop,
            "length" => Self::Length,
            "content_filter" => Self::ContentFilter,
            "tool_calls" => Self::ToolCalls,
            "error" => Self::Error,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The wire spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Stop => "stop",
            Self::Length => "length",
            Self::ContentFilter => "content_filter",
            Self::ToolCalls => "tool_calls",
            Self::Error => "error",
            Self::Other(other) => other,
        }
    }
}

/// What one call consumed, as the provider reported it (D104 binding constraints 2–3, D106 binding
/// constraint 2).
///
/// Every field is an `Option`, and `None` means **not reported**, never zero. A reconciliation that
/// read a missing cost as free would let calls that report nothing spend past a cap, so a caller
/// that gets `None` keeps whatever it reserved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    /// Input tokens, in the served model's own tokeniser.
    pub prompt_tokens: Option<u64>,
    /// Output tokens, **reasoning included**. Reasoning tokens are output tokens and are billed as
    /// output (D104 binding constraint 2).
    pub completion_tokens: Option<u64>,
    /// The part of `completion_tokens` the model spent reasoning.
    pub reasoning_tokens: Option<u64>,
    /// What the call was billed, in integer USD micros (one dollar is 1,000,000), **rounded up** to
    /// the whole micro.
    ///
    /// Integer because spec 021 forbids fractional cost (FR077) and fixes the scale at a million
    /// micros to the unit (`specs/021-assistant-conversation-voice/contracts/`
    /// `gateway-accounting.schema.json`). Rounded up because D106 caps
    /// what the provider actually bills: a day summed from these may read a few micros above the
    /// bill, and never below it. USD because it is the only currency D106 approves.
    pub cost_usd_micros: Option<u64>,
}

/// What came back.
#[derive(Debug, Clone)]
pub struct ChatResponse {
    /// The assistant message content, verbatim.
    ///
    /// **Empty when the model wrote no text** — including a reasoning model that spent its whole
    /// allowance thinking ([`FinishReason::Length`]). An empty completion is never an answer:
    /// moderation's parser holds it as `Parse` (D85), and the assistant must record it as a failed
    /// attempt and never show it as a reply (D104 binding constraint 2). It comes back as a
    /// response rather than an error so that its [`usage`](ChatResponse::usage), which was billed,
    /// is not thrown away.
    pub content: String,
    /// The model the gateway says actually answered — not necessarily the one asked for, which is
    /// exactly why it is recorded.
    pub model: String,
    /// The upstream provider the gateway routed to, when it says.
    pub provider: Option<String>,
    /// Wall-clock time for the call.
    pub latency_ms: u32,
    /// Why generation stopped, when the provider says.
    pub finish_reason: Option<FinishReason>,
    /// What the call consumed, or `None` when the answer carried no usage at all.
    pub usage: Option<Usage>,
}

/// Why a call did not produce an answer, classified.
///
/// Deliberately **not** `#[non_exhaustive]`: `ever_now_moderation_api::FailureClass` classifies
/// every variant of this enum into a hold, and that classification must be total. A new failure
/// mode should break that match at compile time so somebody decides what it means — a wildcard arm
/// would silently file the next unknown failure under whatever the previous one meant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GatewayError {
    /// The deadline passed.
    #[error("the model gateway timed out")]
    Timeout,
    /// The connection failed — DNS, refused, reset, TLS.
    #[error("the model gateway is unreachable: {0}")]
    Transport(String),
    /// The gateway answered with a server error.
    #[error("the model gateway returned {status}")]
    ServerError {
        /// The HTTP status.
        status: u16,
    },
    /// The gateway answered with a client error — a bad key, a bad model slug, a bad body.
    #[error("the model gateway refused the request with {status}")]
    ClientError {
        /// The HTTP status.
        status: u16,
    },
    /// The gateway is rate-limiting us.
    #[error("the model gateway is rate limiting")]
    RateLimited,
    /// The answer did not parse, or did not match the requested schema.
    #[error("the model gateway's answer could not be read: {0}")]
    Parse(String),
    /// No credentials, so no gateway. A deployment state, not a runtime failure.
    #[error("no model gateway is configured")]
    Unconfigured,
}

/// Ask a model something.
///
/// Implementations **must not retry internally** on a pre-publication path: a retry loop turns one
/// slow provider into a slow site, and every caller of this contract already has a defined
/// behaviour for failure. Whether to retry is the caller's decision, made where the cost is known.
#[async_trait]
pub trait ModelGateway: Send + Sync + core::fmt::Debug {
    /// One completion.
    ///
    /// # Errors
    /// [`GatewayError`], classified — see its variants.
    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, GatewayError>;
}

#[cfg(test)]
mod tests {
    use super::{
        ASSISTANT_LOG_TARGET, ChatMessage, FinishReason, GatewayError, MODERATION_LOG_TARGET,
        Purpose, Role, Usage,
    };

    #[test]
    fn the_three_roles_spell_themselves_the_way_every_gateway_expects() {
        assert_eq!(Role::System.as_str(), "system");
        assert_eq!(Role::User.as_str(), "user");
        assert_eq!(Role::Assistant.as_str(), "assistant");
        assert_eq!(ChatMessage::system("x").role, Role::System);
        assert_eq!(ChatMessage::user("x").role, Role::User);
        assert_eq!(ChatMessage::assistant("x").role, Role::Assistant);
    }

    /// 🛑 The D85 alert matches on `ever_now.moderation`. Asserted against the literal rather than the
    /// constant, so renaming the constant fails here instead of silently moving the alert's events.
    #[test]
    fn moderation_logs_under_the_alert_target_and_the_assistant_does_not() {
        assert_eq!(MODERATION_LOG_TARGET, "ever_now.moderation");
        assert_eq!(Purpose::Moderation.log_target(), "ever_now.moderation");
        assert_eq!(Purpose::Assistant.log_target(), ASSISTANT_LOG_TARGET);
        // The control: the two purposes really are told apart. If they shared a target, an
        // assistant outage would fire the moderation alert.
        assert_ne!(
            Purpose::Assistant.log_target(),
            Purpose::Moderation.log_target()
        );
    }

    #[test]
    fn finish_reasons_round_trip_and_an_unknown_one_is_kept_not_dropped() {
        for wire in ["stop", "length", "content_filter", "tool_calls", "error"] {
            let reason = FinishReason::from_wire(wire);
            assert_eq!(reason.as_str(), wire);
            assert!(
                !matches!(reason, FinishReason::Other(_)),
                "{wire} is a known reason"
            );
        }
        // The control: a spelling nobody mapped arrives as `Other`, carrying what the provider said.
        let unknown = FinishReason::from_wire("eos_token");
        assert_eq!(unknown, FinishReason::Other("eos_token".to_owned()));
        assert_eq!(unknown.as_str(), "eos_token");
    }

    /// A missing figure is `None`, not zero. A reconciliation that summed a missing cost as zero
    /// would read a call that reported nothing as free.
    #[test]
    fn unreported_usage_is_none_rather_than_zero() {
        let unreported = Usage::default();
        assert_eq!(unreported.cost_usd_micros, None);
        assert_eq!(unreported.reasoning_tokens, None);
        let free = Usage {
            cost_usd_micros: Some(0),
            ..Usage::default()
        };
        assert_ne!(free, unreported, "a reported zero is a different fact");
    }

    /// The classes must be distinguishable, because the moderation alert reports which one it was.
    /// A test that only checked they all exist would pass against an enum with one variant.
    #[test]
    fn failure_classes_are_distinct_values() {
        assert_ne!(GatewayError::Timeout, GatewayError::Unconfigured);
        assert_ne!(
            GatewayError::ServerError { status: 502 },
            GatewayError::ClientError { status: 402 }
        );
        assert_eq!(
            GatewayError::ServerError { status: 502 },
            GatewayError::ServerError { status: 502 }
        );
    }
}
