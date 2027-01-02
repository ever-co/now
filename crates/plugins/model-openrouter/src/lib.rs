// SPDX-License-Identifier: Apache-2.0
//! `ever-now-plugin-model-openrouter` — the model gateway, over `OpenRouter` (D85 §b).
//!
//! One provider for [`ever_now_model_gateway_api::ModelGateway`]. Everything `OpenRouter`-specific
//! stops here: no consumer of the contract knows the endpoint, the header names, or that HTTP is
//! involved.
//!
//! # The retention posture (D85 §2), and exactly how far it is verified
//!
//! D85 §2 requires zero-retention / no-training to be *"configured and **verified**, not assumed"*.
//! This crate does the configuring, in two places on every request:
//!
//! | Sent | Meaning |
//! |---|---|
//! | `provider.data_collection = "deny"` | route only to providers that do not store prompts |
//! | `provider.zdr = true` | zero-data-retention endpoints only |
//!
//! Both are HARD FILTERS: `OpenRouter` drops an endpoint that does not qualify rather than routing
//! to it anyway, so they need no third field to make them binding.
//!
//! 🛑 **`require_parameters: true` is deliberately absent, and a live call is why.** The design
//! specified it as the guard that turns the two above from preferences into constraints. It is not:
//! it filters on *sampling and format parameter support*, and with it set every endpoint for this
//! model is filtered out (`404 … failed_routing_step: "Filter by Parameters"`). It would have held
//! 100% of submissions in production — fail-closed, and useless.
//!
//! **Verified live**: without it, the same request routes to Azure, a zero-retention
//! endpoint, and answers a schema-valid verdict. The check is
//! `crates/api/tests/live_openrouter.rs` — a command somebody can re-run, not a sentence somebody
//! wrote. [`OpenRouterGateway::verify_retention`] is the same call as a library function, for an
//! operator checking a deployment.
//!
//! 🛑 **No `plugins` key is ever sent.** `OpenRouter`'s zero-retention guarantee covers routing to
//! endpoints, not its plugins (web search, file parsing and the like), so a request that named one
//! would carry user content somewhere D107 has not cleared. A test asserts its absence on the bytes.
//!
//! # No retries
//!
//! One call, then a verdict. A retry loop on a latency-sensitive pre-publication path turns one
//! slow provider into a slow site, and the caller's failure behaviour (hold) is already the safe
//! answer. Stated here because "add a retry" is the obvious wrong improvement.
//!
//! # Deadlines are the caller's, under a ceiling that is this crate's
//!
//! Each call is bounded by [`ChatRequest::timeout`], capped at [`MAX_REQUEST_TIMEOUT`]. Moderation
//! asks for six seconds and gets exactly that, as it always has. The assistant's deadline is a
//! proposal still to be decided, so it is the assistant's configuration and not a number in here.
//!
//! # Two log targets, both fixed at compile time
//!
//! Every event about a moderation call goes to `ever_now.moderation`, the target the D85 alert matches
//! on, and every event about an assistant call goes to `ever_now.assistant`. The target comes from the
//! request's [`Purpose`] through a `match` with one constant-target `tracing` call per arm, never
//! from a runtime string: a callsite's target is static, and a moved target disarms the alert
//! without failing anything.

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
use std::sync::Arc;

use async_trait::async_trait;
use ever_now_model_gateway_api::{
    ASSISTANT_LOG_TARGET, ChatRequest, ChatResponse, FinishReason, GatewayError,
    MODERATION_LOG_TARGET, ModelGateway, Purpose, SERVICE_NAME, Usage,
};
use ever_now_plugin_api::{
    Capability, Plugin, PluginContext, PluginId, PluginManifest, PluginResult, Registrar,
    Registration, ServiceId,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;

/// This plugin's compile-time identity.
pub static MANIFEST: PluginManifest = PluginManifest {
    id: PluginId::new("model-openrouter"),
    name: "OpenRouter",
    version: "0.1.0",
    description: "OpenRouter provider for the model-gateway contract.",
    capabilities: &[Capability::HttpOutbound],
};

static PROVIDES: [ServiceId; 1] = [ServiceId::new(SERVICE_NAME)];

/// The API key. Lives in a local, git-ignored env file on a workstation and in the deployment's
/// secret store in a cluster; it is sourced, never echoed, never committed.
pub const API_KEY_ENV: &str = "OPENROUTER_API_KEY";
/// Overrides the endpoint — the tests point it at a local fake, and nothing else should.
pub const BASE_URL_ENV: &str = "OPENROUTER_BASE_URL";
/// One of `OpenRouter`'s two documented attribution headers.
pub const REFERER_ENV: &str = "OPENROUTER_HTTP_REFERER";
/// The other documented attribution header.
pub const TITLE_ENV: &str = "OPENROUTER_X_TITLE";

/// The default endpoint.
pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";

/// The screening deadline (D85 §3: a timeout is a hold), and the connect deadline for every call.
///
/// Six seconds is chosen against the surface moderation guards: a person waiting for a profile
/// save. Longer and the save feels broken; shorter and an ordinary cold start becomes a hold. It is
/// deliberately a constant rather than configuration — a deployment that could raise it could turn
/// the fail-closed behaviour into a very long stall instead.
///
/// The moderation screen now sends its own six seconds as [`ChatRequest::timeout`]
/// (`ever_now_plugin_moderation_ai::SCREEN_TIMEOUT`), and this crate honours whatever a request asks
/// for. What stays here: no call spends longer than this **connecting**, whatever its whole
/// deadline, because an upstream that cannot accept a connection in six seconds is down, and
/// [`OpenRouterGateway::verify_retention`], which has no request to read a deadline from, uses it.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);

/// The longest whole-request deadline any call gets, whatever [`ChatRequest::timeout`] asks for.
///
/// A backstop, not a tuning knob: a caller that asks for more is capped here, so a misconfigured
/// deadline cannot turn a stalled upstream into a wait nobody bounded. Two minutes is an
/// engineering default, set against the measured figures rather than any ruling: the slowest
/// completed assistant step measured took 23 s, and the whole-attempt deadline proposed from
/// it is 60 s. Moderation's six
/// seconds is far below it and is unaffected.
pub const MAX_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);

