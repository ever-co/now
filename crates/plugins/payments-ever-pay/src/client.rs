// SPDX-License-Identifier: Apache-2.0
//! A small typed client for the part of Ever Pay's public API this rail calls.
//!
//! Ruling Q-14: Ever Now calls Ever Pay's **public HTTP API** — no embedded engine, no private
//! seam. The contract is `contracts/openapi/ever-pay.v1.json` in the Ever Pay repository (the
//! MVP surface of its spec 004); the wire types here read only the fields this rail acts on and
//! ignore the rest, so an additive change on Ever Pay's side never breaks a deployed Ever Now.
//!
//! Every `POST` carries an `Idempotency-Key` (Ever Pay replays the first answer for 24 hours), and
//! the keys this rail sends are derived from Ever Now's own movement keys, so a worker retry is the same
//! request byte for byte. Errors arrive as RFC 9457 problems with a `slug`; [`ApiError::rail`]
//! sorts them into the contract's three reactions.

use std::time::Duration;

use ever_now_payments_api::RailError;
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// The client-wide deadline. A rail call is never made inside a transaction, so a slow Ever Pay
/// costs a worker slot, not a lock; the job's own retry ladder handles the rest.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// A refund waits longer than any other call: Ever Pay bounds its own rail call at 60 s and answers
/// within it (`refund_pending` when the outcome is still unknown). Giving up at 20 s would let the
/// rail release its per-flow refund lock while Ever Pay was still refunding, and the next refund of
/// the flow plan from headroom that is already spoken for.
const REFUND_TIMEOUT: Duration = Duration::from_secs(90);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// The longest `Retry-After` waited out inside one call.
const MAX_INLINE_WAIT_SECONDS: u64 = 5;

/// What went wrong talking to Ever Pay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// The request never got an answer: DNS, connect, TLS, timeout.
    Transport(String),
    /// Ever Pay answered with a problem document.
    Problem {
        /// HTTP status.
        status: u16,
        /// The problem's machine-readable `slug`.
        slug: String,
        /// The problem's `detail`, for the operator.
        detail: String,
        /// The flow a `409 flow_reference_in_use` names: the open flow that already holds the
        /// reference.
        flow: Option<String>,
    },
    /// Ever Pay answered 2xx with a body this client cannot read.
    Decode(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(message) => write!(f, "ever pay unreachable: {message}"),
            Self::Problem {
                status,
                slug,
                detail,
                ..
            } => write!(f, "ever pay answered {status} {slug}: {detail}"),
            Self::Decode(message) => write!(f, "ever pay answer unreadable: {message}"),
        }
    }
}

impl std::error::Error for ApiError {}

/// Problem slugs that mean "the payer's side said no" — terminal for this attempt, and the
/// caller's decision what to tell the buyer, never a retry.
const DECLINE_SLUGS: &[&str] = &[
    "payer_has_no_payment_method",
    "card_declined",
    "reservation_not_usable",
];

impl ApiError {
    /// The slug, when Ever Pay sent a problem.
    #[must_use]
    pub fn slug(&self) -> Option<&str> {
        match self {
            Self::Problem { slug, .. } => Some(slug),
            _ => None,
        }
    }

    /// The open flow a `409 flow_reference_in_use` names, when it names one.
    #[must_use]
    pub fn conflicting_flow(&self) -> Option<&str> {
        match self {
            Self::Problem { flow, .. } => flow.as_deref(),
            _ => None,
        }
    }

