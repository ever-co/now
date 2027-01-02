// SPDX-License-Identifier: Apache-2.0
//! [`EverPayRail`]: the payment contract over Ever Pay's public API.
//!
//! The mapping table lives in the crate documentation ([`crate`]); this file is its
//! implementation. Three properties hold on every path:
//!
//! 1. **No transaction is open across a network call.** The rail acquires its own connection for
//!    its own tables, and never holds one while it waits on Ever Pay.
//! 2. **Every `POST` is keyed by Ever Now's movement key**, so a worker retry is a replay at Ever Pay
//!    and a replay here (the `movement` row is looked up by the same key first).
//! 3. **Nothing says money moved unless Ever Pay says it did.** A hold is a commitment, not an
//!    authorization; a capture opens the flow that will take the money while the slot runs; a
//!    transfer on a direct pipe is a no-op that says so.

use std::sync::Arc;

use async_trait::async_trait;
use ever_now_core::{Currency, Money, PlatformEntity, Rail};
use ever_now_payments_api::AuthorizeRequest;
use ever_now_payments_api::{
    CaptureRequest, CheckoutRail, HostedSession, Inspected, InspectedStatus, Notification,
    NotificationAudience, NotificationError, OnboardPayee, OnboardingLink, PayeeReadiness,
    PayeeStanding, PaymentRail, PayoutRequest, PrepareHosted, PrepareIntent, PreparedIntent,
    RailCapture, RailError, RailHold, RailMode, RailPayout, RailRef, RailRefund, RailTransfer,
    RefundRequest, RefundStatus, ReleaseRequest, Secret, TransferRequest, VoidOutcome,
};
use serde_json::Value;
use sqlx::PgPool;
use sqlx::pool::PoolConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tracing::warn;
use ulid::Ulid;

use crate::client::{ApiError, EverPayClient, Flow, Pipe, Reservation};
use crate::config::{ConfigError, EverPayConfig};
use crate::mapping;
use crate::notify;
use crate::sale::SaleDirectory;
use crate::store::{self, MovementRow, Role};

/// The rail key stamped on every ledger entry and reference this rail produces.
pub const RAIL: &str = "ever-pay";

/// How long a refund waits for another refund of the same flow before it answers "retry".
const REFUND_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The decline a payer with no usable saved method gets: Ever Now shows them the save-card page.
const NO_METHOD: &str = "payer_has_no_payment_method";

/// The Ever Pay rail.
pub struct EverPayRail {
    rail: Rail,
    client: EverPayClient,
    config: EverPayConfig,
    pool: PgPool,
    sales: Arc<dyn SaleDirectory>,
}

impl std::fmt::Debug for EverPayRail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EverPayRail")
            .field("rail", &self.rail.as_str())
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

fn storage(error: impl std::fmt::Display) -> RailError {
    RailError::Retryable {
        message: format!("ever pay rail storage: {error}"),
    }
}

fn permanent(message: impl Into<String>) -> RailError {
    RailError::Permanent {
        message: message.into(),
    }
}

fn api(error: &ApiError) -> RailError {
    error.rail()
}

/// Whether Ever Pay's `flow` is the one `opening` opens: the sale's reference, its payer, and this
/// movement (`metadata.ever_now_movement`) — a flow with the same reference and payer but another
/// movement is another capture's, never adopted.
fn is_this_movements(flow: &Flow, opening: &store::OpeningRow) -> bool {
    let wanted = |field: &str| opening.request.get(field).and_then(Value::as_str);
    let (Some(reference), Some(payer)) = (wanted("reference"), wanted("payer")) else {
        return false;
    };
    flow.reference.as_deref() == Some(reference)
        && flow.payer.as_deref() == Some(payer)
        && flow
            .metadata
            .get("ever_now_movement")
            .and_then(Value::as_str)
            == Some(opening.idempotency_key.as_str())
}

/// What a retried opening goes on with.
enum Retry {
    /// The flow an earlier send opened, found by reference.
    Adopted(Box<Flow>, store::OpeningRow),
    /// Nothing found: this opening (re-decided, possibly under a new key) is sent.
    Send(store::OpeningRow),
}

/// Ever Pay's refusal of a second open flow for one account and `reference`: `409
/// flow_reference_in_use`, and only that — any other conflict is what it
/// says it is.
fn is_live_flow_conflict(error: &ApiError) -> bool {
    error.status() == Some(409) && error.slug() == Some("flow_reference_in_use")
}

/// One refund leg on its way to Ever Pay.
struct Leg<'a> {
    /// The refund's movement key.
    key: &'a str,
    flow_id: &'a str,
    charge: &'a str,
    minor: i64,
    /// The `Idempotency-Key` it goes under: `<movement>:<charge>`.
    provider_key: &'a str,
    exponent: u32,
    /// Whether money already moved under this refund's key.
    moved: bool,
    /// Whether this is a pending leg sent again: its first send's outcome is unknown.
    resent: bool,
}

impl Leg<'_> {
    /// The leg, for an operator's message.
    fn what(&self) -> String {
        format!(
            "its leg of {} minor on charge `{}`",
            self.minor, self.charge
        )
    }
}

/// What a refund knows once its key's recorded refunds are read.
struct Known {
    row: MovementRow,
    /// What this key's earlier attempts recorded as refunded.
    this_key: i64,
    /// What every refund of the flow recorded as taken back from captures.
    taken_before: i64,
    /// What every refund of the flow recorded as never taken.
    never_before: i64,
}

/// An age for an operator to read: seconds, minutes or hours.
fn age_text(age: time::Duration) -> String {
    let seconds = age.whole_seconds();
    if seconds < 120 {
        format!("{seconds} s")
    } else if seconds < 2 * 3600 {
        format!("{} min", seconds / 60)
    } else {
        format!("{} h", seconds / 3600)
    }
}

/// Folds one leg's answer into the refund's status: any failure fails it, any leg not yet
/// settled leaves it pending.
fn fold_status(status: &mut RefundStatus, refund: &crate::client::Refund) {
    match refund.status.as_str() {
        "succeeded" => {}
        "failed" => {
            *status = RefundStatus::Failed {
                reason: format!("refund {} failed at the provider", refund.id),
            };
        }
        _ => {
            if *status == RefundStatus::Settled {
                *status = RefundStatus::Pending;
            }
        }
    }
}

/// Whether a send last made `since_sent` ago may still be running at Ever Pay.
fn may_still_run(since_sent: Option<time::Duration>) -> bool {
    since_sent.is_some_and(|age| age <= mapping::IN_FLIGHT_WINDOW)
}

/// The `Idempotency-Key` of one connect session: the onboarding's key plus a part of this call's
/// own.
///
/// The onboarding's key is a pure function of what the seller asked for, which is right for the
/// payee it may create (asking twice must not make two payees). A connect session is different:
/// it expires within the hour, and Ever Pay replays the first answer to a key for 24 hours, so a
/// shared key would hand every later request that first, expired link. Two open sessions for one
/// payee are harmless (the one finished connects it), so each call asks for its own; a retry
/// inside one call reuses this key.
fn connect_key(onboarding_key: &str) -> String {
    format!("{onboarding_key}:connect:{}", Ulid::new())
}

/// The browser credential of a checkout a saved card pays: `saved:<brand>:<last4>`, which the
/// checkout page reads to say which card pays and to offer Pay without a card page.
fn saved_card_credential(card: &crate::client::PaymentMethod) -> String {
    format!(
        "saved:{}:{}",
        card.brand.as_deref().unwrap_or("card"),
        card.last4.as_deref().unwrap_or("")
    )
}

fn instant(text: Option<&str>) -> Option<OffsetDateTime> {
    text.and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok())
}

/// A flow's running total in minor units, in the flow's own currency (`exponent`).
///
/// An amount this rail cannot read is neither charged nor nothing: reading it as
/// either would report money that may not exist, or reverse money that does. It answers "retry",
/// so the call waits and parks loudly instead of guessing.
fn flow_minor(
    total: &crate::client::Accrued,
    exponent: u32,
    flow: &str,
    what: &str,
) -> Result<i64, RailError> {
    if let Some(minor) = total.minor {
        return Ok(minor);
    }
    mapping::minor_of(&total.amount, exponent).map_err(|error| RailError::Retryable {
        message: format!(
            "flow `{flow}` reports a {what} amount this rail cannot read ({}); asked again \
             rather than guessed",
            error.0
        ),
    })
}

fn minor_of(money: &crate::client::ApiMoney) -> Result<i64, RailError> {
    match money.minor {
        Some(minor) => Ok(minor),
        None => mapping::minor_of(&money.amount, 2).map_err(|e| permanent(e.0)),
    }
}

fn currency(code: &str) -> Result<Currency, RailError> {
    Currency::from_code(code).map_err(|e| permanent(e.to_string()))
}

impl EverPayRail {
    /// Builds the rail.
    ///
    /// # Errors
    /// [`ConfigError`] when the HTTP client cannot be built.
    pub fn new(
        config: EverPayConfig,
        pool: PgPool,
        sales: Arc<dyn SaleDirectory>,
    ) -> Result<Self, ConfigError> {
        let client = EverPayClient::new(&config.url, config.secret_key())
            .map_err(|error| ConfigError(error.to_string()))?;
        let rail = Rail::new(RAIL).map_err(|error| ConfigError(error.to_string()))?;
        Ok(Self {
            rail,
            client,
            config,
            pool,
            sales,
        })
    }

    /// The rail key.
    #[must_use]
    pub const fn rail_key(&self) -> &Rail {
        &self.rail
    }

    /// The API client, for the composition root's own reads (the meter) and for tests.
    #[must_use]
    pub const fn client(&self) -> &EverPayClient {
        &self.client
    }