/// The endpoint this process calls: [`BASE_URL_ENV`] when it is set and not blank, otherwise
/// [`DEFAULT_BASE_URL`].
///
/// One function, because two readers need the same answer: [`OpenRouterGateway::from_env`], and
/// `ever-now-admin moderation-smoke`, whose forced failure must reach the upstream this deployment's
/// screen reaches. A second copy of this rule could send the smoke somewhere the server never calls.
#[must_use]
pub fn base_url_from_env() -> String {
    std::env::var(BASE_URL_ENV)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_owned())
}

/// The deadline one call actually gets: what it asked for, capped at [`MAX_REQUEST_TIMEOUT`].
#[must_use]
pub fn effective_timeout(requested: Duration) -> Duration {
    requested.min(MAX_REQUEST_TIMEOUT)
}

/// The live gateway.
pub struct OpenRouterGateway {
    client: reqwest::Client,
    base_url: String,
    api_key: String,
    referer: Option<String>,
    title: Option<String>,
}

impl core::fmt::Debug for OpenRouterGateway {
    /// Redacting by construction. A `Debug` that printed the key would put it in every error
    /// context, every `dbg!` and every panic message that ever touches this struct.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("OpenRouterGateway")
            .field("base_url", &self.base_url)
            .field("api_key", &"<redacted>")
            .field("referer", &self.referer)
            .field("title", &self.title)
            .finish_non_exhaustive()
    }
}

impl OpenRouterGateway {
    /// Builds a gateway from explicit values — the shape the tests use to point at a fake server.
    ///
    /// # Errors
    /// [`GatewayError::Transport`] when the HTTP client itself cannot be built (a broken TLS
    /// configuration, no available root store).
    pub fn new(
        base_url: impl Into<String>,
        api_key: impl Into<String>,
    ) -> Result<Self, GatewayError> {
        let client = reqwest::Client::builder()
            // The client-wide deadline is only the backstop: every call sets its own, from its
            // request, and a per-request deadline overrides this one.
            .timeout(MAX_REQUEST_TIMEOUT)
            .connect_timeout(REQUEST_TIMEOUT)
            // The client is built once and shared: a per-request client would open a new TLS
            // session for every profile save, which is most of the latency of the call.
            .build()
            .map_err(|error| GatewayError::Transport(error.to_string()))?;
        Ok(Self {
            client,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            api_key: api_key.into(),
            referer: None,
            title: None,
        })
    }

    /// Attaches `OpenRouter`'s attribution headers.
    #[must_use]
    pub fn with_attribution(mut self, referer: Option<String>, title: Option<String>) -> Self {
        self.referer = referer.filter(|v| !v.is_empty());
        self.title = title.filter(|v| !v.is_empty());
        self
    }

    /// Builds a gateway from the environment, or `None` when no key is configured.
    ///
    /// `None` is a legitimate deployment state and not an error: it means this deployment has no
    /// model gateway, which the moderation gate turns into "everything holds". A deployment that
    /// wants to publish must configure a key; a deployment that has not is fail-closed rather than
    /// broken.
    ///
    /// # Errors
    /// [`GatewayError::Transport`] when a key is present but the client cannot be built.
    pub fn from_env() -> Result<Option<Self>, GatewayError> {
        let Some(key) = std::env::var(API_KEY_ENV)
            .ok()
            .filter(|k| !k.trim().is_empty())
        else {
            return Ok(None);
        };
        Ok(Some(Self::new(base_url_from_env(), key)?.with_attribution(
            std::env::var(REFERER_ENV).ok(),
            std::env::var(TITLE_ENV).ok(),
        )))
    }

