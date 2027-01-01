// SPDX-License-Identifier: Apache-2.0
//! The Ever Pay rail's half of the composition: its storage, its directory, and the one question
//! the plugin may not answer itself — which slot a capture pays for.
//!
//! # Why the sale lookup is here
//!
//! On Ever Pay's `stripe_direct` pipe a capture opens a flow ON THE SELLER'S ACCOUNT for the slot's
//! window, priced by the sale. The payment contract carries none of that (a capture names a payer,
//! an amount and a key), and the plugin may not read the auction's tables — the sibling edge T4
//! forbids. This crate already composes the auction's sale facts (`sale_facts`), so it answers:
//! the worker's key is `{rail}:{ledger entry ulid}`; the entry is the `money.captured` the auction
//! proposed, and its reference names the slot's `capture_ref`.
//!
//! # The seller fee is the one Settle charges
//!
//! The flow's application-fee leg must equal what the ledger's `Settle` books as `fees:ever_now:seller`,
//! or Ever Now would collect one fee and book another. It is computed the way `map_settle` computes
//! it — D115's band from the seller's settled month — and, when the sale was already settled in the
//! same transaction as its capture (the non-escrow lanes), with this sale taken back out of that
//! month, because `map_settle` priced it BEFORE posting it.
//!
//! # Payee routing on the direct pipe
//!
//! Spec 034's routing (workspace grants, sellers of record, per-account routes) works here as it
//! does on the Stripe rail, with one difference in what a route moves: on the Stripe rail a route
//! names where a TRANSFER goes after the platform charged the buyer; on Ever Pay's direct pipe it
//! names whose OWN connected account the sale's flow is opened (and the buyer charged) on. Spec
//! 034 FR-029a rules it: a workspace seller's sale is
//! charged on the payee the workspace routed that seller to — for a company workspace, the
//! company's own Stripe account. Ever holds no money either way. The rows live in the plugin's
//! schema (`p_payments_ever_pay.payee_grant` / `seller_of_record` / `account_payout`).

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use ever_now_core::{Currency, EverNowError, Money, PlatformEntity, Result};
use ever_now_payments_api::{
    CheckoutRail, Notification, NotificationAudience, PayeeStanding, RailRef,
};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_ever_pay::store::{self, Role, StandingUpdate};
use ever_now_plugin_payments_ever_pay::{EverPayRail, Sale, SaleDirectory};
use sqlx::{PgConnection, PgPool, Row};
use time::OffsetDateTime;

use ever_now_plugin_payments_ever_pay::{EverPayClient, EverPayConfig};

use crate::backend::{
    CheckoutBackend, DeliveryClaim, GrantKind, GrantedPayee, PayeeRecord, PayerIdentity,
    PayerInstrument, RailDirectory, RegisteredPayee, RevokeOutcome, RouteOutcome,
};

/// The Ever Pay rail plus its schema.
#[derive(Debug)]
pub struct EverPayBackend {
    rail: Arc<EverPayRail>,
}

impl EverPayBackend {
    /// Wraps the rail.
    #[must_use]
    pub const fn new(rail: Arc<EverPayRail>) -> Self {
        Self { rail }
    }

    fn reference(&self, id: impl Into<String>) -> RailRef {
        RailRef::new(self.rail.rail_key().clone(), id)
    }

    fn record(&self, row: store::PartyRow) -> PayeeRecord {
        PayeeRecord {
            position: self.reference(row.party_id),
            can_receive: row.can_receive,
            onboarding_complete: row.onboarding_complete,
            blocked_reason: row.blocked_reason,
            outstanding: row.outstanding,
            last_read_at: row.last_read_at,
        }
    }

    /// The Ever Pay payee id a position names — refused when it is another rail's position, so a
    /// Stripe `acct_…` can never be granted or routed on this rail's tables by mistake.
    fn own_position(&self, position: &RailRef) -> Result<String> {
        if &position.rail != self.rail.rail_key() {
            return Err(EverNowError::invalid(format!(
                "position `{}` belongs to rail `{}`, not `{}`",
                position.id,
                position.rail,
                self.rail.rail_key()
            )));
        }
        Ok(position.id.clone())
    }
}