    /// Test or live.
    #[must_use]
    pub const fn mode(&self) -> RailMode {
        self.config.mode
    }

    fn reference(&self, id: impl Into<String>) -> RailRef {
        RailRef::new(self.rail.clone(), id)
    }

    /// The id inside a reference — refusing a reference minted by another rail, which replayed
    /// here would otherwise name nothing or, worse, something else.
    fn own<'a>(&self, reference: &'a RailRef) -> Result<&'a str, RailError> {
        if reference.rail == self.rail {
            Ok(reference.id.as_str())
        } else {
            Err(permanent(format!(
                "a `{}` reference reached the `{RAIL}` rail",
                reference.rail.as_str()
            )))
        }
    }

    async fn conn(&self) -> Result<PoolConnection<sqlx::Postgres>, RailError> {
        self.pool.acquire().await.map_err(storage)
    }

    /// The account's payer at Ever Pay, if it has one: this rail's mapping first, then Ever Pay's
    /// own (`external_id` = the account), remembered for next time.
    async fn payer_for(&self, entity: &str, account: &str) -> Result<Option<String>, RailError> {
        {
            let mut conn = self.conn().await?;
            if let Some(row) = store::party(&mut conn, entity, Role::Payer, account)
                .await
                .map_err(storage)?
            {
                return Ok(Some(row.party_id));
            }
        }
        let Some(payer) = self
            .client
            .payer_by_external_id(account)
            .await
            .map_err(|e| api(&e))?
        else {
            return Ok(None);
        };
        let mut conn = self.conn().await?;
        store::remember_party(&mut conn, entity, Role::Payer, account, &payer.id)
            .await
            .map_err(storage)?;
        Ok(Some(payer.id))
    }

    /// The payee a sale by `account` is charged on: the payee its workspace routed it to when a
    /// route is set (spec 034 FR-029, on the direct pipe by FR-029a), else its own
    /// ([`Self::payee_for`]). Only a sale's flow asks this; onboarding always means the account's
    /// own payee.
    async fn charged_payee_for(
        &self,
        entity: &str,
        account: &str,
    ) -> Result<Option<String>, RailError> {
        {
            // Route first, then the account's own payee: `store::payee_position`, the one function
            // the routing tests pin (tests/payee_routing.rs).
            let mut conn = self.conn().await?;
            if let Some(party) = store::payee_position(&mut conn, entity, account)
                .await
                .map_err(storage)?
            {
                return Ok(Some(party));
            }
        }
        // Not mapped here yet: Ever Pay may know the account's own payee by its external id.
        self.payee_for(entity, account).await
    }

    /// The seller's payee at Ever Pay — found the same way; a seller who never connected through
    /// Ever Pay has none, and no flow can open to them.
    async fn payee_for(&self, entity: &str, account: &str) -> Result<Option<String>, RailError> {
        {
            let mut conn = self.conn().await?;
            if let Some(row) = store::party(&mut conn, entity, Role::Payee, account)
                .await
                .map_err(storage)?
            {
                return Ok(Some(row.party_id));
            }
        }
        let Some(payee) = self
            .client
            .payee_by_external_id(account)
            .await
            .map_err(|e| api(&e))?
        else {
            return Ok(None);
        };
        let mut conn = self.conn().await?;
        store::remember_party(&mut conn, entity, Role::Payee, account, &payee.id)
            .await
            .map_err(storage)?;
        Ok(Some(payee.id))
    }

    /// Verifies an existing authorization or saved-card session the payer's own interaction left,
    /// and returns the reservation to adopt, if it is one.
    async fn adopt(
        &self,
        reference: &RailRef,
        payer: &str,
        amount: Money,
    ) -> Result<Option<Reservation>, RailError> {
        let id = self.own(reference)?;
        if id.starts_with("rsv_") {
            let reservation = self.client.reservation(id).await.map_err(|e| api(&e))?;
            let held = minor_of(&reservation.amount)?;
            if reservation.payer != payer
                || reservation.status != "authorized"
                || held < amount.minor()
            {
                return Err(RailError::Declined {
                    reason: "reservation_not_usable".to_owned(),
                });
            }
            return Ok(Some(reservation));
        }
        if id.starts_with(store::SAVED_PREFIX) {
            // The row must be THIS payer's, confirmed by them, and the card must still be usable.
            let recorded = {
                let mut conn = self.conn().await?;
                store::session(&mut conn, id).await.map_err(storage)?
            }
            .ok_or_else(|| permanent(format!("`{id}` is not a checkout this rail recorded")))?;
            if recorded.kind != "save_method" || recorded.party_id != payer {
                return Err(permanent(format!("`{id}` is another payer's saved card")));
            }
            if recorded.voided
                || !recorded.completed
                || !self
                    .card_is_active(payer, recorded.payment.as_deref())
                    .await?
            {
                return Err(RailError::Declined {
                    reason: NO_METHOD.to_owned(),
                });
            }
            return Ok(None);
        }
        if id.starts_with("cs_") {
            // The session must be THIS payer's: a session id is a bearer token, and a completed one
            // belonging to someone else proves nothing about the payer being charged.
            let recorded = {
                let mut conn = self.conn().await?;
                store::session(&mut conn, id).await.map_err(storage)?
            }
            .ok_or_else(|| permanent(format!("`{id}` is not a session this rail opened")))?;
            if recorded.kind != "save_method" || recorded.party_id != payer {
                return Err(permanent(format!(
                    "session `{id}` saved another payer's card"
                )));
            }
            let session = self.client.session(id).await.map_err(|e| api(&e))?;
            if session.status != "complete" {
                return Err(RailError::Declined {
                    reason: NO_METHOD.to_owned(),
                });
            }
            return Ok(None);
        }
        Err(permanent(format!(
            "`{id}` is neither an Ever Pay reservation nor a saved-card session"
        )))
    }

    /// The Ever Pay sync of the flow paying for a slot — the live meter's only input — or `None`
    /// when no flow was opened for it.
    ///
    /// # Errors
    /// [`RailError`] per its contract.
    pub async fn slot_sync(&self, slot_id: &str) -> Result<Option<Value>, RailError> {
        let row = {
            let mut conn = self.conn().await?;
            store::flow_for_slot(&mut conn, slot_id)
                .await
                .map_err(storage)?
        };
        let Some(row) = row else {
            return Ok(None);
        };
        let flow = self.client.flow(&row.id).await.map_err(|e| api(&e))?;
        Ok(Some(flow.sync))
    }

    fn inspected(
        &self,
        reference: &RailRef,
        status: InspectedStatus,
        amount: Money,
        payer: Option<&str>,
        capture: Option<&str>,
        checkout: Option<&str>,
    ) -> Inspected {
        let mut metadata = std::collections::BTreeMap::new();
        if let Some(checkout) = checkout {
            metadata.insert("checkout_id".to_owned(), checkout.to_owned());
        }
        Inspected {
            reference: reference.clone(),
            status,
            amount,
            instrument: None,
            // Ever Pay does not expose a card identity, so linkage cannot be decided from this
            // rail: UNKNOWN, never "distinct".
            instrument_identity: None,
            // Nor what its own fraud screen saw.
            risk: None,
            payer: payer.map(|p| self.reference(p)),
            payer_contact: None,
            capture_reference: capture.map(|c| self.reference(c)),
            metadata,
            expires_at: None,
        }
    }

    /// The opening body for a sale's capture: the sale, the two parties, the hold or checkout it
    /// spends, priced at THIS moment — decided once and stored by the caller before it is sent.
    async fn decide_opening(
        &self,
        request: &CaptureRequest,
    ) -> Result<(String, serde_json::Value), RailError> {
        let entity = request.entity.as_str();
        let key = request.idempotency_key.as_str();
        let sale = self
            .sales
            .sale_for_capture(key)
            .await
            .map_err(|message| RailError::Retryable { message })?
            .ok_or_else(|| {
                permanent(
                    "this capture pays for no decided slot. On Ever Pay's direct pipe the money is \
                     taken on the seller's own account while the slot runs, so a capture needs its \
                     slot; the week/month lane captures at the bid, before the auction decides one \
                     (open question in the payments-ever-pay docs)",
                )
            })?;
        let total = sale.charged().map_err(|e| permanent(e.to_string()))?;
        if total != request.amount {
            return Err(permanent(format!(
                "capture of {} minor does not match slot `{}`'s charge of {} minor",
                request.amount.minor(),
                sale.slot_id,
                total.minor()
            )));
        }
        {
            let mut conn = self.conn().await?;
            if let Some(other) = store::flow_for_slot(&mut conn, &sale.slot_id)
                .await
                .map_err(storage)?
                && other.idempotency_key != key
            {
                return Err(permanent(format!(
                    "slot `{}` is already paid by flow `{}`; a slot is one flow",
                    sale.slot_id, other.id
                )));
            }
        }
        let account = request.payer.account.to_string();
        let buyer = self
            .payer_for(entity, &account)
            .await?
            .ok_or_else(|| RailError::Declined {
                reason: NO_METHOD.to_owned(),
            })?;
        let seller = self
            .charged_payee_for(entity, &sale.seller_account)
            .await?
            .ok_or_else(|| {
                permanent(format!(
                    "seller account `{}` has not connected a payment account through Ever Pay, \
                     and its workspace has not routed it to a payee",
                    sale.seller_account
                ))
            })?;
        let mut reservation: Option<String> = None;
        if let Some(hold) = request.hold.as_ref() {
            let id = self.own(hold)?;
            let mut conn = self.conn().await?;
            let row = store::movement(&mut conn, id)
                .await
                .map_err(storage)?
                .ok_or_else(|| permanent(format!("unknown hold `{id}`")))?;
            if row.status == "released" {
                return Err(permanent(format!("hold `{id}` was released")));
            }
            if let Some(flow) = store::flow_funded_by(&mut conn, id, key)
                .await
                .map_err(storage)?
            {
                return Err(permanent(format!(
                    "hold `{id}` already funded flow `{flow}`; a hold is spent once"
                )));
            }
            if row.payer_party != buyer {
                return Err(permanent(format!(
                    "hold `{id}` is another payer's commitment"
                )));
            }
            reservation = row.reservation;
        }
        if let Some(existing) = request.existing.as_ref()
            && let Some(adopted) = self.adopt(existing, &buyer, request.amount).await?
        {
            reservation = Some(adopted.id);
        }
        let body = mapping::flow_request(
            &sale,
            &buyer,
            &seller,
            OffsetDateTime::now_utc(),
            reservation.as_deref(),
            key,
        )
        .map_err(|u| permanent(u.0))?;
        Ok((sale.slot_id, body))
    }

    /// Opens the stored request's flow — or adopts the flow an earlier attempt opened.
    ///
    /// On a RETRY the flow is first looked for by the sale's own reference (and payer and
    /// movement): whatever an earlier attempt did at Ever Pay — an answer lost, a key past its
    /// replay window — is adopted, never opened twice. When nothing is there, no earlier attempt
    /// opened a flow, so the sale is priced AGAIN now — a running slot over the time now left — and
    /// the new body is stored before it is sent (review: a retry minutes later must not open a flow
    /// at the rate decided minutes earlier). See [`mapping::retry_key`] for the key it goes under:
    /// a new one only once nothing sent under the current one can still be running, measured from
    /// the LAST send that may have run ([`store::set_last_sent`]).
    async fn open_or_adopt(
        &self,
        request: &CaptureRequest,
        mut opening: store::OpeningRow,
        fresh: bool,
    ) -> Result<(Flow, store::OpeningRow), RailError> {
        if let Some(id) = opening.flow_id.as_deref() {
            let flow = self.client.flow(id).await.map_err(|e| api(&e))?;
            return Ok((flow, opening));
        }
        if !fresh {
            match self.prepare_retry(request, opening).await? {
                Retry::Adopted(flow, opening) => return Ok((*flow, opening)),
                Retry::Send(next) => opening = next,
            }
        }
        // Recorded BEFORE the request goes out: a send whose answer is lost (a timeout, a crash)
        // may still be running at Ever Pay, and the window for a new key starts from it.
        let previously_sent = opening.last_sent_at;
        let mine = {
            let mut conn = self.conn().await?;
            store::mark_sent(&mut conn, &opening.idempotency_key)
                .await
                .map_err(storage)?
        };
        match self
            .client
            .open_flow(&opening.request, &opening.pay_key())
            .await
        {
            Ok(flow) => Ok((flow, opening)),
            Err(error) if error.slug() == Some("idempotency_key_reused") => {
                // Refused before it ran (Ever Pay compares the body with the key first), so this
                // send cannot be running: the window keeps counting from the one before it — put
                // back only if no other send was recorded since (compare-and-set).
                if let Some(mine) = mine {
                    let mut conn = self.conn().await?;
                    store::restore_last_sent(
                        &mut conn,
                        &opening.idempotency_key,
                        mine,
                        previously_sent,
                    )
                    .await
                    .map_err(storage)?;
                }
                if let Some(flow) = self.flow_by_reference(&opening).await? {
                    return Ok((flow, opening));
                }
                // The key holds another body at Ever Pay — one still running, or one refused — and
                // no flow: asked again later, under a new key once nothing under this one can run.
                Err(RailError::Retryable {
                    message: format!(
                        "an earlier opening under `{}` is still running at Ever Pay or was refused; \
                         retried under a new key once it cannot be running",
                        opening.pay_key()
                    ),
                })
            }
            // Ever Pay refuses a second open flow for one account and reference (`409
            // flow_reference_in_use`, naming it): the flow an earlier send opened under another
            // key exists after all. It is adopted when it is THIS movement's, never a second.
            Err(error) if is_live_flow_conflict(&error) => {
                if let Some(existing) = error.conflicting_flow() {
                    let flow = self.client.flow(existing).await.map_err(|e| api(&e))?;
                    if is_this_movements(&flow, &opening) {
                        return Ok((flow, opening));
                    }
                    return Err(permanent(format!(
                        "slot `{}` already has open flow `{existing}` from another movement; a slot \
                         is one flow",
                        opening.slot_id
                    )));
                }
                // Named no flow: looked up by the sale's reference, else asked again.
                if let Some(flow) = self.flow_by_reference(&opening).await? {
                    return Ok((flow, opening));
                }
                Err(RailError::Retryable {
                    message: format!(
                        "ever pay holds an open flow for this sale's reference that this movement \
                         did not open ({error}); asked again rather than opening a second"
                    ),
                })
            }
            // A 2xx this client could not read: the flow may well exist. Asked again — the next
            // attempt finds it by reference — never given up while it may hold an authorization.
            Err(error @ ApiError::Decode(_)) => Err(RailError::Retryable {
                message: format!(
                    "{error} — the flow may have been opened; it is looked up by reference on retry"
                ),
            }),
            Err(error) => Err(api(&error)),
        }
    }

    /// A RETRY of an opening that recorded no flow: adopts the flow an earlier send opened, or
    /// prices the sale again and decides the key the next send goes under (see
    /// [`Self::open_or_adopt`]).
    async fn prepare_retry(
        &self,
        request: &CaptureRequest,
        mut opening: store::OpeningRow,
    ) -> Result<Retry, RailError> {
        if let Some(flow) = self.flow_by_reference(&opening).await? {
            return Ok(Retry::Adopted(Box::new(flow), opening));
        }
        // By the database's clock, which stamped the send.
        let since_sent = opening.since_sent;
        // An earlier send may still be running: nothing here is final until it cannot be.
        // A sale that can no longer be priced (its slot over, its parties
        // gone) is a retry while that send may yet open the flow, and permanent only after the
        // window — by when the lookup above has had its last chance to find the flow.
        let body = match self.decide_opening(request).await {
            Ok((_, body)) => body,
            Err(RailError::Permanent { message }) if may_still_run(since_sent) => {
                return Err(RailError::Retryable {
                    message: format!(
                        "{message} — but an earlier opening may still be running at Ever Pay, \
                         so this is asked again before it is given up"
                    ),
                });
            }
            Err(error) => return Err(error),
        };
        let new_key = match mapping::retry_key(since_sent, body != opening.request) {
            mapping::RetryKey::Same => None,
            mapping::RetryKey::SameNewBody => Some(false),
            mapping::RetryKey::New => Some(true),
        };
        if let Some(new_key) = new_key {
            let mut conn = self.conn().await?;
            opening = store::redecide_opening(&mut conn, &opening.idempotency_key, &body, new_key)
                .await
                .map_err(storage)?;
        }
        Ok(Retry::Send(opening))
    }

    /// Sends one refund leg, marked pending BEFORE it goes out.
    ///
    /// - Refunded: recorded, and the mark removed, together.
    /// - Outcome unknown (unreachable, 5xx, `refund_in_progress`, `refund_pending`, or a 2xx this
    ///   client cannot read): the mark stays, and the retry sends exactly
    ///   this leg again under the same key, which Ever Pay answers with the refund it made.
    /// - Refused for good: it moved nothing; the mark is removed, and the claim given back when
    ///   nothing moved under this key.
    /// - A RESENT leg (its first send's outcome unknown) keeps its mark on any refusal but a
    ///   payer-side decline or `refund_stuck`: Ever Pay checks the key's
    ///   credentials before it replays, and a proxy can answer a 4xx without reaching Ever Pay, so
    ///   a `401` there says nothing about what the first send did.
    /// - Refused for good, or answered `failed`, AFTER money moved under this key (an earlier leg,
    ///   in this attempt or a previous one): `Retryable`, never `Permanent`, `Declined` or a whole
    ///   `RefundFailed` — see [`Self::parked_part_way`].
    async fn send_leg(&self, leg: &Leg<'_>) -> Result<crate::client::Refund, RailError> {
        {
            let mut conn = self.conn().await?;
            store::mark_leg_pending(
                &mut conn,
                leg.key,
                leg.charge,
                leg.flow_id,
                leg.minor,
                leg.provider_key,
            )
            .await
            .map_err(storage)?;
        }
        match self
            .client
            .refund_charge(
                leg.charge,
                &mapping::decimal(leg.minor, leg.exponent),
                leg.provider_key,
            )
            .await
        {
            // A refund Ever Pay answers `failed` moved nothing: after money moved under this key
            // that is a refund refused part way, never a `RefundFailed` of the whole amount.
            Ok(refund) if refund.status == "failed" && leg.moved => {
                self.clear_mark(leg).await?;
                let failure = permanent(format!(
                    "Ever Pay answered refund `{}` as failed",
                    refund.id
                ));
                Err(self.parked_part_way(leg.key, &leg.what(), &failure).await)
            }
            Ok(refund) => {
                let mut conn = self.conn().await?;
                store::settle_leg(
                    &mut conn,
                    leg.key,
                    leg.charge,
                    leg.flow_id,
                    &refund.id,
                    leg.minor,
                )
                .await
                .map_err(storage)?;
                Ok(refund)
            }
            Err(error @ ApiError::Decode(_)) => Err(RailError::Retryable {
                message: format!(
                    "{error} — the refund may have been made; asked again under the same key"
                ),
            }),
            Err(error) => {
                let failure = api(&error);
                if failure.is_retryable() {
                    return Err(failure);
                }
                let says_nothing_moved = matches!(failure, RailError::Declined { .. })
                    || error.slug() == Some("refund_stuck");
                if leg.resent && !says_nothing_moved {
                    return Err(RailError::Retryable {
                        message: format!(
                            "refund `{}`: {} went out before with its outcome unknown; sending it \
                             again was answered {failure}, which does not say what the first send \
                             did, so the mark stays and the same key is asked again",
                            leg.key,
                            leg.what()
                        ),
                    });
                }
                self.clear_mark(leg).await?;
                if leg.moved {
                    return Err(self.parked_part_way(leg.key, &leg.what(), &failure).await);
                }
                self.release_claim(leg.key).await?;
                Err(failure)
            }
        }
    }

    /// Removes a leg's pending mark: its answer is known, and it moved nothing.
    async fn clear_mark(&self, leg: &Leg<'_>) -> Result<(), RailError> {
        let mut conn = self.conn().await?;
        store::clear_pending_leg(&mut conn, leg.key, leg.charge)
            .await
            .map_err(storage)
    }

    /// A refund that cannot go on after money already moved under its key:
    /// answered `Retryable`, so the worker parks the job at its
    /// retry cap for an operator.
    ///
    /// `Permanent` (or `Declined`, or a whole `RefundFailed`) would make the worker record the call
    /// as failed and reverse the whole optimistic refund entry, booking the buyer as refunded
    /// nothing while money went back. The claim and the recorded legs stay as they are. A refused
    /// leg's mark is already removed (its answer is known: it moved nothing), so each retry plans
    /// only the unrefunded rest, which Ever Pay answers from what it kept under the leg's key. The
    /// message — on the rail call and, at the cap, on the parked job — names the key, what moved
    /// and from which charges, and what could not go on. The ledger adjustment for a partial
    /// refund is BQ-81.
    async fn parked_part_way(&self, key: &str, refused: &str, failure: &RailError) -> RailError {
        let returned = match self.conn().await {
            Ok(mut conn) => store::refunds_of(&mut conn, key).await.unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        let legs: Vec<&(String, Option<String>, i64)> = returned
            .iter()
            .filter(|(_, refund, _)| refund.is_some())
            .collect();
        let moved: i64 = legs.iter().map(|(_, _, amount)| amount).sum();
        let charges = legs
            .iter()
            .map(|(charge, _, amount)| format!("{amount} minor from `{charge}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let message = format!(
            "refund `{key}` moved {moved} minor already ({charges}), then {refused} ended without \
             a retry ({failure}); it is retried to the cap and parked for an operator, never \
             reversed, because money moved"
        );
        warn!(refund = key, moved_minor = moved, "{message}");
        RailError::Retryable { message }
    }

    /// This refund's legs that went out before with their outcome unknown, sent again EXACTLY as
    /// they went (same charge, amount and key) — never re-planned. Answers whether a resent leg
    /// came back `failed` with nothing moved before it: the refund then failed as a whole.
    ///
    /// None is sent again once it is older than Ever Pay's 24 h replay window:
    /// past it the same key may make the refund a second time, or be refused as exceeding
    /// what is left — which would read as "nothing moved", give the claim back and reverse the
    /// entry. The refund waits, its mark kept, and parks at the cap for an operator to reconcile.
    async fn resend_pending_legs(
        &self,
        key: &str,
        flow_id: &str,
        exponent: u32,
        status: &mut RefundStatus,
    ) -> Result<bool, RailError> {
        let (pending, recorded) = {
            let mut conn = self.conn().await?;
            let pending = store::pending_legs_of(&mut conn, key)
                .await
                .map_err(storage)?;
            let recorded = store::refunds_of(&mut conn, key)
                .await
                .map_err(storage)?
                .len();
            (pending, recorded)
        };
        if let Some(stale) = pending
            .iter()
            .find(|leg| leg.age > mapping::REPLAY_WINDOW_GUARD)
        {
            let message = format!(
                "refund `{key}`: its leg of {} minor on charge `{}` went out {} ago with its \
                 outcome unknown, older than Ever Pay's 24 h replay window; reconcile against the \
                 charge's refunds. It is not sent again, and parks at the retry cap for an operator",
                stale.minor,
                stale.charge,
                age_text(stale.age)
            );
            warn!(refund = key, charge = stale.charge, "{message}");
            return Err(RailError::Retryable { message });
        }
        let mut moved = recorded > 0;
        for leg in &pending {
            let refund = self
                .send_leg(&Leg {
                    key,
                    flow_id,
                    charge: &leg.charge,
                    minor: leg.minor,
                    provider_key: &leg.provider_key,
                    exponent,
                    moved,
                    resent: true,
                })
                .await?;
            fold_status(status, &refund);
            if refund.status == "failed" {
                return Ok(true);
            }
            moved = true;
        }
        Ok(false)
    }

    /// The refund once this key's recorded refunds are known: the claim, the close, the final
    /// capture, the plan, the legs and the never-taken part. [`PaymentRail::refund`] turns its
    /// non-retryable answers into a park when money already moved under the key.
    #[allow(
        clippy::too_many_lines,
        reason = "the claim, the close, the final capture, the legs and the never-taken part: one refund, read top to bottom"
    )]
    async fn refund_rest(
        &self,
        serialized: sqlx::Transaction<'static, sqlx::Postgres>,
        request: &RefundRequest,
        flow_id: &str,
        mut status: RefundStatus,
        known: Known,
    ) -> Result<RailRefund, RailError> {
        let key = request.idempotency_key.as_str();
        let exponent = request.amount.currency().exponent();
        let Known {
            row,
            this_key,
            taken_before,
            never_before,
        } = known;
        if row.kind != "flow" {
            return Err(permanent(format!("`{flow_id}` is not a capture")));
        }
        let wanted = request.amount.minor();
        // The claim, under a row lock on the flow: two refunds under different keys are decided
        // one after the other, never both against the same headroom.
        let others = {
            let mut conn = self.conn().await?;
            match store::claim_refund(&mut conn, flow_id, key, wanted, row.amount_minor)
                .await
                .map_err(storage)?
            {
                store::RefundClaim::Held { others } => others,
                store::RefundClaim::Exceeds { claimed } => {
                    return Err(permanent(format!(
                        "a refund of {wanted} minor on `{flow_id}` would exceed what the sale \
                         charged ({} minor): {claimed} minor is refunded already",
                        row.amount_minor
                    )));
                }
            }
        };
        // Refunds recorded before claims existed count too: the larger of the two totals holds.
        let others = others.max(taken_before + never_before - this_key);
        if others + wanted > row.amount_minor {
            // Given back only when nothing moved under this key yet: a key whose
            // earlier attempt already refunded part keeps its claim on that part.
            if this_key == 0 {
                self.release_claim(key).await?;
            }
            return Err(permanent(format!(
                "a refund of {wanted} minor on `{flow_id}` would exceed what the sale charged \
                 ({} minor): {others} minor is refunded already",
                row.amount_minor
            )));
        }
        // Whether THIS refund returns the rest of the sale: what is RECORDED as refunded, plus this
        // refund. Another refund's claim is not money returned — counting
        // it would read a partial refund as the last one, close the flow and book the rest as
        // never taken while the claimed part stayed booked as captured.
        let completes = (taken_before + never_before - this_key) + wanted >= row.amount_minor;
        let flow = self.client.flow(flow_id).await.map_err(|e| api(&e))?;
        let closed = if flow.status == "closed" {
            true
        } else if completes {
            self.client
                .close_flow(flow_id, &format!("{key}:close"))
                .await
                .map_err(|e| api(&e))?;
            true
        } else {
            false
        };
        if closed {
            if self.capture_pending(flow_id, flow.payer.as_deref()).await? {
                return Err(RailError::Retryable {
                    message: format!(
                        "flow `{flow_id}` is closed and its final capture has not landed yet"
                    ),
                });
            }
            let mut conn = self.conn().await?;
            store::set_status(&mut conn, flow_id, "closed")
                .await
                .map_err(storage)?;
        }
        let charges = self
            .client
            .flow_charges(flow_id)
            .await
            .map_err(|e| api(&e))?;
        let mut captures = Vec::new();
        let mut captured_total = 0_i64;
        {
            let mut conn = self.conn().await?;
            for charge in charges.iter().filter(|c| {
                matches!(c.kind.as_str(), "capture" | "charge") && c.status == "succeeded"
            }) {
                let amount = minor_of(&charge.amount)?;
                captured_total += amount;
                let refunded = store::refunded_minor(&mut conn, &charge.id)
                    .await
                    .map_err(storage)?;
                captures.push((charge.id.clone(), amount - refunded));
            }
        }
        // A PARTIAL refund of a closed flow that took nothing is refused:
        // there is no ledger adjustment yet for "part returned, the rest never taken", and a later
        // decline would then either reverse the whole sale on top of the part, or leave the rest
        // booked as captured. A refund that completes the sale's refunds is a cancellation.
        if closed && captured_total == 0 && !completes {
            if this_key == 0 {
                self.release_claim(key).await?;
            }
            return Err(permanent(format!(
                "a partial refund of {wanted} minor on `{flow_id}` is refused: the flow took \
                 nothing, so only the whole sale ({} minor) can be returned until a ledger \
                 adjustment for the remainder exists",
                row.amount_minor
            )));
        }
        // Money the card never gave: only on a flow that is over, and only what the sale charged
        // beyond what was captured, less what earlier refunds already returned that way.
        let never_available =
            mapping::never_taken(closed, row.amount_minor, captured_total, never_before);
        let (legs, uncovered) = mapping::refund_plan(&captures, wanted - this_key);
        if uncovered > never_available {
            // Refused for good: the claim is given back so it blocks no later refund — unless an
            // earlier attempt under this key already moved money.
            if this_key == 0 {
                self.release_claim(key).await?;
            }
            return Err(permanent(format!(
                "a refund of {wanted} minor on `{flow_id}` exceeds what its captures hold and what \
                 was never taken ({uncovered} minor uncovered)"
            )));
        }
        let mut moved = this_key > 0;
        let mut failed_whole = false;
        for leg in legs {
            let provider_key = format!("{key}:{}", leg.charge);
            let refund = self
                .send_leg(&Leg {
                    key,
                    flow_id,
                    charge: &leg.charge,
                    minor: leg.minor,
                    provider_key: &provider_key,
                    exponent,
                    moved,
                    resent: false,
                })
                .await?;
            fold_status(&mut status, &refund);
            if refund.status == "failed" {
                // Nothing moved under this key before it (`send_leg` parks the refund otherwise):
                // the refund failed as a whole, and no further leg is sent.
                failed_whole = true;
                break;
            }
            moved = true;
        }
        if uncovered > 0 && !failed_whole {
            let mut conn = self.conn().await?;
            store::record_refund(&mut conn, key, "", flow_id, None, uncovered)
                .await
                .map_err(storage)?;
        }
        serialized.commit().await.map_err(storage)?;
        Ok(RailRefund {
            reference: self.reference(format!("rf:{key}")),
            amount: request.amount,
            status,
        })
    }

    /// Gives back a refund's claim on its flow (the refund was refused for good).
    async fn release_claim(&self, key: &str) -> Result<(), RailError> {
        let mut conn = self.conn().await?;
        store::release_refund_claim(&mut conn, key)
            .await
            .map_err(storage)
    }

    /// The flow Ever Pay holds under the opening's reference, for the opening's payer.
    async fn flow_by_reference(
        &self,
        opening: &store::OpeningRow,
    ) -> Result<Option<Flow>, RailError> {
        let Some(reference) = opening.request.get("reference").and_then(Value::as_str) else {
            return Ok(None);
        };
        let flows = self
            .client
            .flows_by_reference(reference)
            .await
            .map_err(|e| api(&e))?;
        Ok(flows
            .into_iter()
            .find(|flow| is_this_movements(flow, opening)))
    }

    /// Whether a flow still holds an authorization its final capture has not consumed: Ever Pay
    /// closes a flow and THEN captures (its worker retries a transient failure under the same
    /// key), so until the reservation is captured or released, the money is not yet decided.
    async fn capture_pending(&self, flow: &str, payer: Option<&str>) -> Result<bool, RailError> {
        let Some(payer) = payer else {
            return Ok(false);
        };
        let reservations = self
            .client
            .payer_reservations(payer)
            .await
            .map_err(|e| api(&e))?;
        Ok(reservations
            .iter()
            .any(|r| r.flow.as_deref() == Some(flow) && r.status == "authorized"))
    }

    /// A flow in the contract's six words, with whether it took any money.
    ///
    /// - A flow paused by a refused charge, or CLOSED with nothing charged and a failed
    ///   authorization or capture among its charges, is a decline — however late it is read: Pay
    ///   may close the flow (at `ends_at`, or after a final capture that failed) before the
    ///   delivery about the refusal is handled.
    /// - A flow whose final capture is still being decided (its authorization not yet captured or
    ///   released) is `Processing`: neither a decline nor a cancellation, yet.
    /// - A flow closed with nothing charged and nothing refused is a cancellation (closed at zero).
    /// - A flow this rail REFUNDED is never a decline, whatever its charges say: a
    ///   full refund of a paused flow closes it at zero, and its refused authorization would
    ///   otherwise read as a decline — and the late `charge.failed` reverse the sale a second time
    ///   on top of the refund. It reads cancelled: nothing taken, and what was owed returned.
    /// - One that charged anything is never a decline: the buyer paid that part.
    ///
    /// An amount this rail cannot read is an error to retry, never a guess.
    async fn flow_state(
        &self,
        flow: &Flow,
        exponent: u32,
        sale_minor: i64,
    ) -> Result<(InspectedStatus, bool), RailError> {
        let took = flow_minor(&flow.charged, exponent, &flow.id, "charged")? > 0;
        let paused_refused = mapping::declined(flow);
        if !(paused_refused || flow.status == "closed") {
            return Ok((InspectedStatus::Held, took));
        }
        if took {
            let status = if paused_refused {
                InspectedStatus::Failed {
                    reason: "charge_failed".to_owned(),
                }
            } else {
                InspectedStatus::Captured
            };
            return Ok((status, true));
        }
        if self
            .capture_pending(&flow.id, flow.payer.as_deref())
            .await?
        {
            return Ok((InspectedStatus::Processing, false));
        }
        // Refunded IN FULL by this rail: cancelled, not declined. Only recorded refunds count —
        // never a claim, which is a refund that may yet be refused — and
        // only the whole sale: a partial refund of a flow that took nothing is refused at the
        // refund (until a ledger adjustment exists), so a decline here still reverses the sale.
        let refunded = {
            let mut conn = self.conn().await?;
            store::refunded_total(&mut conn, &flow.id)
                .await
                .map_err(storage)?
        };
        if refunded >= sale_minor {
            return Ok((InspectedStatus::Cancelled, false));
        }
        let attempts = self
            .client
            .flow_charges(&flow.id)
            .await
            .map_err(|e| api(&e))?;
        let refused = attempts.iter().any(|c| {
            matches!(c.kind.as_str(), "authorize" | "capture" | "charge") && c.status == "failed"
        });
        if paused_refused || refused {
            return Ok((
                InspectedStatus::Failed {
                    reason: mapping::decline_code(&attempts),
                },
                false,
            ));
        }
        Ok((InspectedStatus::Cancelled, false))
    }
}