    /// The HTTP status, when Ever Pay answered.
    #[must_use]
    pub const fn status(&self) -> Option<u16> {
        match self {
            Self::Problem { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// Sorts the failure into the contract's three reactions.
    ///
    /// - unreachable, `5xx`, `429`, or a request still in flight under the same key → retry with
    ///   the same key (that key is what makes the retry safe);
    /// - a payer-side refusal → [`RailError::Declined`];
    /// - everything else — a bad key, an unknown object, a policy gate, a conflict the request
    ///   reproduces — → [`RailError::Permanent`], because waiting will not change the answer.
    ///   That includes `409 refund_stuck`: another refund on the charge needs an
    ///   operator, none was made for this request, and the answer is kept under its key.
    #[must_use]
    pub fn rail(&self) -> RailError {
        match self {
            Self::Transport(message) => RailError::Retryable {
                message: message.clone(),
            },
            Self::Problem { status, slug, .. }
                if *status >= 500
                    || *status == 429
                    || slug == "idempotency_key_in_flight"
                    || slug == "rail_unavailable"
                    // One refund per charge at a time: never stored under the key, so the same
                    // request under the same key is sent again after a wait.
                    || slug == "refund_in_progress"
                    // A refund whose outcome Ever Pay does not know yet (its rail call timed out or
                    // failed transiently): not kept under the key, so the same key resumes Ever
                    // Pay's saved plan. Never a new key.
                    || slug == "refund_pending" =>
            {
                RailError::Retryable {
                    message: self.to_string(),
                }
            }
            Self::Problem { slug, .. } if DECLINE_SLUGS.contains(&slug.as_str()) => {
                RailError::Declined {
                    reason: slug.clone(),
                }
            }
            Self::Problem { .. } | Self::Decode(_) => RailError::Permanent {
                message: self.to_string(),
            },
        }
    }
}

/// Money as Ever Pay writes it: `{"amount":"29.06","currency":"USD","minor":2906}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ApiMoney {
    /// Decimal major units.
    pub amount: String,
    /// ISO code.
    pub currency: String,
    /// Minor units, where the object carries them.
    #[serde(default)]
    pub minor: Option<i64>,
}

/// A payer (`pyr_…`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Payer {
    /// `pyr_…`
    pub id: String,
    /// The Ever Now account id, once attached.
    #[serde(default)]
    pub external_id: Option<String>,
    /// The address on file.
    #[serde(default)]
    pub email: Option<String>,
}

/// A payee's connection to their own payment account.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Connect {
    /// `needs_connect | connected | needs_attention | disconnected`.
    pub status: String,
    /// The provider account, once connected.
    #[serde(default)]
    pub account_id: Option<String>,
    /// Where the payee resolves what the provider still wants.
    #[serde(default)]
    pub requirements_url: Option<String>,
}

/// A payee (`pye_…`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Payee {
    /// `pye_…`
    pub id: String,
    /// The Ever Now account id.
    #[serde(default)]
    pub external_id: Option<String>,
    /// The connection.
    pub connect: Connect,
    /// `can_receive | needs_connect | needs_attention | restricted`.
    pub standing: String,
}

/// `GET /v1/payees/{id}/standing`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Standing {
    /// `pye_…`
    pub payee: String,
    /// `can_receive | needs_connect | needs_attention | restricted`.
    pub standing: String,
    /// The connection.
    pub connect: Connect,
}

/// A hosted session (`cs_…`): a payee connecting, or a payer saving a method.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HostedSession {
    /// `cs_…`
    pub id: String,
    /// `connect | save_method` (absent on the create answers, which name it by `object`).
    #[serde(default)]
    pub kind: Option<String>,
    /// Where the person goes; absent on the public read-back.
    #[serde(default)]
    pub url: Option<String>,
    /// `open | complete | expired`.
    pub status: String,
    /// RFC 3339.
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// A saved payment method (`pm_…`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PaymentMethod {
    /// `pm_…`
    pub id: String,
    /// `active | removed`.
    pub status: String,
    /// `card | us_bank_account`.
    #[serde(default)]
    pub kind: Option<String>,
    /// The card's brand (`visa`, …), for saying which card pays.
    #[serde(default)]
    pub brand: Option<String>,
    /// The card's last four digits, for the same.
    #[serde(default)]
    pub last4: Option<String>,
}

/// A pipe (`pipe_…`): how an account's flows are funded and paid out.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Pipe {
    /// `pipe_…`
    pub id: String,
    /// The rail a flow on this pipe charges on (`stripe`, `fake`, …).
    pub funding_rail: String,
    /// Whether it is the account's default, the pipe a flow uses when it names none.
    #[serde(default)]
    pub default: bool,
}