#[async_trait]
impl CheckoutBackend for EverPayBackend {
    fn rail(&self) -> Arc<dyn CheckoutRail> {
        Arc::clone(&self.rail) as Arc<dyn CheckoutRail>
    }

    async fn payer_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
    ) -> Result<Option<RailRef>> {
        let party = match payer {
            PayerIdentity::Account(id) => store::party(conn, entity.as_str(), Role::Payer, id)
                .await?
                .map(|row| row.party_id),
            PayerIdentity::Pending(email) => {
                store::pending_payer(conn, entity.as_str(), email).await?
            }
        };
        Ok(party.map(|id| self.reference(id)))
    }

    async fn remember_payer(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
        position: &RailRef,
        _instrument: Option<PayerInstrument<'_>>,
        _mandate_accepted_at: Option<OffsetDateTime>,
    ) -> Result<()> {
        // The instrument and its mandate live at Ever Pay (the save-card session records the
        // mandate text the buyer accepted); only the account ↔ payer mapping is ours.
        match payer {
            PayerIdentity::Account(id) => {
                store::remember_party(conn, entity.as_str(), Role::Payer, id, &position.id).await
            }
            PayerIdentity::Pending(email) => {
                store::remember_pending_payer(conn, entity.as_str(), email, &position.id).await
            }
        }
    }

    async fn linked_parties(
        &self,
        _conn: &mut PgConnection,
        _entity: &PlatformEntity,
        _sellers: &[String],
        _buyers: &[String],
    ) -> Result<HashSet<(String, String)>> {
        // Ever Pay exposes no card identity, so nothing here can link a seller to a buyer.
        // `linkage_ready()` says so, which is what keeps this from reading as "nobody is linked".
        Ok(HashSet::new())
    }

    fn linkage_ready(&self) -> bool {
        false
    }

    async fn payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<PayeeRecord>> {
        Ok(store::party(conn, entity.as_str(), Role::Payee, account_id)
            .await?
            .map(|row| self.record(row)))
    }

    async fn remember_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        position: &RailRef,
    ) -> Result<()> {
        store::remember_party(conn, entity.as_str(), Role::Payee, account_id, &position.id).await
    }

    async fn update_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        standing: &PayeeStanding,
        now: OffsetDateTime,
    ) -> Result<()> {
        store::update_standing(
            conn,
            entity.as_str(),
            &StandingUpdate {
                party_id: &standing.position.id,
                can_receive: standing.can_receive,
                onboarding_complete: standing.onboarding_complete,
                blocked_reason: standing.blocked_reason.as_deref(),
                outstanding: &standing.outstanding,
            },
            now,
        )
        .await
    }

    async fn account_for_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<Option<String>> {
        Ok(
            store::party_by_id(conn, entity.as_str(), Role::Payee, &position.id)
                .await?
                .map(|row| row.account_id),
        )
    }

    async fn payout_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>> {
        // The route first: a workspace seller is charged on the payee it was routed to (FR-029).
        Ok(store::payee_position(conn, entity.as_str(), account_id)
            .await?
            .map(|party| self.reference(party)))
    }

    async fn register_seller_of_record(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        holder_account_id: &str,
        label: &str,
        registered_by: &str,
        now: OffsetDateTime,
    ) -> Result<Option<RailRef>> {
        Ok(store::register_seller_of_record(
            conn,
            entity.as_str(),
            holder_account_id,
            label,
            registered_by,
            now,
        )
        .await?
        .map(|party| self.reference(party)))
    }

    async fn sellers_of_record(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
    ) -> Result<Vec<RegisteredPayee>> {
        Ok(store::sellers_of_record(conn, entity.as_str())
            .await?
            .into_iter()
            .map(|row| RegisteredPayee {
                record: self.record(row.payee),
                label: row.label,
                registered_at: row.registered_at,
            })
            .collect())
    }

    async fn grant_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        kind: GrantKind,
        granted_by: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        store::grant_payee(
            conn,
            entity.as_str(),
            &self.own_position(position)?,
            workspace_id,
            kind.token(),
            granted_by,
            now,
        )
        .await
    }

    async fn revoke_payee_grant(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        revoked_by: &str,
        now: OffsetDateTime,
    ) -> Result<RevokeOutcome> {
        Ok(
            match store::revoke_grant(
                conn,
                entity.as_str(),
                &self.own_position(position)?,
                workspace_id,
                revoked_by,
                now,
            )
            .await?
            {
                store::RevokeGrant::Revoked => RevokeOutcome::Revoked,
                store::RevokeGrant::NotGranted => RevokeOutcome::NotGranted,
                store::RevokeGrant::InUse(accounts) => RevokeOutcome::InUse { accounts },
            },
        )
    }

    async fn workspace_payees(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        workspace_id: &str,
    ) -> Result<Vec<GrantedPayee>> {
        store::workspace_grants(conn, entity.as_str(), workspace_id)
            .await?
            .into_iter()
            .map(|row| {
                Ok(GrantedPayee {
                    kind: GrantKind::parse(&row.kind).ok_or_else(|| {
                        EverNowError::internal("a payee grant of an unknown kind")
                    })?,
                    holder_account_id: row.payee.account_id.clone(),
                    record: self.record(row.payee),
                    label: row.label,
                    granted_at: row.granted_at,
                    routed_accounts: row.routed_accounts,
                })
            })
            .collect()
    }

    async fn route_account(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        workspace_id: &str,
        position: &RailRef,
        set_by: &str,
        now: OffsetDateTime,
    ) -> Result<RouteOutcome> {
        Ok(
            match store::route_account(
                conn,
                entity.as_str(),
                account_id,
                workspace_id,
                &self.own_position(position)?,
                set_by,
                now,
            )
            .await?
            {
                store::RouteAccount::Routed { changed } => RouteOutcome::Routed { changed },
                store::RouteAccount::NotAttached => RouteOutcome::NotAttached,
            },
        )
    }

    async fn account_route(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>> {
        Ok(store::account_route(conn, entity.as_str(), account_id)
            .await?
            .map(|party| self.reference(party)))
    }

    async fn claim_delivery(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        audience: NotificationAudience,
        notification: &Notification,
        payload_digest: &str,
        now: OffsetDateTime,
    ) -> Result<DeliveryClaim> {
        let kind = match &notification.kind {
            ever_now_payments_api::NotificationKind::Unhandled(kind) => kind.clone(),
            other => format!("{other:?}"),
        };
        let claim = store::claim_delivery(
            conn,
            store::Delivery {
                entity: entity.as_str(),
                audience: match audience {
                    NotificationAudience::Platform => "platform",
                    NotificationAudience::Payees => "payees",
                },
                event_id: &notification.event_id,
                event_type: &kind,
                object_id: notification.reference.as_ref().map(|r| r.id.as_str()),
                payload_digest,
            },
            now,
        )
        .await?;
        Ok(match claim {
            store::Claim::Proceed => DeliveryClaim::Proceed,
            store::Claim::Replayed(outcome) => DeliveryClaim::Replayed { outcome },
            store::Claim::InFlight => DeliveryClaim::InFlight,
        })
    }

    async fn finish_delivery(
        &self,
        conn: &mut PgConnection,
        event_id: &str,
        outcome: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        store::finish_delivery(conn, event_id, outcome, now).await
    }

    async fn release_delivery(
        &self,
        conn: &mut PgConnection,
        event_id: &str,
        note: &str,
    ) -> Result<()> {
        store::release_delivery(conn, event_id, note).await
    }

    async fn record_hosted(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
        checkout_id: &str,
    ) -> Result<()> {
        store::set_session_checkout(conn, &session.id, checkout_id).await
    }

    async fn hosted_checkout(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
    ) -> Result<Option<String>> {
        Ok(store::session(conn, &session.id)
            .await?
            .and_then(|row| row.checkout_id))
    }

    async fn hosted_completed(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
        payment: &RailRef,
        now: OffsetDateTime,
    ) -> Result<()> {
        store::session_completed(conn, &session.id, &payment.id, now).await
    }

    async fn confirm_saved_method(
        &self,
        conn: &mut PgConnection,
        payment: &RailRef,
        now: OffsetDateTime,
    ) -> Result<bool> {
        store::confirm_saved(conn, &payment.id, now).await
    }

    async fn payer_checkouts(
        &self,
        conn: &mut PgConnection,
        payer: &RailRef,
    ) -> Result<Vec<String>> {
        store::payer_checkouts(conn, &payer.id, PAYER_CHECKOUTS).await
    }
}