#[async_trait]
impl PaymentRail for EverPayRail {
    fn rail(&self) -> &Rail {
        &self.rail
    }

    /// `Hold` — a bid's commitment. See the crate docs for why it is not an authorization.
    async fn authorize(&self, request: AuthorizeRequest) -> Result<RailHold, RailError> {
        let entity = request.entity.as_str();
        let key = request.idempotency_key.as_str();
        {
            let mut conn = self.conn().await?;
            if let Some(row) = store::movement_by_key(&mut conn, key)
                .await
                .map_err(storage)?
            {
                return Ok(RailHold {
                    reference: self.reference(row.id),
                    amount: request.amount,
                    expires_at: None,
                    instrument: None,
                    payer_contact: None,
                });
            }
        }
        let account = request.payer.account.to_string();
        let payer = self
            .payer_for(entity, &account)
            .await?
            .ok_or_else(|| RailError::Declined {
                reason: NO_METHOD.to_owned(),
            })?;
        let reservation = match request.existing_hold.as_ref() {
            Some(existing) => self.adopt(existing, &payer, request.amount).await?,
            None => None,
        };
        if reservation.is_none() {
            let methods = self
                .client
                .payment_methods(&payer)
                .await
                .map_err(|e| api(&e))?;
            if !methods.iter().any(|m| m.status == "active") {
                return Err(RailError::Declined {
                    reason: NO_METHOD.to_owned(),
                });
            }
        }
        let expires_at = reservation
            .as_ref()
            .and_then(|r| instant(r.expires_at.as_deref()));
        if let (Some(until), Some(lapses)) = (request.hold_until, expires_at)
            && lapses < until
        {
            return Err(permanent(
                "the adopted reservation lapses before the hold must last",
            ));
        }
        let row = MovementRow {
            id: format!("hold_{}", Ulid::new()),
            kind: "hold".to_owned(),
            entity: entity.to_owned(),
            idempotency_key: key.to_owned(),
            payer_account: account,
            payer_party: payer,
            payee_party: reservation.as_ref().map(|r| r.payee.clone()),
            amount_minor: request.amount.minor(),
            currency: request.amount.currency().code().to_owned(),
            reservation: reservation.map(|r| r.id),
            slot_id: None,
            hold_id: None,
            status: "held".to_owned(),
        };
        let mut conn = self.conn().await?;
        let row = store::insert_movement(&mut conn, &row)
            .await
            .map_err(storage)?;
        Ok(RailHold {
            reference: self.reference(row.id),
            amount: request.amount,
            expires_at,
            instrument: None,
            payer_contact: None,
        })
    }