/// What has accrued on a flow.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Accrued {
    /// Decimal, rounded down.
    pub amount: String,
    /// The same amount in minor units, where Ever Pay states it.
    #[serde(default)]
    pub minor: Option<i64>,
}

/// A flow (`flow_…`) — the fields this rail acts on.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Flow {
    /// `flow_…`
    pub id: String,
    /// `scheduled | active | paused | frozen | closed`.
    pub status: String,
    /// Why it is paused, when it is.
    #[serde(default)]
    pub paused_reason: Option<String>,
    /// Accrued so far.
    pub accrued: Accrued,
    /// Charged so far (captures and charges that succeeded).
    pub charged: Accrued,
    /// The integrator's reference (`ever-now:slot:<id>`).
    #[serde(default)]
    pub reference: Option<String>,
    /// The payer (`pyr_…`).
    #[serde(default)]
    pub payer: Option<String>,
    /// The integrator's metadata (`ever_now_slot`, `ever_now_movement`).
    #[serde(default)]
    pub metadata: Value,
    /// The ticker's only input, passed through to the meter verbatim.
    #[serde(default)]
    pub sync: Value,
    /// The exact rate, `{num, den}` nanominor per nanosecond.
    #[serde(default)]
    pub rate_exact: Value,
    /// The fee legs, each with its own `rate_exact`.
    #[serde(default)]
    pub fees: Value,
}

/// A failed charge's reason.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Failure {
    /// The provider's decline code, opaque.
    pub code: String,
}

/// A charge (`chg_…`): an authorization, a capture, a bank charge.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Charge {
    /// `chg_…`
    pub id: String,
    /// `authorize | capture | charge | refund`.
    pub kind: String,
    /// `pending | succeeded | failed | canceled`.
    pub status: String,
    /// The flow it belongs to.
    #[serde(default)]
    pub flow: Option<String>,
    /// The amount.
    pub amount: ApiMoney,
    /// Ever Now's share, collected as the provider's application fee.
    pub application_fee: ApiMoney,
    /// Set when it failed.
    #[serde(default)]
    pub failure: Option<Failure>,
}

/// A reservation (`rsv_…`): an authorization on the payee's account.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Reservation {
    /// `rsv_…`
    pub id: String,
    /// `pyr_…`
    pub payer: String,
    /// `pye_…`
    pub payee: String,
    /// The flow it funds, once one adopted it.
    #[serde(default)]
    pub flow: Option<String>,
    /// What is authorized.
    pub amount: ApiMoney,
    /// `authorized | captured | released | failed | expired`.
    pub status: String,
    /// RFC 3339.
    #[serde(default)]
    pub expires_at: Option<String>,
}

/// A refund (`rf_…`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Refund {
    /// `rf_…`
    pub id: String,
    /// What was refunded.
    pub amount: ApiMoney,
    /// `succeeded | pending | failed`.
    pub status: String,
}

/// A payee's payout at their own provider, mirrored by Ever Pay.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Payout {
    /// `po_…`
    pub id: String,
    /// What was paid out.
    pub amount: ApiMoney,
    /// The provider's status, opaque.
    pub status: String,
}

/// A webhook endpoint, as created (the secret is shown once).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WebhookEndpoint {
    /// `we_…`
    pub id: String,
    /// The signing secret — present only on the create answer.
    #[serde(default)]
    pub secret: Option<String>,
}

/// A page of a list.
#[derive(Debug, Clone, Deserialize)]
pub struct List<T> {
    /// The rows.
    pub data: Vec<T>,
}

/// The client. Cheap to clone: `reqwest::Client` is an `Arc` inside.
#[derive(Clone)]
pub struct EverPayClient {
    http: reqwest::Client,
    base_url: String,
    secret_key: String,
}

impl std::fmt::Debug for EverPayClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The key never reaches a log line: a `{client:?}` in an error path is one away from one.
        f.debug_struct("EverPayClient")
            .field("base_url", &self.base_url)
            .field("secret_key", &"<redacted>")
            .finish_non_exhaustive()
    }
}

/// Percent-encodes a query value (RFC 3986 unreserved characters pass through).
fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