/// How many of a payer's checkouts one "method saved" delivery reads back: the page just finished
/// is the newest, and a payer rarely has more than one checkout open at once.
const PAYER_CHECKOUTS: i64 = 5;

/// What the worker asks: the instrument (Ever Pay holds it — `None`) and a seller's payee.
#[derive(Debug)]
pub struct EverPayDirectory {
    rail: Arc<EverPayRail>,
}

impl EverPayDirectory {
    /// Wraps the rail.
    #[must_use]
    pub const fn new(rail: Arc<EverPayRail>) -> Self {
        Self { rail }
    }
}

#[async_trait]
impl RailDirectory for EverPayDirectory {
    async fn instrument(
        &self,
        _conn: &mut PgConnection,
        _entity: &PlatformEntity,
        _account_id: &str,
    ) -> Result<Option<RailRef>> {
        // The saved card lives at Ever Pay, which clones it onto the seller's account per flow.
        Ok(None)
    }

    async fn position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        handle: &str,
    ) -> Result<Option<RailRef>> {
        let Some(account) = ever_now_auth::account_by_handle(conn, handle).await? else {
            return Ok(None);
        };
        Ok(
            store::party(conn, entity.as_str(), Role::Payee, &account.id)
                .await?
                .map(|row| RailRef::new(self.rail.rail_key().clone(), row.party_id)),
        )
    }
}