    /// The request body, including the retention preferences.
    ///
    /// Split out from [`OpenRouterGateway::chat`] so a test can assert the retention fields without
    /// a server: the posture D85 §2 cares about is a property of what we send, and a test that only
    /// checked the round trip could not see it.
    ///
    /// The same body for both purposes: the assistant gets exactly moderation's retention filters,
    /// and neither ever gets a `plugins` key (see the crate docs). [`Purpose`] is not sent; it only
    /// chooses where this process logs.
    #[must_use]
    pub fn body_for(request: &ChatRequest) -> serde_json::Value {
        let messages: Vec<serde_json::Value> = request
            .messages
            .iter()
            .map(|message| {
                serde_json::json!({ "role": message.role.as_str(), "content": message.content })
            })
            .collect();
        let mut body = serde_json::json!({
            "model": request.model,
            "messages": messages,
            "max_tokens": request.max_output_tokens,
            "temperature": request.temperature,
            // D85 §2, and both fields are HARD FILTERS: OpenRouter drops any endpoint that does
            // not qualify rather than routing to it anyway. Verified live: the same
            // call routes to Azure, a zero-retention endpoint. See
            // `crates/api/tests/live_openrouter.rs`, which is the check itself rather than a note
            // about one.
            //
            // 🛑 `require_parameters: true` is deliberately NOT sent, and this is the one place in
            // this crate where a live call overturned the design. It was specified as the guard
            // that makes the two fields above binding — but it is a filter on *sampling and format
            // parameter support*, not on privacy, and with it set every endpoint for this model is
            // filtered out: `404 No endpoints found that can handle the requested parameters`,
            // `failed_routing_step: "Filter by Parameters"`. Shipping it would have held 100% of
            // submissions in production. Fail-closed, and useless. No test that only inspects this
            // body could have caught it, which is exactly why D85 §2 says *verified*, not assumed.
            "provider": {
                "data_collection": "deny",
                "zdr": true
            }
        });
        if let Some(schema) = request.json_schema.as_ref() {
            body["response_format"] = serde_json::json!({
                "type": "json_schema",
                "json_schema": { "name": "verdict", "strict": true, "schema": schema }
            });
        }
        body
    }

    /// One live call whose only purpose is to record what actually happened (D85 §2).
    ///
    /// Returns the raw response body of a minimal completion, so the operator can read back which
    /// provider answered and whether the retention preferences were honoured or the request was
    /// refused for lack of a qualifying provider. It is not called by the server; it exists so the
    /// verification is a command someone ran rather than a sentence someone wrote.
    ///
    /// # Errors
    /// Whatever the call produced, classified.
    pub async fn verify_retention(&self, model: &str) -> Result<serde_json::Value, GatewayError> {
        let body = serde_json::json!({
            "model": model,
            "messages": [{ "role": "user", "content": "Reply with the single word: ok" }],
            "max_tokens": 8,
            "temperature": 0,
            "provider": { "data_collection": "deny", "zdr": true }
        });
        // No request to read a deadline from, so the screening deadline it has always had.
        let response = self.send(&body, REQUEST_TIMEOUT).await?;
        let status = response.status();
        let text = read_body(response).await?;
        let parsed: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "raw": text }));
        Ok(serde_json::json!({ "status": status.as_u16(), "body": parsed }))
    }

    /// Diagnostic: the **full** raw response body for a real [`ChatRequest`] (D85 reproduction).
    ///
    /// [`OpenRouterGateway::chat`] keeps only `choices/0/message/content` and discards everything
    /// else — which is correct for the hot path but blind when the answer is unreadable and the
    /// operator needs to know *why*. This sends exactly what `chat` sends ([`body_for`], schema and
    /// retention filters included) and returns the whole parsed body: `finish_reason`, any
    /// `reasoning` field, and `usage`. It is the command that reproduces a `Parse` hold rather than
    /// a sentence describing one, and it is not on any request path.
    ///
    /// [`body_for`]: OpenRouterGateway::body_for
    ///
    /// # Errors
    /// Whatever the call produced, classified — except a non-2xx status, which is returned in the
    /// `status` field so the body can still be read.
    pub async fn raw_completion(
        &self,
        request: &ChatRequest,
    ) -> Result<serde_json::Value, GatewayError> {
        let body = Self::body_for(request);
        let response = self.send(&body, effective_timeout(request.timeout)).await?;
        let status = response.status();
        let text = read_body(response).await?;
        let parsed: serde_json::Value =
            serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({ "raw": text }));
        Ok(serde_json::json!({ "status": status.as_u16(), "body": parsed }))
    }

    async fn send(
        &self,
        body: &serde_json::Value,
        deadline: Duration,
    ) -> Result<reqwest::Response, GatewayError> {
        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            // From connecting until the last byte of the body, and it overrides the client-wide
            // backstop. This is what makes a caller's `ChatRequest::timeout` real.
            .timeout(deadline)
            .bearer_auth(&self.api_key)
            .header("Content-Type", "application/json");
        if let Some(referer) = self.referer.as_deref() {
            request = request.header("HTTP-Referer", referer);
        }
        if let Some(title) = self.title.as_deref() {
            request = request.header("X-Title", title);
        }
        request
            .json(body)
            .send()
            .await
            .map_err(|error| classify_transport(&error))
    }
}

/// Reads the whole answer. One that stops part way was not unreadable: the deadline passed or the
/// connection went, and [`GatewayError::Parse`] is kept for an answer that arrived.
async fn read_body(response: reqwest::Response) -> Result<String, GatewayError> {
    response
        .text()
        .await
        .map_err(|error| classify_transport(&error))
}

/// Maps a transport failure onto a class. A timeout and a refused connection are different
/// operational facts, and the alert says which.
fn classify_transport(error: &reqwest::Error) -> GatewayError {
    if error.is_timeout() {
        GatewayError::Timeout
    } else {
        GatewayError::Transport(error.to_string())
    }
}

/// Maps a status onto a class.
fn classify_status(status: u16) -> Option<GatewayError> {
    match status {
        200..=299 => None,
        429 => Some(GatewayError::RateLimited),
        400..=499 => Some(GatewayError::ClientError { status }),
        _ => Some(GatewayError::ServerError { status }),
    }
}