    /// `Capture` — the sale: opens the Ever Pay flow that takes the money while the slot runs.
    ///
    /// The answer is a COMMITMENT, not money taken: Ever Pay authorizes the slot's block on the
    /// seller's account when the slot starts and captures what accrued when it ends. A decline then
    /// arrives as `charge.failed`, which the worker resolves by reversing this capture's entries
    /// and voiding the block ([`ever_now_payments_api::RailEventKind::CaptureFailed`]); the sale's
    /// transfer waits for the capture to land ([`PaymentRail::transfer`]).
    ///
    /// The opening body is decided ONCE and stored before it is sent, so every retry resends it
    /// byte for byte under the same key; a lost answer is recovered by the flow's own reference.
    async fn capture(&self, request: CaptureRequest) -> Result<RailCapture, RailError> {
        let entity = request.entity.as_str();
        let key = request.idempotency_key.as_str();
        let decided = {
            let mut conn = self.conn().await?;
            if let Some(row) = store::movement_by_key(&mut conn, key)
                .await
                .map_err(storage)?
                && row.kind == "flow"
            {
                return Ok(RailCapture {
                    reference: self.reference(row.id),
                    amount: request.amount,
                    instrument: None,
                    payer_contact: None,
                });
            }
            store::opening(&mut conn, key).await.map_err(storage)?
        };
        let (opening, fresh) = if let Some(opening) = decided {
            (opening, false)
        } else {
            let (slot_id, body) = self.decide_opening(&request).await?;
            let mut conn = self.conn().await?;
            let opening = store::decide_opening(&mut conn, key, &slot_id, &body)
                .await
                .map_err(storage)?;
            (opening, true)
        };
        let (flow, opening) = self.open_or_adopt(&request, opening, fresh).await?;
        if mapping::declined(&flow) {
            let code = match self.client.flow_charges(&flow.id).await {
                Ok(charges) => mapping::decline_code(&charges),
                Err(_) => "charge_failed".to_owned(),
            };
            // A refused flow is closed at zero so it never lingers, paused, on the seller's books.
            if let Err(error) = self
                .client
                .close_flow(&flow.id, &format!("{key}:declined"))
                .await
            {
                warn!(flow = flow.id, %error, "could not close a declined flow");
            }
            return Err(RailError::Declined { reason: code });
        }
        let text = |path: &[&str]| -> Option<String> {
            let mut at = &opening.request;
            for step in path {
                at = at.get(step)?;
            }
            at.as_str().map(str::to_owned)
        };
        let row = MovementRow {
            id: flow.id.clone(),
            kind: "flow".to_owned(),
            entity: entity.to_owned(),
            idempotency_key: key.to_owned(),
            payer_account: request.payer.account.to_string(),
            payer_party: text(&["payer"]).unwrap_or_default(),
            payee_party: text(&["payee"]),
            amount_minor: request.amount.minor(),
            currency: request.amount.currency().code().to_owned(),
            reservation: text(&["funding", "reservation"]),
            slot_id: Some(opening.slot_id.clone()),
            hold_id: request.hold.as_ref().map(|hold| hold.id.clone()),
            status: "open".to_owned(),
        };
        let mut conn = self.conn().await?;
        store::opened(&mut conn, key, &flow.id)
            .await
            .map_err(storage)?;
        let row = store::insert_movement(&mut conn, &row)
            .await
            .map_err(storage)?;
        if let Some(hold) = row.hold_id.as_deref() {
            store::set_status(&mut conn, hold, "captured")
                .await
                .map_err(storage)?;
        }
        Ok(RailCapture {
            reference: self.reference(row.id),
            amount: request.amount,
            instrument: None,
            payer_contact: None,
        })
    }