/// The sale behind a capture, read from the auction's slot and priced the way settlement prices
/// it (module docs).
#[derive(Clone)]
pub struct PgSaleDirectory {
    pool: PgPool,
    scope: MoneyScope,
}

impl std::fmt::Debug for PgSaleDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PgSaleDirectory").finish_non_exhaustive()
    }
}

impl PgSaleDirectory {
    /// A directory over `pool`, pricing fees with `scope` (the composed scope, with linkage).
    #[must_use]
    pub const fn new(pool: PgPool, scope: MoneyScope) -> Self {
        Self { pool, scope }
    }

    /// The sale a capture reference (`capture_ref` on the slot) pays for, priced.
    ///
    /// # Errors
    /// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Money`] on a fee the schedule
    /// cannot produce.
    pub async fn sale_for_capture_ref(
        &self,
        conn: &mut PgConnection,
        capture_ref: &str,
    ) -> Result<Option<Sale>> {
        let row = sqlx::query(
            "SELECT s.id, s.seller, a.id AS seller_account, s.amount_minor, s.charged_minor,
                    s.currency, s.start_at, s.end_at, s.release_at IS NULL AS settled_now,
                    s.trial_application_id IS NOT NULL AS trial
               FROM p_auction.slot s
               LEFT JOIN account a ON a.handle = s.seller
              WHERE s.capture_ref = $1
              ORDER BY s.created_at DESC
              LIMIT 1",
        )
        .bind(capture_ref)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let get_text = |name: &str| -> Result<String> { row.try_get(name).map_err(upstream) };
        let seller_handle = get_text("seller")?;
        let Some(seller_account): Option<String> =
            row.try_get("seller_account").map_err(upstream)?
        else {
            return Err(EverNowError::invalid(format!(
                "slot seller `{seller_handle}` has no account"
            )));
        };
        let currency = Currency::from_code(&get_text("currency")?)?;
        let bid = Money::from_minor(row.try_get("amount_minor").map_err(upstream)?, currency);
        let charged_minor: Option<i64> = row.try_get("charged_minor").map_err(upstream)?;
        let charged = Money::from_minor(charged_minor.unwrap_or(bid.minor()), currency);
        let settled_now: bool = row.try_get("settled_now").map_err(upstream)?;
        // A trial's fee is the seller's in full (spec 040 FR-011): nothing is taken out of it, and it
        // is no part of the month a fee is priced on.
        let trial: bool = row.try_get("trial").map_err(upstream)?;

        let now: OffsetDateTime = sqlx::query_scalar("SELECT now()")
            .fetch_one(&mut *conn)
            .await
            .map_err(upstream)?;
        let mut volume = ever_now_plugin_host::seller_month_volume(
            conn,
            self.scope.linkage.as_deref(),
            &seller_handle,
            ever_now_core::month_start(now),
        )
        .await?;
        if settled_now {
            // `map_settle` priced this sale before posting it; take it back out of the month.
            volume = (volume - bid.minor()).max(0);
        }
        let seller_fee = if trial {
            Money::from_minor(0, currency)
        } else {
            self.scope.fees.seller.fee(bid, volume)?
        };
        Ok(Some(Sale {
            slot_id: get_text("id")?,
            seller_account,
            starts_at: row.try_get("start_at").map_err(upstream)?,
            ends_at: row.try_get("end_at").map_err(upstream)?,
            price: bid,
            buyer_fee: charged.checked_sub(bid)?,
            seller_fee,
        }))
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "the shape `map_err` hands an error over in"
)]
fn upstream(error: sqlx::Error) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