/// Classifies an upstream failure `OpenRouter` tunnels **inside an HTTP-200 body**.
///
/// 🛑 `OpenRouter` does not always mirror an upstream
/// provider's failure into the HTTP status: when the upstream is rate-limiting or erroring, the
/// transport is `200 OK` and the *body* carries a top-level `error` object and **no `choices`** —
/// observed verbatim as
/// `{"error":{"code":429,"message":"openai/gpt-5.6-luna is temporarily rate-limited upstream…"}}`.
/// [`classify_status`] never sees it (the status is 200), so without this the call would fall
/// through to "no message content" and be filed as [`GatewayError::Parse`]. Under D85 that still
/// holds — which is correct — but it reports `class="parse"` for what is really a rate limit, and
/// while a shared pool throttles the model that mislabel holds **every** submission behind a
/// phantom parse bug. The hold is right; the class must be true.
///
/// A successful completion body has `choices` and no top-level `error`, so this returns `None` for
/// it — a real answer is never mistaken for a failure. An `error` object with no usable status is
/// still a failure, not an answer: [`GatewayError::Transport`], which holds like every other class.
fn classify_body_error(body: &serde_json::Value) -> Option<GatewayError> {
    let error = body.get("error").filter(|value| value.is_object())?;
    // `code` is the upstream HTTP status where OpenRouter carries one — a number in the observed
    // body, but the string form some providers use is tolerated so a 429 is never read as "no
    // code" and downgraded to a vaguer class.
    let code = error
        .get("code")
        .and_then(|code| {
            code.as_u64()
                .or_else(|| code.as_str().and_then(|text| text.parse().ok()))
        })
        .and_then(|code| u16::try_from(code).ok());
    // Reuse the transport-level mapping so an embedded 429/5xx/4xx classifies EXACTLY like the same
    // status seen on the wire — one rule, not two that can drift.
    Some(
        code.and_then(classify_status)
            .unwrap_or_else(|| GatewayError::Transport("upstream error in a 200 body".to_owned())),
    )
}

/// Logs a refused call under its purpose's target. One `tracing` call per arm, each with a constant
/// target, because a callsite's target is static (see [`Purpose`]).
fn warn_refused(purpose: Purpose, status: u16) {
    match purpose {
        Purpose::Moderation => tracing::warn!(
            target: MODERATION_LOG_TARGET,
            status,
            "the model gateway refused the call"
        ),
        Purpose::Assistant => tracing::warn!(
            target: ASSISTANT_LOG_TARGET,
            status,
            "the model gateway refused the call"
        ),
    }
}

/// Logs an upstream failure tunnelled inside a 200 body under its purpose's target.
fn warn_tunnelled(purpose: Purpose, upstream_code: u64) {
    match purpose {
        Purpose::Moderation => tracing::warn!(
            target: MODERATION_LOG_TARGET,
            upstream_code,
            "the model gateway tunnelled an upstream error in a 200 body; the submission will HOLD"
        ),
        Purpose::Assistant => tracing::warn!(
            target: ASSISTANT_LOG_TARGET,
            upstream_code,
            "the model gateway tunnelled an upstream error in a 200 body; this attempt has no answer"
        ),
    }
}

/// Reads a successful completion body into a [`ChatResponse`].
///
/// Only called once [`classify_body_error`] has ruled out a tunnelled failure. Split out so the
/// reading is testable without a server.
///
/// 🔑 A message whose `content` is `null` or absent is an **empty completion**, not a parse
/// failure. That is what a reasoning model returns when it spends the whole allowance thinking, and
/// the call was billed: raising it as [`GatewayError::Parse`] would throw away the usage the
/// assistant must reconcile (D104 binding constraint 2, D106 binding constraint 2). Moderation is
/// unaffected — an empty answer is not a verdict, so it holds as `Parse` exactly as before. A body
/// with no message at all, or with content that is not text, still fails to parse.
fn response_from(
    parsed: &serde_json::Value,
    request: &ChatRequest,
    latency_ms: u32,
) -> Result<ChatResponse, GatewayError> {
    let choice = parsed
        .pointer("/choices/0")
        .ok_or_else(|| GatewayError::Parse("no choice in the answer".to_owned()))?;
    let message = choice
        .get("message")
        .filter(|message| message.is_object())
        .ok_or_else(|| GatewayError::Parse("no message in the answer".to_owned()))?;
    let content = match message.get("content") {
        Some(serde_json::Value::String(text)) => text.clone(),
        None | Some(serde_json::Value::Null) => String::new(),
        Some(_) => {
            return Err(GatewayError::Parse(
                "the message content is not text".to_owned(),
            ));
        }
    };
    Ok(ChatResponse {
        content,
        model: parsed
            .get("model")
            .and_then(serde_json::Value::as_str)
            .unwrap_or(&request.model)
            .to_owned(),
        provider: parsed
            .get("provider")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        latency_ms,
        finish_reason: choice
            .get("finish_reason")
            .and_then(serde_json::Value::as_str)
            .map(FinishReason::from_wire),
        usage: usage_from(parsed),
    })
}