impl EverPayClient {
    /// Builds a client for `base_url` (e.g. `https://pay-app.ever.co`) with an `sk_`/`rk_` key.
    ///
    /// # Errors
    /// [`ApiError::Transport`] when the HTTP client cannot be built (no TLS root store).
    pub fn new(base_url: &str, secret_key: &str) -> Result<Self, ApiError> {
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .connect_timeout(CONNECT_TIMEOUT)
            .user_agent(concat!(
                "ever-now-payments-ever-pay/",
                env!("CARGO_PKG_VERSION")
            ))
            .build()
            .map_err(|error| ApiError::Transport(error.to_string()))?;
        Ok(Self {
            http,
            base_url: base_url.trim_end_matches('/').to_owned(),
            secret_key: secret_key.to_owned(),
        })
    }

    /// The origin this client talks to.
    #[must_use]
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        idempotency_key: Option<&str>,
        body: Option<&Value>,
        authenticated: bool,
    ) -> Result<T, ApiError> {
        self.send_within(method, path, idempotency_key, body, authenticated, None)
            .await
    }

    /// [`Self::send`] with its own time limit (`None`: the client's).
    async fn send_within<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        idempotency_key: Option<&str>,
        body: Option<&Value>,
        authenticated: bool,
        timeout: Option<Duration>,
    ) -> Result<T, ApiError> {
        // One honoured `Retry-After`: a rate limit that asks for a moment is waited out once,
        // inside the call; a longer one goes back to the job's own retry ladder, same key.
        let mut waited = false;
        loop {
            let mut request = self
                .http
                .request(method.clone(), format!("{}{path}", self.base_url));
            if authenticated {
                request = request.bearer_auth(&self.secret_key);
            }
            if let Some(key) = idempotency_key {
                request = request.header("Idempotency-Key", key);
            }
            if let Some(body) = body {
                request = request.json(body);
            }
            if let Some(timeout) = timeout {
                request = request.timeout(timeout);
            }
            let response = request
                .send()
                .await
                .map_err(|error| ApiError::Transport(error.without_url().to_string()))?;
            let status = response.status();
            let retry_after = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok());
            let bytes = response
                .bytes()
                .await
                .map_err(|error| ApiError::Transport(error.without_url().to_string()))?;
            if status.is_success() {
                return serde_json::from_slice(&bytes)
                    .map_err(|error| ApiError::Decode(format!("{path}: {error}")));
            }
            if status == StatusCode::TOO_MANY_REQUESTS
                && !waited
                && let Some(seconds) = retry_after.filter(|s| *s <= MAX_INLINE_WAIT_SECONDS)
            {
                waited = true;
                tokio::time::sleep(Duration::from_secs(seconds.max(1))).await;
                continue;
            }
            return Err(problem(status, &bytes));
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        self.send(Method::GET, path, None, None, true).await
    }

    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        idempotency_key: &str,
        body: &Value,
    ) -> Result<T, ApiError> {
        self.send(Method::POST, path, Some(idempotency_key), Some(body), true)
            .await
    }

    // ── payers ────────────────────────────────────────────────────────────────────────────────

    /// `GET /v1/payers?external_id=` — the payer attached to an Ever Now account.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn payer_by_external_id(&self, external_id: &str) -> Result<Option<Payer>, ApiError> {
        let list: List<Payer> = self
            .get(&format!("/v1/payers?external_id={}", encode(external_id)))
            .await?;
        Ok(list.data.into_iter().next())
    }

    /// `POST /v1/payers`.
    ///
    /// # Errors
    /// As [`ApiError`]; `409 external_id_taken` when the account already has one.
    pub async fn create_payer(
        &self,
        name: &str,
        email: Option<&str>,
        external_id: Option<&str>,
        idempotency_key: &str,
    ) -> Result<Payer, ApiError> {
        self.post(
            "/v1/payers",
            idempotency_key,
            &json!({ "name": name, "email": email, "external_id": external_id }),
        )
        .await
    }

    /// `PATCH /v1/payers/{id}` — attach the Ever Now account a signed-out buyer's payment minted.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn attach_payer(&self, payer: &str, external_id: &str) -> Result<Payer, ApiError> {
        self.send(
            Method::PATCH,
            &format!("/v1/payers/{payer}"),
            None,
            Some(&json!({ "external_id": external_id })),
            true,
        )
        .await
    }

    /// `GET /v1/payers/{id}/payment_methods`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn payment_methods(&self, payer: &str) -> Result<Vec<PaymentMethod>, ApiError> {
        let list: List<PaymentMethod> = self
            .get(&format!("/v1/payers/{payer}/payment_methods"))
            .await?;
        Ok(list.data)
    }

    /// `GET /v1/pipes` — the account's pipes, its default among them.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn pipes(&self) -> Result<Vec<Pipe>, ApiError> {
        let list: List<Pipe> = self.get("/v1/pipes").await?;
        Ok(list.data)
    }

    /// `POST /v1/payers/{id}/payment_methods/setup_session` — the buyer saves a card once.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn setup_session(
        &self,
        payer: &str,
        return_url: Option<&str>,
        idempotency_key: &str,
    ) -> Result<HostedSession, ApiError> {
        self.post(
            &format!("/v1/payers/{payer}/payment_methods/setup_session"),
            idempotency_key,
            &json!({ "kind": "card", "return_url": return_url }),
        )
        .await
    }

    /// `POST /v1/payers/{id}/reservations/adopt` — adopt an authorization already made on the
    /// payee's account.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn adopt_reservation(
        &self,
        buyer: &str,
        seller: &str,
        rail_ref: &str,
        amount: &str,
        currency: &str,
        idempotency_key: &str,
    ) -> Result<Reservation, ApiError> {
        self.post(
            &format!("/v1/payers/{buyer}/reservations/adopt"),
            idempotency_key,
            &json!({
                "payee": seller,
                "rail_ref": rail_ref,
                "amount": { "amount": amount, "currency": currency },
            }),
        )
        .await
    }

    /// `GET /v1/reservations/{id}`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn reservation(&self, id: &str) -> Result<Reservation, ApiError> {
        self.get(&format!("/v1/reservations/{id}")).await
    }

    /// `POST /v1/reservations/{id}/release`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn release_reservation(
        &self,
        id: &str,
        idempotency_key: &str,
    ) -> Result<Value, ApiError> {
        self.post(
            &format!("/v1/reservations/{id}/release"),
            idempotency_key,
            &json!({}),
        )
        .await
    }

    // ── payees ────────────────────────────────────────────────────────────────────────────────

    /// `GET /v1/payees?external_id=`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn payee_by_external_id(&self, external_id: &str) -> Result<Option<Payee>, ApiError> {
        let list: List<Payee> = self
            .get(&format!("/v1/payees?external_id={}", encode(external_id)))
            .await?;
        Ok(list.data.into_iter().next())
    }

    /// `GET /v1/payees/{id}`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn payee(&self, id: &str) -> Result<Payee, ApiError> {
        self.get(&format!("/v1/payees/{id}")).await
    }

    /// `POST /v1/payees`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn create_payee(
        &self,
        name: &str,
        email: &str,
        external_id: &str,
        country: &str,
        idempotency_key: &str,
    ) -> Result<Payee, ApiError> {
        self.post(
            "/v1/payees",
            idempotency_key,
            &json!({
                "name": name,
                "email": email,
                "external_id": external_id,
                "country": country,
            }),
        )
        .await
    }

    /// `POST /v1/payees/{id}/connect/sessions` — the seller connects their OWN account.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn connect_session(
        &self,
        payee: &str,
        return_url: &str,
        idempotency_key: &str,
    ) -> Result<HostedSession, ApiError> {
        self.post(
            &format!("/v1/payees/{payee}/connect/sessions"),
            idempotency_key,
            &json!({ "return_url": return_url }),
        )
        .await
    }

    /// `GET /v1/payees/{id}/standing`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn standing(&self, payee: &str) -> Result<Standing, ApiError> {
        self.get(&format!("/v1/payees/{payee}/standing")).await
    }

    /// `GET /v1/payees/{id}/payouts` — the seller's own provider payouts, mirrored.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn payouts(&self, payee: &str) -> Result<Vec<Payout>, ApiError> {
        let list: List<Payout> = self.get(&format!("/v1/payees/{payee}/payouts")).await?;
        Ok(list.data)
    }

    // ── hosted sessions (public: the session id is the token) ─────────────────────────────────

    /// `GET /v1/sessions/{id}`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn session(&self, id: &str) -> Result<HostedSession, ApiError> {
        self.send(
            Method::GET,
            &format!("/v1/sessions/{id}"),
            None,
            None,
            false,
        )
        .await
    }

    /// `POST /v1/sessions/{id}/complete` — what the hosted page posts; tests on the fake rail use
    /// it to stand in for the person (`{}` connects, `{"card":{…}}` saves a card).
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn complete_session(
        &self,
        id: &str,
        body: &Value,
    ) -> Result<HostedSession, ApiError> {
        self.send(
            Method::POST,
            &format!("/v1/sessions/{id}/complete"),
            None,
            Some(body),
            false,
        )
        .await
    }

    // ── flows ─────────────────────────────────────────────────────────────────────────────────

    /// `POST /v1/flows`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn open_flow(&self, body: &Value, idempotency_key: &str) -> Result<Flow, ApiError> {
        self.post("/v1/flows", idempotency_key, body).await
    }

    /// `GET /v1/flows/{id}`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn flow(&self, id: &str) -> Result<Flow, ApiError> {
        self.get(&format!("/v1/flows/{id}")).await
    }

    /// `GET /v1/flows?reference=` — the flow an integrator opened under its own reference, for
    /// adopting it when the opening answer was lost (a reused key, or one older than Ever Pay's
    /// replay window).
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn flows_by_reference(&self, reference: &str) -> Result<Vec<Flow>, ApiError> {
        let list: List<Flow> = self
            .get(&format!("/v1/flows?reference={}", encode(reference)))
            .await?;
        Ok(list.data)
    }

    /// `GET /v1/payers/{id}/reservations` — the payer's authorizations, newest first.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn payer_reservations(&self, payer: &str) -> Result<Vec<Reservation>, ApiError> {
        let list: List<Reservation> = self
            .get(&format!("/v1/payers/{payer}/reservations"))
            .await?;
        Ok(list.data)
    }

    /// `POST /v1/flows/{id}/close` — the final checkpoint: the block is captured for exactly what
    /// accrued and the rest released. Closing a closed flow returns it unchanged.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn close_flow(&self, id: &str, idempotency_key: &str) -> Result<Flow, ApiError> {
        self.post(
            &format!("/v1/flows/{id}/close"),
            idempotency_key,
            &json!({}),
        )
        .await
    }

    /// `POST /v1/flows/{id}/pause`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn pause_flow(&self, id: &str, idempotency_key: &str) -> Result<Flow, ApiError> {
        self.post(
            &format!("/v1/flows/{id}/pause"),
            idempotency_key,
            &json!({}),
        )
        .await
    }

    /// `POST /v1/flows/{id}/resume`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn resume_flow(&self, id: &str, idempotency_key: &str) -> Result<Flow, ApiError> {
        self.post(
            &format!("/v1/flows/{id}/resume"),
            idempotency_key,
            &json!({}),
        )
        .await
    }

    /// `GET /v1/flows/{id}/charges`, OLDEST first: Ever Pay lists a flow's charges by `created_at`,
    /// ascending, unpaged.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn flow_charges(&self, id: &str) -> Result<Vec<Charge>, ApiError> {
        let list: List<Charge> = self.get(&format!("/v1/flows/{id}/charges")).await?;
        Ok(list.data)
    }

    /// `POST /v1/charges/{id}/refund`.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn refund_charge(
        &self,
        charge: &str,
        amount: &str,
        idempotency_key: &str,
    ) -> Result<Refund, ApiError> {
        self.send_within(
            Method::POST,
            &format!("/v1/charges/{charge}/refund"),
            Some(idempotency_key),
            Some(&json!({ "amount": amount })),
            true,
            Some(REFUND_TIMEOUT),
        )
        .await
    }

    // ── webhooks ──────────────────────────────────────────────────────────────────────────────

    /// `POST /v1/webhook_endpoints` — returns the signing secret once. An operator step (or a
    /// test's), never something the rail does on its own.
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn create_webhook_endpoint(
        &self,
        url: &str,
        enabled_events: &[&str],
        idempotency_key: &str,
    ) -> Result<WebhookEndpoint, ApiError> {
        self.post(
            "/v1/webhook_endpoints",
            idempotency_key,
            &json!({ "url": url, "enabled_events": enabled_events, "include_snapshot": true }),
        )
        .await
    }

    /// `DELETE /v1/webhook_endpoints/{id}` — retires an endpoint (Ever Pay disables it).
    ///
    /// # Errors
    /// As [`ApiError`].
    pub async fn delete_webhook_endpoint(&self, id: &str) -> Result<Value, ApiError> {
        self.send(
            Method::DELETE,
            &format!("/v1/webhook_endpoints/{id}"),
            None,
            None,
            true,
        )
        .await
    }
}