#[async_trait]
impl SaleDirectory for PgSaleDirectory {
    async fn sale_for_capture(
        &self,
        idempotency_key: &str,
    ) -> std::result::Result<Option<Sale>, String> {
        let lookup = async {
            let mut conn = self.pool.acquire().await.map_err(upstream)?;
            // `{rail}:{entry ulid}` — `IdempotencyKey::scoped` — and the entry is the capture.
            let Some((_, ulid)) = idempotency_key.split_once(':') else {
                return Ok(None);
            };
            let entry: Option<(String, Option<String>)> =
                sqlx::query_as("SELECT kind, reference FROM ledger_entry WHERE ulid = $1")
                    .bind(ulid)
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(upstream)?;
            let Some((kind, Some(reference))) = entry else {
                return Ok(None);
            };
            if kind != "money.captured" {
                return Ok(None);
            }
            let prefix = format!("{}:", ever_now_plugin_auction::MANIFEST.id.as_str());
            let Some(capture_ref) = reference.strip_prefix(&prefix) else {
                return Ok(None);
            };
            self.sale_for_capture_ref(&mut conn, capture_ref).await
        };
        lookup
            .await
            .map_err(|error: EverNowError| error.to_string())
    }
}

/// The Ever Pay sync of the flow paying for a slot — the live meter's only input — with the flow's
/// exact rate and fee legs (`{sync, rate, fees}`), or `None` while no flow pays for it. The API's
/// meter route is its one caller.
///
/// Reads the rail's own table for the flow and asks Ever Pay for the flow, with a client built once
/// from the same configuration the rail was composed from.
///
/// # Errors
/// [`EverNowError::Upstream`] when the database or Ever Pay cannot answer, or the rail is not
/// configured.
pub async fn slot_sync(pool: &PgPool, slot_id: &str) -> Result<Option<serde_json::Value>> {
    static CLIENT: std::sync::OnceLock<std::result::Result<EverPayClient, String>> =
        std::sync::OnceLock::new();
    let flow = {
        let mut conn = pool.acquire().await.map_err(upstream)?;
        store::flow_for_slot(&mut conn, slot_id).await?
    };
    let Some(flow) = flow else {
        return Ok(None);
    };
    let client = CLIENT
        .get_or_init(|| {
            let config = EverPayConfig::from_env().map_err(|error| error.to_string())?;
            EverPayClient::new(&config.url, config.secret_key()).map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(|message| EverNowError::Upstream {
            service: "ever-pay".to_owned(),
            message: message.clone(),
        })?;
    let flow = client
        .flow(&flow.id)
        .await
        .map_err(|error| EverNowError::Upstream {
            service: "ever-pay".to_owned(),
            message: error.to_string(),
        })?;
    Ok(Some(serde_json::json!({
        "sync": flow.sync,
        "rate": flow.rate_exact,
        "fees": flow.fees,
    })))
}