/// Reads `OpenRouter`'s `usage` object, or `None` when the body has none.
///
/// Reasoning tokens arrive under `completion_tokens_details` and are already counted inside
/// `completion_tokens` (one measured answer: 14 output tokens, 12 of them reasoning). A field
/// that is missing or not a whole number stays `None`, because a figure that was not reported is
/// not zero.
fn usage_from(body: &serde_json::Value) -> Option<Usage> {
    let usage = body.get("usage").filter(|usage| usage.is_object())?;
    let tokens = |pointer: &str| usage.pointer(pointer).and_then(serde_json::Value::as_u64);
    Some(Usage {
        prompt_tokens: tokens("/prompt_tokens"),
        completion_tokens: tokens("/completion_tokens"),
        reasoning_tokens: tokens("/completion_tokens_details/reasoning_tokens"),
        cost_usd_micros: usage.get("cost").and_then(usd_micros_rounded_up),
    })
}

/// `OpenRouter` reports `usage.cost` in dollars as a JSON number (`0.0000102465`). This turns it
/// into integer USD micros, rounded **up**, without a float ever touching the arithmetic.
///
/// The number's own decimal spelling is parsed exactly into a [`Decimal`], so `0.0000102465`
/// becomes 11 micros and not whatever a binary float would round `10.2465` to. A negative cost, a
/// non-number or a value too large for the type is `None`: not reported, so the caller keeps its
/// reservation rather than trusting a figure it cannot read.
fn usd_micros_rounded_up(cost: &serde_json::Value) -> Option<u64> {
    let serde_json::Value::Number(number) = cost else {
        return None;
    };
    let spelled = number.to_string();
    let dollars = if spelled.contains(['e', 'E']) {
        Decimal::from_scientific(&spelled)
    } else {
        Decimal::from_str_exact(&spelled)
    }
    .ok()?;
    if dollars < Decimal::ZERO {
        return None;
    }
    dollars
        .checked_mul(Decimal::from(1_000_000_u32))?
        .ceil()
        .to_u64()
}

#[async_trait]
impl ModelGateway for OpenRouterGateway {
    async fn chat(&self, request: &ChatRequest) -> Result<ChatResponse, GatewayError> {
        let started = std::time::Instant::now();
        let body = Self::body_for(request);
        let response = self.send(&body, effective_timeout(request.timeout)).await?;
        let status = response.status().as_u16();
        if let Some(error) = classify_status(status) {
            // The body is deliberately NOT propagated: an upstream error message can quote the
            // prompt back, and the prompt contains the user's submission. The class is what the
            // caller acts on and the status is what the operator needs.
            warn_refused(request.purpose, status);
            return Err(error);
        }
        let text = read_body(response).await?;
        let parsed: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| GatewayError::Parse(error.to_string()))?;
        // A 200 does not mean the model answered: OpenRouter tunnels an upstream failure as a 200
        // body carrying a top-level `error` and no `choices`. Catch it here, BEFORE the content
        // lookup, so a rate limit is classified as `RateLimited` rather than misread as `Parse`. Both hold under D85; only the class differs, and the class is
        // what tells the operator a marketplace-wide hold is a rate limit and not a parser bug.
        if let Some(error) = classify_body_error(&parsed) {
            // The upstream status code, never the message: an OpenRouter error string can quote the
            // prompt back, and the prompt carries the user's submission.
            let upstream_code = parsed
                .pointer("/error/code")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or_default();
            warn_tunnelled(request.purpose, upstream_code);
            return Err(error);
        }
        let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
        response_from(&parsed, request, latency_ms)
    }
}

/// The plugin wrapper. It carries the gateway the composition root built, so the manifest's
/// `HttpOutbound` declaration and the thing that actually makes the call are the same object.
#[derive(Debug, Default)]
pub struct OpenRouterPlugin {
    gateway: Option<Arc<OpenRouterGateway>>,
}

impl OpenRouterPlugin {
    /// A plugin with no gateway — a deployment with no key. Legitimate, and it screens nothing.
    #[must_use]
    pub const fn new() -> Self {
        Self { gateway: None }
    }

    /// A plugin around a gateway the root already built.
    #[must_use]
    pub const fn with_gateway(gateway: Option<Arc<OpenRouterGateway>>) -> Self {
        Self { gateway }
    }

    /// The gateway, as the contract — for the root to hand to whoever requires `model-gateway`.
    #[must_use]
    pub fn gateway(&self) -> Option<Arc<dyn ModelGateway>> {
        self.gateway
            .clone()
            .map(|gateway| gateway as Arc<dyn ModelGateway>)
    }
}