    /// `ReleaseHold` — the commitment ends; an adopted reservation is released at Ever Pay.
    async fn release(&self, request: ReleaseRequest) -> Result<(), RailError> {
        let id = self.own(&request.hold)?;
        let row = {
            let mut conn = self.conn().await?;
            store::movement(&mut conn, id).await.map_err(storage)?
        }
        .ok_or_else(|| permanent(format!("unknown hold `{id}`")))?;
        match row.status.as_str() {
            "released" | "closed" => return Ok(()),
            "captured" => return Err(permanent(format!("hold `{id}` was already captured"))),
            _ => {}
        }
        if row.kind == "flow" {
            // Released before it ran: closed at zero, the block's authorization (if any) released.
            self.client
                .close_flow(id, request.idempotency_key.as_str())
                .await
                .map_err(|e| api(&e))?;
        } else if let Some(reservation) = row.reservation.as_deref() {
            match self
                .client
                .release_reservation(reservation, request.idempotency_key.as_str())
                .await
            {
                Ok(_) => {}
                // Still being answered under this key: not released yet, so ask again later.
                Err(error) if error.slug() == Some("idempotency_key_in_flight") => {
                    return Err(api(&error));
                }
                // Already released or captured at Ever Pay: nothing left to give back.
                Err(error) if error.status() == Some(409) => {}
                Err(error) => return Err(api(&error)),
            }
        }
        let mut conn = self.conn().await?;
        store::set_status(
            &mut conn,
            id,
            if row.kind == "flow" {
                "closed"
            } else {
                "released"
            },
        )
        .await
        .map_err(storage)
    }