/// Reads an RFC 9457 problem; a body that is not one still yields the status, so a proxy's HTML
/// error page is classified by its status rather than mistaken for success.
fn problem(status: StatusCode, bytes: &[u8]) -> ApiError {
    let body: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
    let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_owned);
    ApiError::Problem {
        status: status.as_u16(),
        slug: text("slug").unwrap_or_else(|| format!("http_{}", status.as_u16())),
        detail: text("detail")
            .or_else(|| text("title"))
            .unwrap_or_else(|| status.canonical_reason().unwrap_or("").to_owned()),
        flow: text("flow"),
    }
}

#[cfg(test)]
mod tests {
    use super::{ApiError, encode, problem};
    use ever_now_payments_api::RailError;
    use reqwest::StatusCode;

    fn p(status: u16, slug: &str) -> ApiError {
        ApiError::Problem {
            status,
            slug: slug.to_owned(),
            detail: String::new(),
            flow: None,
        }
    }

    #[test]
    fn only_outages_and_in_flight_keys_invite_a_retry() {
        assert!(ApiError::Transport("timeout".into()).rail().is_retryable());
        assert!(p(503, "rail_unavailable").rail().is_retryable());
        assert!(p(429, "rate_limited").rail().is_retryable());
        assert!(p(409, "idempotency_key_in_flight").rail().is_retryable());
        // Controls: a policy gate and a reused key reproduce on every retry.
        assert!(!p(409, "new_pair_daily_cap").rail().is_retryable());
        assert!(!p(409, "idempotency_key_reused").rail().is_retryable());
        assert!(!p(401, "unauthenticated").rail().is_retryable());
        // `refund_stuck`: no refund was made and the answer is kept under the key, so a retry
        // could only hear it again.
        assert!(matches!(
            p(409, "refund_stuck").rail(),
            RailError::Permanent { .. }
        ));
    }

    #[test]
    fn a_payer_side_refusal_is_a_decline_and_a_seller_side_one_is_permanent() {
        assert!(matches!(
            p(409, "payer_has_no_payment_method").rail(),
            RailError::Declined { reason } if reason == "payer_has_no_payment_method"
        ));
        assert!(matches!(
            p(409, "payee_not_connected").rail(),
            RailError::Permanent { .. }
        ));
    }

    #[test]
    fn a_non_problem_body_keeps_its_status() {
        let error = problem(StatusCode::BAD_GATEWAY, b"<html>bad gateway</html>");
        assert_eq!(error.status(), Some(502));
        assert_eq!(error.slug(), Some("http_502"));
        assert!(error.rail().is_retryable());
    }

    #[test]
    fn query_values_are_percent_encoded() {
        assert_eq!(encode("01J9ABC"), "01J9ABC");
        assert_eq!(encode("a b&c=d"), "a%20b%26c%3Dd");
        assert_eq!(encode("x+y@z"), "x%2By%40z");
    }
}