#[async_trait]
impl Plugin for OpenRouterPlugin {
    fn manifest(&self) -> &'static PluginManifest {
        &MANIFEST
    }

    fn provides(&self) -> &'static [ServiceId] {
        &PROVIDES
    }

    async fn init(&self, cx: &PluginContext) -> PluginResult<()> {
        if let Some(gateway) = self.gateway.as_ref() {
            tracing::info!(
                plugin = cx.plugin().as_str(),
                base_url = %gateway.base_url,
                "model gateway ready"
            );
        } else {
            // Not an error, and deliberately at warn: a deployment without a key holds every
            // submission, which is correct and is also the kind of thing that must not be silent.
            tracing::warn!(
                target: MODERATION_LOG_TARGET,
                plugin = cx.plugin().as_str(),
                "no OPENROUTER_API_KEY: there is no model gateway, so every submission will hold"
            );
        }
        Ok(())
    }

    fn register(&self, _registrar: &mut Registrar<'_>) -> PluginResult<Vec<Registration>> {
        Ok(vec![])
    }
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_REQUEST_TIMEOUT, OpenRouterGateway, OpenRouterPlugin, classify_body_error,
        classify_status, effective_timeout, response_from, usd_micros_rounded_up,
    };
    use core::time::Duration;
    use ever_now_model_gateway_api::{
        ChatMessage, ChatRequest, FinishReason, GatewayError, ModelGateway as _, Purpose, Usage,
    };
    use serde_json::{Value, json};

    // Two tests that talk to a fake `OpenRouter` over a real socket live under `tests/`, not here:
    // `tests/deadline.rs` (a request's own deadline applies) and `tests/log_targets.rs` (moderation
    // logs under `ever_now.moderation`, the assistant under `ever_now.assistant`). The second must run in
    // a test binary of its own, and its file says why. Do not move it back.

    fn request() -> ChatRequest {
        ChatRequest {
            purpose: Purpose::Moderation,
            model: "openai/gpt-5.6-luna".to_owned(),
            messages: vec![ChatMessage::system("policy"), ChatMessage::user("content")],
            max_output_tokens: 64,
            temperature: 0.0,
            json_schema: Some(serde_json::json!({ "type": "object" })),
            timeout: Duration::from_secs(6),
        }
    }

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

    // ── what is sent ───────────────────────────────────────────────────────────────────────────

    /// D85 §2's posture is a property of the bytes we send, so it is asserted on the bytes.
    #[test]
    fn every_request_asks_for_zero_retention_and_never_sends_require_parameters() {
        let body = OpenRouterGateway::body_for(&request());
        assert_eq!(body["provider"]["data_collection"], "deny");
        assert_eq!(body["provider"]["zdr"], true);
        // 🛑 And `require_parameters` must NOT be sent. It reads like a hardening flag and is not
        // one: with it set, every endpoint for this model is filtered out (`404 … failed_routing_
        // step: "Filter by Parameters"`) and the gate holds 100% of submissions. Verified live:
        // `crates/api/tests/live_openrouter.rs` is the check.
        assert!(
            body["provider"].get("require_parameters").is_none(),
            "require_parameters makes the model unroutable; it is not a privacy control"
        );
        assert_eq!(body["model"], "openai/gpt-5.6-luna");
        assert_eq!(body["temperature"], 0.0);
        assert_eq!(body["response_format"]["type"], "json_schema");
        assert_eq!(body["response_format"]["json_schema"]["strict"], true);
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][1]["role"], "user");
    }

    #[test]
    fn a_request_without_a_schema_sends_no_response_format() {
        let mut plain = request();
        plain.json_schema = None;
        let body = OpenRouterGateway::body_for(&plain);
        assert!(body.get("response_format").is_none());
    }

    /// Whether a body asks `OpenRouter` for a plugin, anywhere it could.
    fn names_plugins(body: &Value) -> bool {
        body.get("plugins").is_some() || body["provider"].get("plugins").is_some()
    }

    /// 🛑 Zero retention covers routing, not `OpenRouter`'s plugins, so no body may name one — for
    /// either purpose. And the assistant's multi-turn body gets moderation's retention filters
    /// exactly, with its turns in order and the earlier reply spelled `assistant`.
    #[test]
    fn a_multi_turn_assistant_body_keeps_the_retention_filters_and_never_names_plugins() {
        let moderation = OpenRouterGateway::body_for(&request());
        let assistant = OpenRouterGateway::body_for(&assistant_request());

        let roles: Vec<&str> = assistant["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .filter_map(|message| message["role"].as_str())
            .collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        assert_eq!(assistant["messages"][2]["content"], "an earlier reply");
        assert_eq!(assistant["model"], "deepseek/deepseek-v4.1-flash");
        assert_eq!(assistant["max_tokens"], 2048);
        assert_eq!(
            assistant["provider"],
            json!({ "data_collection": "deny", "zdr": true }),
            "the assistant routes under exactly the filters moderation does, and nothing else"
        );
        assert_eq!(assistant["provider"], moderation["provider"]);
        // The purpose chooses a log target in this process. It is not the provider's business.
        assert!(assistant.get("purpose").is_none());

        for body in [&moderation, &assistant] {
            assert!(!names_plugins(body), "a plugins key reached a body: {body}");
        }
        // The control: the check sees a plugins key where one is planted, at either level, so the
        // absence above is a finding rather than a check that cannot fail.
        let mut top = assistant.clone();
        top["plugins"] = json!([{ "id": "web" }]);
        assert!(names_plugins(&top));
        let mut nested = assistant;
        nested["provider"]["plugins"] = json!([{ "id": "file-parser" }]);
        assert!(names_plugins(&nested));
    }

    // ── deadlines ──────────────────────────────────────────────────────────────────────────────

    /// The deadline a caller asks for is honoured up to the named ceiling and no further.
    #[test]
    fn a_deadline_is_honoured_up_to_the_ceiling_and_capped_above_it() {
        assert_eq!(
            effective_timeout(Duration::from_secs(6)),
            Duration::from_secs(6)
        );
        assert_eq!(
            effective_timeout(Duration::from_secs(60)),
            Duration::from_secs(60)
        );
        assert_eq!(effective_timeout(MAX_REQUEST_TIMEOUT), MAX_REQUEST_TIMEOUT);
        assert_eq!(
            effective_timeout(Duration::from_secs(3_600)),
            MAX_REQUEST_TIMEOUT,
            "an hour-long deadline is capped"
        );
        // The ceiling sits above the deadlines in use and proposed, so it caps nothing real:
        // moderation's six seconds and the proposed 60 s assistant attempt both pass through.
        assert!(MAX_REQUEST_TIMEOUT > Duration::from_secs(60));
    }

    // ── what is read back ──────────────────────────────────────────────────────────────────────

    /// 🔑 D104 binding constraint 2, in the shape a measurement recorded: at an 8-token
    /// ceiling V4.1 Flash spends all eight on reasoning and writes nothing (`finish_reason: length`,
    /// USD 0.0000102465 billed on Relace). That is an empty completion carrying its usage, not a
    /// parse failure that throws the bill away. Both spellings of "no text" read the same.
    #[test]
    fn an_empty_reasoning_only_completion_keeps_its_finish_reason_and_its_billed_usage() {
        for content in [Value::Null, json!("")] {
            let body = json!({
                "model": "deepseek/deepseek-v4.1-flash",
                "provider": "Relace",
                "choices": [{
                    "finish_reason": "length",
                    "message": { "role": "assistant", "content": content, "reasoning": "The user" }
                }],
                "usage": {
                    "prompt_tokens": 37,
                    "completion_tokens": 8,
                    "total_tokens": 45,
                    "cost": 0.000_010_246_5,
                    "completion_tokens_details": { "reasoning_tokens": 8 }
                }
            });
            let answer = response_from(&body, &assistant_request(), 1_524)
                .unwrap_or_else(|error| panic!("{content}: {error:?}"));
            assert_eq!(answer.content, "", "no text was written");
            assert_eq!(answer.finish_reason, Some(FinishReason::Length));
            assert_eq!(answer.provider.as_deref(), Some("Relace"));
            assert_eq!(
                answer.usage,
                Some(Usage {
                    prompt_tokens: Some(37),
                    completion_tokens: Some(8),
                    reasoning_tokens: Some(8),
                    // 10.2465 micros, rounded up.
                    cost_usd_micros: Some(11),
                })
            );
            // The reasoning text is not the answer, and it is not carried as one.
            assert!(!answer.content.contains("The user"));
        }
    }

    /// A body with no usage at all — the shape moderation's fake has always answered with — still
    /// answers, with `usage` and `finish_reason` absent rather than invented.
    #[test]
    fn a_body_without_usage_still_answers_with_usage_none() {
        let body = json!({
            "model": "openai/gpt-5.6-luna",
            "provider": "fake",
            "choices": [{ "message": { "content": "{\"verdict\":\"pass\",\"categories\":[]}" } }]
        });
        let answer = response_from(&body, &request(), 7).expect("an answer");
        assert_eq!(answer.content, r#"{"verdict":"pass","categories":[]}"#);
        assert_eq!(answer.usage, None);
        assert_eq!(answer.finish_reason, None);
        assert_eq!(answer.model, "openai/gpt-5.6-luna");
        assert_eq!(answer.latency_ms, 7);

        // A usage object with nothing in it is reported-as-empty, not absent: every figure `None`.
        let mut bare = body;
        bare["usage"] = json!({});
        assert_eq!(
            response_from(&bare, &request(), 7)
                .expect("an answer")
                .usage,
            Some(Usage::default())
        );
    }

    /// Empty content is carried; a body that is not a completion still fails to parse. Those are
    /// different facts, and loosening the first must not loosen the second.
    #[test]
    fn a_body_with_no_message_or_non_text_content_is_still_a_parse_failure() {
        for unreadable in [
            json!({ "model": "m" }),
            json!({ "choices": [] }),
            json!({ "choices": [{ "finish_reason": "stop" }] }),
            json!({ "choices": [{ "message": "not an object" }] }),
            json!({ "choices": [{ "message": { "content": 42 } }] }),
            json!({ "choices": [{ "message": { "content": [{ "type": "text", "text": "x" }] } }] }),
        ] {
            assert!(
                matches!(
                    response_from(&unreadable, &request(), 1),
                    Err(GatewayError::Parse(_))
                ),
                "must not read as an answer: {unreadable}"
            );
        }
        // The control: the smallest real answer reads.
        let real = json!({ "choices": [{ "message": { "content": "ok" } }] });
        let answer = response_from(&real, &request(), 1).expect("an answer");
        assert_eq!(answer.content, "ok");
        assert_eq!(
            answer.model, "openai/gpt-5.6-luna",
            "the requested model when none is reported"
        );
    }

    /// Dollars to integer micros, exactly and rounded up, from the number as `serde_json` holds it.
    #[test]
    fn a_billed_cost_becomes_integer_micros_rounded_up_and_never_from_a_float() {
        for (cost, micros) in [
            (json!(0.000_010_246_5), Some(11)),
            (json!(0.000_338_354_28), Some(339)),
            (json!(0.000_001), Some(1)),
            (json!(0.25), Some(250_000)),
            (json!(1.5), Some(1_500_000)),
            (json!(0), Some(0)),
            (json!(0.0), Some(0)),
            // A tenth of a micro is still billed, so it is one micro, not zero.
            (json!(1e-7), Some(1)),
            (json!(2.5e-6), Some(3)),
            // Not a cost this can trust: kept out, so a caller keeps its reservation.
            (json!(-0.01), None),
            (json!("0.01"), None),
            (Value::Null, None),
        ] {
            assert_eq!(usd_micros_rounded_up(&cost), micros, "{cost}");
        }
    }

    #[test]
    fn statuses_map_to_classes_and_success_maps_to_none() {
        assert!(classify_status(200).is_none());
        assert!(classify_status(299).is_none());
        assert_eq!(classify_status(429), Some(GatewayError::RateLimited));
        assert_eq!(
            classify_status(401),
            Some(GatewayError::ClientError { status: 401 })
        );
        assert_eq!(
            classify_status(503),
            Some(GatewayError::ServerError { status: 503 })
        );
    }

    /// 🛑 The tunnelled failure, in one function. `OpenRouter` tunnels an upstream failure as a 200
    /// body with a top-level `error` and no `choices`; a parser without this reads that as `Parse`.
    /// The body here is the one the live API returned, verbatim.
    #[test]
    fn an_upstream_error_in_a_200_body_is_classified_by_its_code_not_as_parse() {
        // The exact production body (from `crates/api/tests/live_openrouter.rs`), which a parser
        // without this function holds under `class="parse"`.
        let rate_limited = serde_json::json!({
            "error": {
                "code": 429,
                "message": "openai/gpt-5.6-luna is temporarily rate-limited upstream. Please retry \
                            shortly, or add your own key to accumulate your rate limits."
            },
            "id": "gen-1788491239-cFOdIgF4SHUoxFRycsrU"
        });
        assert_eq!(
            classify_body_error(&rate_limited),
            Some(GatewayError::RateLimited),
            "the prod body must be a rate limit, not a parse failure"
        );

        // 5xx and 4xx embedded codes classify like the same status on the wire.
        assert_eq!(
            classify_body_error(&serde_json::json!({ "error": { "code": 503 } })),
            Some(GatewayError::ServerError { status: 503 })
        );
        assert_eq!(
            classify_body_error(&serde_json::json!({ "error": { "code": 400 } })),
            Some(GatewayError::ClientError { status: 400 })
        );
        // The string form of a code is tolerated, so a 429 is never downgraded for want of a number.
        assert_eq!(
            classify_body_error(&serde_json::json!({ "error": { "code": "429" } })),
            Some(GatewayError::RateLimited)
        );
        // An error object with no usable code is still an error, not an answer.
        assert_eq!(
            classify_body_error(&serde_json::json!({ "error": { "message": "unknown" } })),
            Some(GatewayError::Transport(
                "upstream error in a 200 body".to_owned()
            ))
        );

        // 🔒 THE CONTROL: a real completion body has `choices` and no `error`, and must NOT be read
        // as a failure — otherwise the guard above would hold every clean answer.
        let real_answer = serde_json::json!({
            "model": "openai/gpt-5.6-luna",
            "provider": "Azure",
            "choices": [{ "message": { "content": "{\"categories\":[],\"verdict\":\"pass\"}" } }]
        });
        assert_eq!(
            classify_body_error(&real_answer),
            None,
            "a real answer must never be mistaken for an upstream error"
        );
        // A body that carries an explicit `error: null` on success is also not a failure.
        assert_eq!(
            classify_body_error(&serde_json::json!({ "error": null, "choices": [] })),
            None
        );
    }

    /// The key must not be printable. A `Debug` that leaked it would put it in every panic message
    /// and every `tracing` field that ever formats this struct.
    #[test]
    fn the_debug_rendering_never_carries_the_key() {
        let gateway = OpenRouterGateway::new("http://127.0.0.1:1", "redaction-canary-DO-NOT-LOG")
            .expect("client");
        let rendered = format!("{gateway:?}");
        assert!(
            !rendered.contains("redaction-canary"),
            "the key reached a Debug rendering: {rendered}"
        );
        assert!(rendered.contains("<redacted>"));
        // The control: the field that IS safe to print is printed, so the assertion above is about
        // redaction rather than about a Debug that renders nothing.
        assert!(rendered.contains("127.0.0.1"));
    }

    /// A refused connection is a transport failure, not a pass. This is the smallest possible
    /// version of the outage case, and it runs without a server.
    #[tokio::test]
    async fn a_refused_connection_is_a_classified_transport_failure() {
        // Port 1 on loopback: nothing listens, and the connection is refused rather than hanging.
        let gateway = OpenRouterGateway::new("http://127.0.0.1:1", "key").expect("client");
        let error = gateway.chat(&request()).await.expect_err("no server");
        assert!(
            matches!(error, GatewayError::Transport(_) | GatewayError::Timeout),
            "got: {error:?}"
        );
    }

    #[test]
    fn a_plugin_without_a_key_has_no_gateway_and_says_so_rather_than_pretending() {
        let plugin = OpenRouterPlugin::new();
        assert!(plugin.gateway().is_none());

        // The control: a plugin built WITH a gateway hands one out, so the `None` above is the
        // absence of a key rather than an accessor that always returns nothing.
        let configured = OpenRouterPlugin::with_gateway(Some(std::sync::Arc::new(
            OpenRouterGateway::new("http://127.0.0.1:1", "key").expect("client"),
        )));
        assert!(configured.gateway().is_some());
    }
}