    /// `Refund` — of a flow's captures, newest first.
    ///
    /// A refund that completes the sale's refunds closes a flow still running (a cancelled slot)
    /// and then waits for Ever Pay's FINAL capture, which its worker makes after the close: until
    /// the flow's authorization is captured or released, what was "never taken" is not known, and
    /// the call answers retry. The part no capture covers is returned only up to what the sale
    /// charged less what was captured, and every refund of the flow, under any key, counts toward
    /// one total that may never exceed what the sale charged.
    async fn refund(&self, request: RefundRequest) -> Result<RailRefund, RailError> {
        let flow_id = self.own(&request.capture)?;
        let key = request.idempotency_key.as_str();
        // One refund of a flow at a time, end to end: the claim alone left two refunds
        // that both fit planning against the same charge at once from a stale `refunded_minor`,
        // so Ever Pay refused one valid refund for good, or two were booked while money moved
        // once. Held until this function returns; everything below reads totals AFTER it.
        let serialized = store::lock_flow_refunds(&self.pool, flow_id, REFUND_LOCK_WAIT)
            .await
            .map_err(|error| RailError::Retryable {
                message: format!("another refund of `{flow_id}` is still running: {error}"),
            })?;
        let exponent = request.amount.currency().exponent();
        let mut status = RefundStatus::Settled;
        // A leg that went out and whose outcome is unknown is never
        // re-planned. ANOTHER refund's such leg makes this one wait (planning now would count that
        // money as still refundable) — named, with its age, for the operator;
        // THIS refund's are sent again exactly as they went — same charge, amount and key —
        // before anything else is planned.
        {
            let mut conn = self.conn().await?;
            if let Some(other) = store::other_pending_on_flow(&mut conn, flow_id, key)
                .await
                .map_err(storage)?
            {
                return Err(RailError::Retryable {
                    message: format!(
                        "a refund of `{flow_id}` under another key, `{}`, has its leg on charge \
                         `{}` undecided at Ever Pay for {}; this one waits for it",
                        other.key,
                        other.charge,
                        age_text(other.age)
                    ),
                });
            }
        }
        if self
            .resend_pending_legs(key, flow_id, exponent, &mut status)
            .await?
        {
            // A resent leg came back `failed` with nothing moved before it: the refund failed as a
            // whole.
            serialized.commit().await.map_err(storage)?;
            return Ok(RailRefund {
                reference: self.reference(format!("rf:{key}")),
                amount: request.amount,
                status,
            });
        }
        let known = {
            let mut conn = self.conn().await?;
            let row = store::movement(&mut conn, flow_id)
                .await
                .map_err(storage)?
                .ok_or_else(|| permanent(format!("unknown capture `{flow_id}`")))?;
            let this_key: i64 = store::refunds_of(&mut conn, key)
                .await
                .map_err(storage)?
                .iter()
                .map(|(_, _, minor)| minor)
                .sum();
            let (taken, never) = store::refunded_on_flow(&mut conn, flow_id)
                .await
                .map_err(storage)?;
            Known {
                row,
                this_key,
                taken_before: taken,
                never_before: never,
            }
        };
        // Once money moved under this key, no answer of the rest may be
        // permanent. A planning refusal, or a 4xx or unreadable answer from reading the flow, its
        // reservations or its charges, would make the worker reverse the whole entry while that
        // money went back; it parks for an operator instead.
        let moved_before = known.this_key > 0;
        match self
            .refund_rest(serialized, &request, flow_id, status, known)
            .await
        {
            Err(failure) if moved_before && !failure.is_retryable() => Err(self
                .parked_part_way(key, "the rest of the refund", &failure)
                .await),
            answer => answer,
        }
    }

    /// `Transfer` — nothing to move on a direct pipe: each capture landed in the seller's own
    /// account. Answered only once the slot's flow is over and its capture has LANDED — never on
    /// the strength of a flow merely opened — and named so, against the flow that funded it.
    async fn transfer(&self, request: TransferRequest) -> Result<RailTransfer, RailError> {
        let flow_id = self.own(&request.source_capture)?;
        let row = {
            let mut conn = self.conn().await?;
            store::movement(&mut conn, flow_id).await.map_err(storage)?
        }
        .ok_or_else(|| permanent(format!("unknown source capture `{flow_id}`")))?;
        if let (Some(position), Some(payee)) =
            (request.payee.position.as_ref(), row.payee_party.as_deref())
            && self.own(position)? != payee
        {
            // The money moved at capture, on the payee the route named then; the route may have
            // moved since (spec 034 FR-029a). That is the flow's payee, not a wrong destination,
            // when the seller could have been charged there at all: its own payee or one its
            // workspace was ever granted. Anything else is still refused.
            let account = request.payee.account.to_string();
            let reachable = {
                let mut conn = self.conn().await?;
                store::payee_reachable_for_account(
                    &mut conn,
                    request.entity.as_str(),
                    payee,
                    &account,
                )
                .await
                .map_err(storage)?
            };
            if !reachable {
                return Err(permanent(format!(
                    "flow `{flow_id}` paid payee `{payee}`, not the transfer's, and seller \
                     account `{account}` was never routed there"
                )));
            }
        }
        let flow = self.client.flow(flow_id).await.map_err(|e| api(&e))?;
        if flow.status != "closed" || self.capture_pending(flow_id, flow.payer.as_deref()).await? {
            return Err(RailError::Retryable {
                message: format!(
                    "flow `{flow_id}` has not finished capturing; the seller's money is not \
                     there to report yet"
                ),
            });
        }
        // An amount this rail cannot read is a retry, never "the money is there".
        let exponent = currency(&row.currency)?.exponent();
        if flow_minor(&flow.charged, exponent, flow_id, "charged")? <= 0 {
            // Not permanent: a permanent refusal would reverse only this transfer and leave the
            // capture, the settle and Ever Now's fees booked. The flow's decline reverses those (the
            // `charge.failed` delivery, resolved by the worker), after which no transfer is due;
            // until then this waits, and parks loudly if the decline never arrives.
            return Err(RailError::Retryable {
                message: format!(
                    "flow `{flow_id}` captured nothing; waiting for its decline to be resolved"
                ),
            });
        }
        Ok(RailTransfer {
            reference: self.reference(format!("direct:{flow_id}")),
            amount: request.amount,
        })
    }

    /// `Payout` — the seller's own provider pays out on its own schedule; Ever Pay mirrors it.
    /// The call proves the payee is reachable and names that schedule.
    async fn payout(&self, request: PayoutRequest) -> Result<RailPayout, RailError> {
        let entity = request.entity.as_str();
        let payee = match request.payee.position.as_ref() {
            Some(position) => self.own(position)?.to_owned(),
            None => self
                .payee_for(entity, &request.payee.account.to_string())
                .await?
                .ok_or_else(|| permanent("the payee has no Ever Pay account"))?,
        };
        self.client.payouts(&payee).await.map_err(|e| api(&e))?;
        Ok(RailPayout {
            reference: self.reference(format!(
                "provider-schedule:{payee}:{}",
                request.idempotency_key.as_str()
            )),
            amount: request.amount,
        })
    }
}

#[async_trait]
impl CheckoutRail for EverPayRail {
    /// The buyer saves a card once on Ever Pay's page; `browser_credential` is that page's URL.
    async fn prepare_intent(&self, request: PrepareIntent) -> Result<PreparedIntent, RailError> {
        // A signed-in payer with a card already saved pays with it: no page, so no second card
        // saved for the same purchase (Ever Pay refuses a fourth card a day, and the buyer would
        // type the card again for nothing). The checkout is not a commitment until the buyer
        // presses Pay (`confirm_saved`); until then it reads as awaiting the payer.
        if request.payer_is_account
            && let Some(payer) = request.payer.as_ref()
        {
            let payer = self.own(payer)?.to_owned();
            if let Some(card) = self.usable_card(&payer).await? {
                let id = format!("{}{}", store::SAVED_PREFIX, Ulid::new());
                {
                    let mut conn = self.conn().await?;
                    store::record_saved(
                        &mut conn,
                        &id,
                        request.entity.as_str(),
                        &payer,
                        request.amount.minor(),
                        request.amount.currency().code(),
                        request.metadata.get("checkout_id").map(String::as_str),
                        &card.id,
                    )
                    .await
                    .map_err(storage)?;
                }
                return Ok(PreparedIntent {
                    reference: self.reference(id),
                    browser_credential: Secret::new(saved_card_credential(&card)),
                    browser_key: self.config.public_url.clone(),
                    mode: self.config.mode,
                    payer: Some(self.reference(payer)),
                });
            }
        }
        let (reference, url, payer) = self
            .save_card(
                &request.entity,
                request.payer.as_ref(),
                &request.payer_contact,
                request.amount,
                request.metadata.get("checkout_id").map(String::as_str),
                None,
                request.idempotency_key.as_str(),
            )
            .await?;
        Ok(PreparedIntent {
            reference,
            browser_credential: Secret::new(url),
            // The PUBLIC origin: the API base may be an in-cluster address a browser cannot reach.
            browser_key: self.config.public_url.clone(),
            mode: self.config.mode,
            payer: Some(self.reference(payer)),
        })
    }

    async fn prepare_hosted(&self, request: PrepareHosted) -> Result<HostedSession, RailError> {
        let (reference, url, _) = self
            .save_card(
                &request.entity,
                request.payer.as_ref(),
                &request.payer_contact,
                request.amount,
                request.metadata.get("checkout_id").map(String::as_str),
                Some(&request.return_to.success),
                request.idempotency_key.as_str(),
            )
            .await?;
        Ok(HostedSession {
            reference,
            url,
            expires_at: request.expires_at,
        })
    }

    async fn inspect(
        &self,
        _entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<Inspected, RailError> {
        let id = self.own(reference)?;
        if id.starts_with(store::SAVED_PREFIX) {
            let row = {
                let mut conn = self.conn().await?;
                store::session(&mut conn, id).await.map_err(storage)?
            }
            .ok_or_else(|| permanent(format!("unknown saved-card checkout `{id}`")))?;
            let status = if row.voided {
                InspectedStatus::Cancelled
            } else if !row.completed {
                // The buyer has not pressed Pay: nothing is committed yet.
                InspectedStatus::AwaitingPayer
            } else if self
                .card_is_active(&row.party_id, row.payment.as_deref())
                .await?
            {
                // The card the sheet named, not any card the payer has.
                // A saved card is a commitment, never money taken (see the crate docs).
                InspectedStatus::Held
            } else {
                InspectedStatus::Failed {
                    reason: NO_METHOD.to_owned(),
                }
            };
            let amount = Money::from_minor(
                row.amount_minor.unwrap_or(0),
                currency(row.currency.as_deref().unwrap_or("USD"))?,
            );
            return Ok(self.inspected(
                reference,
                status,
                amount,
                Some(&row.party_id),
                None,
                row.checkout_id.as_deref(),
            ));
        }
        if id.starts_with("cs_") {
            let row = {
                let mut conn = self.conn().await?;
                store::session(&mut conn, id).await.map_err(storage)?
            }
            .ok_or_else(|| permanent(format!("unknown session `{id}`")))?;
            let session = self.client.session(id).await.map_err(|e| api(&e))?;
            let status = if row.voided {
                InspectedStatus::Cancelled
            } else {
                match session.status.as_str() {
                    "open" => InspectedStatus::AwaitingPayer,
                    // A saved card is a commitment, never money taken (see the crate docs).
                    "complete" => InspectedStatus::Held,
                    "expired" => InspectedStatus::Cancelled,
                    other => InspectedStatus::Failed {
                        reason: format!("unmapped:{other}"),
                    },
                }
            };
            let amount = Money::from_minor(
                row.amount_minor.unwrap_or(0),
                currency(row.currency.as_deref().unwrap_or("USD"))?,
            );
            return Ok(self.inspected(
                reference,
                status,
                amount,
                Some(&row.party_id),
                None,
                row.checkout_id.as_deref(),
            ));
        }
        let row = {
            let mut conn = self.conn().await?;
            store::movement(&mut conn, id).await.map_err(storage)?
        }
        .ok_or_else(|| permanent(format!("unknown reference `{id}`")))?;
        let amount = Money::from_minor(row.amount_minor, currency(&row.currency)?);
        if row.kind == "hold" {
            let status = match row.status.as_str() {
                "released" => InspectedStatus::Cancelled,
                "captured" => InspectedStatus::Captured,
                _ => InspectedStatus::Held,
            };
            return Ok(self.inspected(
                reference,
                status,
                amount,
                Some(&row.payer_party),
                None,
                None,
            ));
        }
        let flow = self.client.flow(id).await.map_err(|e| api(&e))?;
        let (status, charged) = self
            .flow_state(&flow, currency(&row.currency)?.exponent(), row.amount_minor)
            .await?;
        let capture = charged.then_some(id);
        Ok(self.inspected(
            reference,
            status,
            amount,
            Some(&row.payer_party),
            capture,
            None,
        ))
    }

    async fn void(
        &self,
        entity: &PlatformEntity,
        reference: &RailRef,
    ) -> Result<VoidOutcome, RailError> {
        let id = self.own(reference)?;
        if id.starts_with("cs_") || id.starts_with(store::SAVED_PREFIX) {
            // A saved-card session holds no money, and neither does a checkout a saved card was to
            // pay: abandoning either is local. The card stays saved at Ever Pay, where the payer
            // can remove it from their portal.
            let mut conn = self.conn().await?;
            store::void_session(&mut conn, id).await.map_err(storage)?;
            return Ok(VoidOutcome::Voided);
        }
        let inspected = self.inspect(entity, reference).await?;
        match inspected.status {
            InspectedStatus::Cancelled => Ok(VoidOutcome::Voided),
            // A flow whose block was declined and that took nothing holds nothing: closed at zero.
            InspectedStatus::Failed { .. }
                if id.starts_with("flow_") && inspected.capture_reference.is_none() =>
            {
                self.client
                    .close_flow(id, &format!("void:{id}"))
                    .await
                    .map_err(|e| api(&e))?;
                let mut conn = self.conn().await?;
                store::set_status(&mut conn, id, "closed")
                    .await
                    .map_err(storage)?;
                Ok(VoidOutcome::Voided)
            }
            InspectedStatus::Held => {
                let row = {
                    let mut conn = self.conn().await?;
                    store::movement(&mut conn, id).await.map_err(storage)?
                }
                .ok_or_else(|| permanent(format!("unknown reference `{id}`")))?;
                if row.kind == "flow" {
                    let flow = self.client.flow(id).await.map_err(|e| api(&e))?;
                    // Unreadable reads as money there, so a void never discards it.
                    let exponent = currency(&row.currency)?.exponent();
                    let accrued = flow_minor(&flow.accrued, exponent, id, "accrued").unwrap_or(1);
                    let charged = flow_minor(&flow.charged, exponent, id, "charged").unwrap_or(1);
                    if accrued != 0 || charged != 0 {
                        return Ok(VoidOutcome::Refused {
                            status: InspectedStatus::Held,
                        });
                    }
                }
                self.release(ReleaseRequest {
                    entity: entity.clone(),
                    hold: reference.clone(),
                    amount: inspected.amount,
                    idempotency_key: ever_now_payments_api::IdempotencyKey::scoped(
                        &self.rail,
                        &format!("void:{id}"),
                    ),
                })
                .await?;
                Ok(VoidOutcome::Voided)
            }
            status => Ok(VoidOutcome::Refused { status }),
        }
    }

    fn verify_notification(
        &self,
        entity: &PlatformEntity,
        audience: NotificationAudience,
        headers: &[(String, String)],
        body: &[u8],
        now: OffsetDateTime,
    ) -> Result<Notification, NotificationError> {
        // One endpoint secret signs every Ever Pay delivery, about payers and payees alike, so the
        // audience selects nothing here; a deployment without the secret cannot verify anything.
        let Some(secret) = self.config.webhook_secret() else {
            return Err(NotificationError::NotConfigured {
                entity: entity.as_str().to_owned(),
                audience,
            });
        };
        let header = headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(notify::SIGNATURE_HEADER))
            .map(|(_, value)| value.as_str())
            .ok_or_else(|| {
                NotificationError::Unverified("no Ever-Pay-Signature header".to_owned())
            })?;
        notify::verify(secret, header, body, now)?;
        notify::notification(&self.rail, body)
    }

    /// The seller connects their OWN Stripe account through Ever Pay (Connect Standard).
    async fn onboard_payee(&self, request: OnboardPayee) -> Result<OnboardingLink, RailError> {
        let entity = request.entity.as_str();
        let account = request.account.to_string();
        let key = request.idempotency_key.as_str();
        let payee = match request.position.as_ref() {
            Some(position) => self.own(position)?.to_owned(),
            None => match self.payee_for(entity, &account).await? {
                Some(payee) => payee,
                None => match self
                    .client
                    .create_payee(
                        &request.contact,
                        &request.contact,
                        &account,
                        &request.country,
                        &format!("{key}:payee"),
                    )
                    .await
                {
                    Ok(payee) => payee.id,
                    Err(error) if error.slug() == Some("external_id_taken") => self
                        .payee_for(entity, &account)
                        .await?
                        .ok_or_else(|| api(&error))?,
                    Err(error) => return Err(api(&error)),
                },
            },
        };
        let session = self
            .client
            .connect_session(&payee, &request.return_to.success, &connect_key(key))
            .await
            .map_err(|e| api(&e))?;
        {
            let mut conn = self.conn().await?;
            store::record_session(
                &mut conn,
                &session.id,
                entity,
                "connect",
                &payee,
                None,
                None,
                None,
            )
            .await
            .map_err(storage)?;
        }
        let url = session
            .url
            .ok_or_else(|| permanent("Ever Pay returned a connect session with no url"))?;
        Ok(OnboardingLink {
            position: self.reference(payee),
            url,
            expires_at: instant(session.expires_at.as_deref())
                .unwrap_or_else(|| OffsetDateTime::now_utc() + time::Duration::hours(1)),
        })
    }

    async fn payee_standing(
        &self,
        _entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<PayeeStanding, RailError> {
        let standing = self
            .client
            .standing(self.own(position)?)
            .await
            .map_err(|e| api(&e))?;
        Ok(PayeeStanding {
            position: position.clone(),
            can_receive: standing.standing == "can_receive",
            onboarding_complete: standing.connect.status == "connected",
            blocked_reason: (standing.standing != "can_receive").then(|| standing.standing.clone()),
            outstanding: standing
                .connect
                .requirements_url
                .map(|_| vec!["provider_requirements".to_owned()])
                .unwrap_or_default(),
        })
    }

    /// The key's mode, and the one read that predicts whether a payee can be paid: the rail the
    /// account's default pipe charges on. A pipe left on `fake` (one made before the environment
    /// had a real provider) refuses every sale to a payee connected through that provider with
    /// `payee_not_connected`, however connected the payee reads.
    async fn payee_readiness(&self, _entity: &PlatformEntity) -> PayeeReadiness {
        readiness(self.config.mode, self.client.pipes().await)
    }
}

/// [`EverPayRail::payee_readiness`]'s answer from what `GET /v1/pipes` said.
fn readiness(mode: RailMode, pipes: Result<Vec<Pipe>, ApiError>) -> PayeeReadiness {
    let (can_onboard, detail) = match pipes {
        Err(error) if matches!(error.status(), Some(401 | 403)) => {
            (Some(false), format!("Ever Pay refused the key: {error}"))
        }
        Err(error) => (None, format!("Ever Pay could not be read: {error}")),
        Ok(pipes) => match pipes.into_iter().find(|pipe| pipe.default) {
            None => (
                None,
                "the key is accepted; the account has no default pipe yet (Ever Pay makes one on \
                 its first flow, on the rail it runs then)"
                    .to_owned(),
            ),
            Some(pipe) if pipe.funding_rail == "fake" => (
                Some(false),
                format!(
                    "the key is accepted, but the default pipe `{}` charges on the fake rail: a \
                     payee connected through a real provider is refused every sale until the pipe \
                     is moved to that provider's rail",
                    pipe.id
                ),
            ),
            Some(pipe) => (
                Some(true),
                format!(
                    "the key is accepted; the default pipe `{}` charges on `{}`, where each payee \
                     connects their own account",
                    pipe.id, pipe.funding_rail
                ),
            ),
        },
    };
    PayeeReadiness {
        mode: Some(mode),
        can_onboard,
        detail,
    }
}

impl EverPayRail {
    /// The payer's active saved card, if they have one, newest first as Ever Pay lists them.
    async fn usable_card(
        &self,
        payer: &str,
    ) -> Result<Option<crate::client::PaymentMethod>, RailError> {
        let methods = self
            .client
            .payment_methods(payer)
            .await
            .map_err(|e| api(&e))?;
        Ok(methods
            .into_iter()
            .find(|method| method.status == "active" && method.kind.as_deref() == Some("card")))
    }

    /// Whether `card` is still one of the payer's active cards: the card a saved-card checkout
    /// named, removed since, is no longer what pays it.
    async fn card_is_active(&self, payer: &str, card: Option<&str>) -> Result<bool, RailError> {
        let Some(card) = card else {
            return Ok(false);
        };
        let methods = self
            .client
            .payment_methods(payer)
            .await
            .map_err(|e| api(&e))?;
        Ok(methods
            .iter()
            .any(|method| method.id == card && method.status == "active"))
    }

    /// The save-a-card session both checkout surfaces use: the payer named, or a new one for the
    /// address typed; the session recorded against the checkout it serves.
    #[expect(
        clippy::too_many_arguments,
        reason = "one session: whose, for what amount, for which checkout, returning where, keyed how"
    )]
    async fn save_card(
        &self,
        entity: &PlatformEntity,
        payer: Option<&RailRef>,
        contact: &str,
        amount: Money,
        checkout_id: Option<&str>,
        return_url: Option<&str>,
        key: &str,
    ) -> Result<(RailRef, String, String), RailError> {
        let payer = match payer {
            Some(payer) => self.own(payer)?.to_owned(),
            None => {
                self.client
                    .create_payer(contact, Some(contact), None, &format!("{key}:payer"))
                    .await
                    .map_err(|e| api(&e))?
                    .id
            }
        };
        let session = self
            .client
            .setup_session(&payer, return_url, &format!("{key}:session"))
            .await
            .map_err(|e| api(&e))?;
        {
            let mut conn = self.conn().await?;
            store::record_session(
                &mut conn,
                &session.id,
                entity.as_str(),
                "save_method",
                &payer,
                Some(amount.minor()),
                Some(amount.currency().code()),
                checkout_id,
            )
            .await
            .map_err(storage)?;
        }
        let url = session
            .url
            .ok_or_else(|| permanent("Ever Pay returned a setup session with no url"))?;
        Ok((self.reference(session.id), url, payer))
    }
}

#[cfg(test)]
mod tests {
    use super::{ApiError, Pipe, RailMode, connect_key, readiness};

    fn pipe(id: &str, rail: &str, default: bool) -> Pipe {
        Pipe {
            id: id.to_owned(),
            funding_rail: rail.to_owned(),
            default,
        }
    }

    /// A default pipe left on the fake rail refuses every sale, so the take-over's dry run must
    /// show it. The answer names the key's mode and reads the default pipe.
    #[test]
    fn readiness_reads_the_default_pipe_and_names_the_mode() {
        let fake = readiness(
            RailMode::Test,
            Ok(vec![
                pipe("pipe_a", "stripe", false),
                pipe("pipe_d", "fake", true),
            ]),
        );
        assert_eq!(fake.mode, Some(RailMode::Test));
        assert_eq!(fake.can_onboard, Some(false), "{}", fake.detail);
        assert!(
            fake.detail.contains("pipe_d") && fake.detail.contains("fake rail"),
            "{}",
            fake.detail
        );

        let real = readiness(RailMode::Test, Ok(vec![pipe("pipe_d", "stripe", true)]));
        assert_eq!(real.can_onboard, Some(true), "{}", real.detail);
        assert!(real.detail.contains("`stripe`"), "{}", real.detail);

        let none = readiness(RailMode::Live, Ok(vec![pipe("pipe_x", "stripe", false)]));
        assert_eq!(none.mode, Some(RailMode::Live));
        assert_eq!(none.can_onboard, None, "{}", none.detail);

        let refused = readiness(
            RailMode::Test,
            Err(ApiError::Problem {
                status: 401,
                slug: "unauthenticated".to_owned(),
                detail: "bad key".to_owned(),
                flow: None,
            }),
        );
        assert_eq!(refused.can_onboard, Some(false), "{}", refused.detail);

        let down = readiness(
            RailMode::Test,
            Err(ApiError::Transport("timeout".to_owned())),
        );
        assert_eq!(down.can_onboard, None, "{}", down.detail);
    }

    /// Asking for a connect link again gets a new session, not Ever Pay's 24-hour replay of the
    /// first one, which may have expired.
    #[test]
    fn each_connect_session_has_its_own_key() {
        let onboarding = "ever-pay:entity:01M9A97MXWPD9X4EDGZVN4EXAV:payee";
        let first = connect_key(onboarding);
        let second = connect_key(onboarding);
        assert_ne!(first, second, "a second link must not replay the first");
        for key in [&first, &second] {
            assert!(key.starts_with(&format!("{onboarding}:connect:")), "{key}");
            assert!(
                key.len() <= 255,
                "Ever Pay caps an Idempotency-Key at 255 bytes: {key}"
            );
        }
    }
}
