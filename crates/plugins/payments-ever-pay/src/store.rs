// SPDX-License-Identifier: Apache-2.0
//! `p_payments_ever_pay` — the rail's own tables.
//!
//! Every function takes the caller's connection, so the checkout's storage half writes a mapping in
//! the same transaction as the booking that needed it; the rail itself acquires a connection of its
//! own, outside any transaction, around its network calls.

use ever_now_core::{EverNowError, Result};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;

/// How long a claimed delivery is someone else's before a redelivery may take it over.
pub const DELIVERY_LEASE_SECONDS: i64 = 60;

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

/// Which side of a sale a party is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// A buyer (`pyr_…`).
    Payer,
    /// A seller (`pye_…`).
    Payee,
}

impl Role {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Payer => "payer",
            Self::Payee => "payee",
        }
    }
}

/// A party as last recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyRow {
    /// The account.
    pub account_id: String,
    /// `pyr_…` / `pye_…`.
    pub party_id: String,
    /// Payee standing: would a flow to it open.
    pub can_receive: bool,
    /// Payee standing: the account is connected.
    pub onboarding_complete: bool,
    /// Why not, when not.
    pub blocked_reason: Option<String>,
    /// What the provider still wants.
    pub outstanding: Vec<String>,
    /// When Ever Pay last said so.
    pub last_read_at: Option<OffsetDateTime>,
}

fn party_row(row: &sqlx::postgres::PgRow) -> Result<PartyRow> {
    Ok(PartyRow {
        account_id: row.try_get("account_id").map_err(upstream)?,
        party_id: row.try_get("party_id").map_err(upstream)?,
        can_receive: row.try_get("can_receive").map_err(upstream)?,
        onboarding_complete: row.try_get("onboarding_complete").map_err(upstream)?,
        blocked_reason: row.try_get("blocked_reason").map_err(upstream)?,
        outstanding: row.try_get("outstanding").map_err(upstream)?,
        last_read_at: row.try_get("last_read_at").map_err(upstream)?,
    })
}

/// The party columns, as a literal so the queries stay static SQL (sqlx refuses built strings).
macro_rules! party_columns {
    () => {
        "account_id, party_id, can_receive, onboarding_complete, blocked_reason, outstanding, \
         last_read_at"
    };
}

/// An account's party in a role.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn party(
    conn: &mut PgConnection,
    entity: &str,
    role: Role,
    account_id: &str,
) -> Result<Option<PartyRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        party_columns!(),
        " FROM p_payments_ever_pay.party
          WHERE entity = $1 AND role = $2 AND account_id = $3"
    ))
    .bind(entity)
    .bind(role.as_str())
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(party_row).transpose()
}

/// The party with an Ever Pay id.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn party_by_id(
    conn: &mut PgConnection,
    entity: &str,
    role: Role,
    party_id: &str,
) -> Result<Option<PartyRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        party_columns!(),
        " FROM p_payments_ever_pay.party
          WHERE entity = $1 AND role = $2 AND party_id = $3"
    ))
    .bind(entity)
    .bind(role.as_str())
    .bind(party_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(party_row).transpose()
}

/// Remembers an account's party. First one wins: a second party for the same account is a mapping
/// conflict a person resolves, never a silent overwrite of where money goes.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remember_party(
    conn: &mut PgConnection,
    entity: &str,
    role: Role,
    account_id: &str,
    party_id: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.party (entity, role, account_id, party_id)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT DO NOTHING",
    )
    .bind(entity)
    .bind(role.as_str())
    .bind(account_id)
    .bind(party_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// What Ever Pay last said about a payee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandingUpdate<'a> {
    /// `pye_…`
    pub party_id: &'a str,
    /// Would a flow open.
    pub can_receive: bool,
    /// Connected.
    pub onboarding_complete: bool,
    /// Why not.
    pub blocked_reason: Option<&'a str>,
    /// What is outstanding.
    pub outstanding: &'a [String],
}

/// Stores a payee's standing.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn update_standing(
    conn: &mut PgConnection,
    entity: &str,
    standing: &StandingUpdate<'_>,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.party
            SET can_receive = $3, onboarding_complete = $4, blocked_reason = $5,
                outstanding = $6, last_read_at = $7
          WHERE entity = $1 AND role = 'payee' AND party_id = $2",
    )
    .bind(entity)
    .bind(standing.party_id)
    .bind(standing.can_receive)
    .bind(standing.onboarding_complete)
    .bind(standing.blocked_reason)
    .bind(standing.outstanding)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// A signed-out buyer's payer.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn pending_payer(
    conn: &mut PgConnection,
    entity: &str,
    email: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT party_id FROM p_payments_ever_pay.pending_payer WHERE entity = $1 AND email = $2",
    )
    .bind(entity)
    .bind(email)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// Remembers a signed-out buyer's payer. First one wins.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remember_pending_payer(
    conn: &mut PgConnection,
    entity: &str,
    email: &str,
    party_id: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.pending_payer (entity, email, party_id)
         VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(entity)
    .bind(email)
    .bind(party_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

// ── movements ───────────────────────────────────────────────────────────────────────────────────

/// A hold commitment or a sale's flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovementRow {
    /// `hold_…` or `flow_…`.
    pub id: String,
    /// `hold` | `flow`.
    pub kind: String,
    /// The merchant of record.
    pub entity: String,
    /// The key the worker sent.
    pub idempotency_key: String,
    /// The buyer's account.
    pub payer_account: String,
    /// `pyr_…`
    pub payer_party: String,
    /// `pye_…`, for a flow.
    pub payee_party: Option<String>,
    /// Minor units: what was committed (hold) or what the sale charges (flow).
    pub amount_minor: i64,
    /// ISO code.
    pub currency: String,
    /// An adopted Ever Pay reservation (`rsv_…`).
    pub reservation: Option<String>,
    /// The slot a flow pays for.
    pub slot_id: Option<String>,
    /// The hold a flow consumed.
    pub hold_id: Option<String>,
    /// `held | released | captured | open | closed`.
    pub status: String,
}

/// The movement columns, as a literal (see `party_columns!`).
macro_rules! movement_columns {
    () => {
        "id, kind, entity, idempotency_key, payer_account, payer_party, payee_party, amount_minor, \
         currency, reservation, slot_id, hold_id, status"
    };
}

fn movement_row(row: &sqlx::postgres::PgRow) -> Result<MovementRow> {
    Ok(MovementRow {
        id: row.try_get("id").map_err(upstream)?,
        kind: row.try_get("kind").map_err(upstream)?,
        entity: row.try_get("entity").map_err(upstream)?,
        idempotency_key: row.try_get("idempotency_key").map_err(upstream)?,
        payer_account: row.try_get("payer_account").map_err(upstream)?,
        payer_party: row.try_get("payer_party").map_err(upstream)?,
        payee_party: row.try_get("payee_party").map_err(upstream)?,
        amount_minor: row.try_get("amount_minor").map_err(upstream)?,
        currency: row.try_get("currency").map_err(upstream)?,
        reservation: row.try_get("reservation").map_err(upstream)?,
        slot_id: row.try_get("slot_id").map_err(upstream)?,
        hold_id: row.try_get("hold_id").map_err(upstream)?,
        status: row.try_get("status").map_err(upstream)?,
    })
}

/// A movement by its id.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn movement(conn: &mut PgConnection, id: &str) -> Result<Option<MovementRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        movement_columns!(),
        " FROM p_payments_ever_pay.movement WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(movement_row).transpose()
}

/// A movement by the key that created it — the replay check.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn movement_by_key(conn: &mut PgConnection, key: &str) -> Result<Option<MovementRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        movement_columns!(),
        " FROM p_payments_ever_pay.movement WHERE idempotency_key = $1"
    ))
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(movement_row).transpose()
}

/// Records a movement; a replay of the same key returns the row the first call wrote.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn insert_movement(conn: &mut PgConnection, m: &MovementRow) -> Result<MovementRow> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.movement
             (id, kind, entity, idempotency_key, payer_account, payer_party, payee_party,
              amount_minor, currency, reservation, slot_id, hold_id, status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
         ON CONFLICT (idempotency_key) DO NOTHING",
    )
    .bind(&m.id)
    .bind(&m.kind)
    .bind(&m.entity)
    .bind(&m.idempotency_key)
    .bind(&m.payer_account)
    .bind(&m.payer_party)
    .bind(&m.payee_party)
    .bind(m.amount_minor)
    .bind(&m.currency)
    .bind(&m.reservation)
    .bind(&m.slot_id)
    .bind(&m.hold_id)
    .bind(&m.status)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    movement_by_key(conn, &m.idempotency_key)
        .await?
        .ok_or_else(|| EverNowError::Upstream {
            service: "postgres".to_owned(),
            message: "a movement written a moment ago is not there".to_owned(),
        })
}

/// Moves a movement to `status`.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_status(conn: &mut PgConnection, id: &str, status: &str) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.movement SET status = $2, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(status)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The open or closed flow paying for a slot, if one was opened.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn flow_for_slot(conn: &mut PgConnection, slot_id: &str) -> Result<Option<MovementRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        movement_columns!(),
        " FROM p_payments_ever_pay.movement
          WHERE kind = 'flow' AND slot_id = $1
          ORDER BY created_at DESC LIMIT 1"
    ))
    .bind(slot_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(movement_row).transpose()
}

// ── openings ────────────────────────────────────────────────────────────────────────────────────

/// A flow's opening request, as decided once and stored before it was sent.
#[derive(Debug, Clone, PartialEq)]
pub struct OpeningRow {
    /// The capture's key — also the `Idempotency-Key` it was sent under.
    pub idempotency_key: String,
    /// The slot it opens a flow for.
    pub slot_id: String,
    /// The exact `POST /v1/flows` body.
    pub request: serde_json::Value,
    /// The flow it opened, once known.
    pub flow_id: Option<String>,
    /// When its current key was first used (decided, or moved to a new attempt).
    pub created_at: OffsetDateTime,
    /// How often it was decided again because no earlier attempt reached Ever Pay.
    pub attempt: i32,
    /// When it was last sent under its current key in a way that may have RUN at Ever Pay; `None`
    /// when nothing has been. What decides whether a new key is safe ([`crate::mapping::retry_key`]).
    pub last_sent_at: Option<OffsetDateTime>,
    /// How long ago that was, by the DATABASE's clock — the clock that stamped it:
    /// an age measured against the worker's clock would move the key-switch window by
    /// whatever the two clocks disagree by.
    pub since_sent: Option<time::Duration>,
}

impl OpeningRow {
    /// The `Idempotency-Key` this attempt is sent under: the movement's own key the first time,
    /// `<key>#<attempt>` once re-decided, so a new body never meets an old one under one key.
    #[must_use]
    pub fn pay_key(&self) -> String {
        if self.attempt == 0 {
            self.idempotency_key.clone()
        } else {
            format!("{}#{}", self.idempotency_key, self.attempt)
        }
    }
}

/// Stores a flow's opening request unless one is stored for the key already, and answers the one
/// that is — so every retry sends the body the first attempt decided.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn decide_opening(
    conn: &mut PgConnection,
    key: &str,
    slot_id: &str,
    request: &serde_json::Value,
) -> Result<OpeningRow> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.opening (idempotency_key, slot_id, request)
         VALUES ($1, $2, $3) ON CONFLICT (idempotency_key) DO NOTHING",
    )
    .bind(key)
    .bind(slot_id)
    .bind(request)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    opening(conn, key)
        .await?
        .ok_or_else(|| EverNowError::Upstream {
            service: "postgres".to_owned(),
            message: "an opening written a moment ago is not there".to_owned(),
        })
}

/// The stored opening for a key.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn opening(conn: &mut PgConnection, key: &str) -> Result<Option<OpeningRow>> {
    let row = sqlx::query(
        "SELECT idempotency_key, slot_id, request, flow_id, created_at, attempt, last_sent_at,
                EXTRACT(EPOCH FROM (now() - last_sent_at))::float8 AS since_sent_secs
           FROM p_payments_ever_pay.opening WHERE idempotency_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(OpeningRow {
            idempotency_key: row.try_get("idempotency_key").map_err(upstream)?,
            slot_id: row.try_get("slot_id").map_err(upstream)?,
            request: row.try_get("request").map_err(upstream)?,
            flow_id: row.try_get("flow_id").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
            attempt: row.try_get("attempt").map_err(upstream)?,
            last_sent_at: row.try_get("last_sent_at").map_err(upstream)?,
            since_sent: row
                .try_get::<Option<f64>, _>("since_sent_secs")
                .map_err(upstream)?
                .map(time::Duration::seconds_f64),
        })
    })
    .transpose()
}

/// Stores the body an opening that opened no flow is sent with next — decided again now.
///
/// `new_key`: the next send is a new attempt under a key of its own (`<key>#<attempt>`), and
/// `created_at` — when that key was first used — restarts. Otherwise the key, and its age, stay.
/// An opening that already recorded its flow is left as it is.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn redecide_opening(
    conn: &mut PgConnection,
    key: &str,
    request: &serde_json::Value,
    new_key: bool,
) -> Result<OpeningRow> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.opening
            SET request = $2,
                attempt = attempt + CASE WHEN $3 THEN 1 ELSE 0 END,
                created_at = CASE WHEN $3 THEN now() ELSE created_at END,
                last_sent_at = CASE WHEN $3 THEN NULL ELSE last_sent_at END
          WHERE idempotency_key = $1 AND flow_id IS NULL",
    )
    .bind(key)
    .bind(request)
    .bind(new_key)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    opening(conn, key)
        .await?
        .ok_or_else(|| EverNowError::Upstream {
            service: "postgres".to_owned(),
            message: "an opening re-decided a moment ago is not there".to_owned(),
        })
}

/// Records when an opening was last sent under its current key — `at` BEFORE the request goes
/// out, so a crash mid-request still counts it as possibly running; the previous value again when
/// Ever Pay's answer proves the request never ran (`idempotency_key_reused`).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_last_sent(
    conn: &mut PgConnection,
    key: &str,
    at: Option<OffsetDateTime>,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.opening SET last_sent_at = $2
          WHERE idempotency_key = $1 AND flow_id IS NULL",
    )
    .bind(key)
    .bind(at)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// What this rail has REFUNDED on a flow, in minor units: every recorded refund leg, from captures
/// and never taken alike. Claims are not counted — a claim is a refund that may still be refused.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn refunded_total(conn: &mut PgConnection, flow: &str) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund
          WHERE flow_id = $1",
    )
    .bind(flow)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// Records that an opening is being sent NOW under its current key, by the database's clock;
/// returns the instant stored, for [`restore_last_sent`].
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_sent(conn: &mut PgConnection, key: &str) -> Result<Option<OffsetDateTime>> {
    let stored: Option<Option<OffsetDateTime>> = sqlx::query_scalar(
        "UPDATE p_payments_ever_pay.opening SET last_sent_at = now()
          WHERE idempotency_key = $1 AND flow_id IS NULL
          RETURNING last_sent_at",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(stored.flatten())
}

/// Puts back the send time from before `mine`, ONLY if `mine` is still the one stored
/// (compare-and-set): a concurrent send recorded after it is never undone.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn restore_last_sent(
    conn: &mut PgConnection,
    key: &str,
    mine: OffsetDateTime,
    previous: Option<OffsetDateTime>,
) -> Result<bool> {
    let changed = sqlx::query(
        "UPDATE p_payments_ever_pay.opening SET last_sent_at = $3
          WHERE idempotency_key = $1 AND flow_id IS NULL AND last_sent_at = $2",
    )
    .bind(key)
    .bind(mine)
    .bind(previous)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?
    .rows_affected();
    Ok(changed == 1)
}

/// A refund leg that went out and whose outcome is not known yet ([`mark_leg_pending`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingLeg {
    /// The charge it refunds.
    pub charge: String,
    /// How much, in minor units.
    pub minor: i64,
    /// The `Idempotency-Key` it was sent under — sent again under exactly this one.
    pub provider_key: String,
    /// How long ago it was FIRST sent, by the database's clock: Ever Pay replays a key's answer
    /// for 24 h only, so an older leg is never sent again blind.
    pub age: time::Duration,
}

/// Another refund's leg of the same flow whose outcome is not known — what makes this one wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingElsewhere {
    /// That refund's movement key.
    pub key: String,
    /// The charge its leg refunds.
    pub charge: String,
    /// How long ago that leg was first sent, by the database's clock.
    pub age: time::Duration,
}

/// Marks a refund leg as sent with its outcome not yet known, BEFORE it is sent.
/// A mark already there for this refund and charge is kept as it is.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_leg_pending(
    conn: &mut PgConnection,
    key: &str,
    charge: &str,
    flow: &str,
    minor: i64,
    provider_key: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.refund_pending
             (idempotency_key, charge_id, flow_id, amount_minor, provider_key)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (idempotency_key, charge_id) DO NOTHING",
    )
    .bind(key)
    .bind(charge)
    .bind(flow)
    .bind(minor)
    .bind(provider_key)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// This refund's legs whose outcome is not known, oldest first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn pending_legs_of(conn: &mut PgConnection, key: &str) -> Result<Vec<PendingLeg>> {
    let rows = sqlx::query(
        "SELECT charge_id, amount_minor, provider_key,
                EXTRACT(EPOCH FROM (now() - sent_at))::float8 AS age_secs
           FROM p_payments_ever_pay.refund_pending
          WHERE idempotency_key = $1 ORDER BY sent_at, charge_id",
    )
    .bind(key)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(PendingLeg {
                charge: row.try_get("charge_id").map_err(upstream)?,
                minor: row.try_get("amount_minor").map_err(upstream)?,
                provider_key: row.try_get("provider_key").map_err(upstream)?,
                age: time::Duration::seconds_f64(row.try_get("age_secs").map_err(upstream)?),
            })
        })
        .collect()
}

/// The oldest leg of ANOTHER refund of `flow` whose outcome is not known, if there is one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn other_pending_on_flow(
    conn: &mut PgConnection,
    flow: &str,
    key: &str,
) -> Result<Option<PendingElsewhere>> {
    let row = sqlx::query(
        "SELECT idempotency_key, charge_id,
                EXTRACT(EPOCH FROM (now() - sent_at))::float8 AS age_secs
           FROM p_payments_ever_pay.refund_pending
          WHERE flow_id = $1 AND idempotency_key <> $2
          ORDER BY sent_at, idempotency_key, charge_id
          LIMIT 1",
    )
    .bind(flow)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(PendingElsewhere {
            key: row.try_get("idempotency_key").map_err(upstream)?,
            charge: row.try_get("charge_id").map_err(upstream)?,
            age: time::Duration::seconds_f64(row.try_get("age_secs").map_err(upstream)?),
        })
    })
    .transpose()
}

/// A pending leg moved money: recorded as a refund and its mark removed, in one transaction.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn settle_leg(
    conn: &mut PgConnection,
    key: &str,
    charge: &str,
    flow: &str,
    refund_id: &str,
    minor: i64,
) -> Result<()> {
    use sqlx::Acquire as _;
    let mut tx = conn.begin().await.map_err(upstream)?;
    record_refund(&mut tx, key, charge, flow, Some(refund_id), minor).await?;
    sqlx::query(
        "DELETE FROM p_payments_ever_pay.refund_pending WHERE idempotency_key = $1 AND charge_id = $2",
    )
    .bind(key)
    .bind(charge)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    tx.commit().await.map_err(upstream)?;
    Ok(())
}

/// A pending leg Ever Pay refused for good: it moved nothing, and its mark is removed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn clear_pending_leg(conn: &mut PgConnection, key: &str, charge: &str) -> Result<()> {
    sqlx::query(
        "DELETE FROM p_payments_ever_pay.refund_pending WHERE idempotency_key = $1 AND charge_id = $2",
    )
    .bind(key)
    .bind(charge)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Serializes every refund of one flow, end to end: claim, plan, Ever Pay calls and bookkeeping.
///
/// The returned transaction holds a transaction-scoped advisory lock on the flow until it ends
/// (commit, rollback, or the connection dropping with the process), so a second refund of the
/// same flow waits for the first to finish and then plans from what it actually did. A wait longer
/// than `wait` gives up with an error the caller answers as "retry".
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure or a wait that ran out.
pub async fn lock_flow_refunds(
    pool: &sqlx::PgPool,
    flow: &str,
    wait: std::time::Duration,
) -> Result<sqlx::Transaction<'static, sqlx::Postgres>> {
    let mut tx = pool.begin().await.map_err(upstream)?;
    // `set_config(…, true)` is `SET LOCAL` with a bind parameter: it ends with the transaction.
    let millis = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
    sqlx::query("SELECT set_config('lock_timeout', $1, true)")
        .bind(format!("{millis}ms"))
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    // The transaction sits idle while Ever Pay refunds (up to its 60 s bound): a server-side idle
    // timeout must not end it, and the lock with it, in the middle of a refund.
    sqlx::query("SELECT set_config('idle_in_transaction_session_timeout', '0', true)")
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("p_payments_ever_pay:refund:{flow}"))
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    Ok(tx)
}

/// Records the flow an opening produced.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn opened(conn: &mut PgConnection, key: &str, flow_id: &str) -> Result<()> {
    sqlx::query("UPDATE p_payments_ever_pay.opening SET flow_id = $2 WHERE idempotency_key = $1")
        .bind(key)
        .bind(flow_id)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// The flow a hold already funded, under a key other than `key` — a captured hold is spent.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn flow_funded_by(
    conn: &mut PgConnection,
    hold_id: &str,
    key: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT id FROM p_payments_ever_pay.movement
          WHERE kind = 'flow' AND hold_id = $1 AND idempotency_key <> $2 LIMIT 1",
    )
    .bind(hold_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

// ── refunds ─────────────────────────────────────────────────────────────────────────────────────

/// How much of a charge this rail has already refunded.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn refunded_minor(conn: &mut PgConnection, charge: &str) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund
          WHERE charge_id = $1",
    )
    .bind(charge)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// What one refund movement already took from each charge — its replay record.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn refunds_of(
    conn: &mut PgConnection,
    key: &str,
) -> Result<Vec<(String, Option<String>, i64)>> {
    let rows = sqlx::query(
        "SELECT charge_id, refund_id, amount_minor FROM p_payments_ever_pay.refund
          WHERE idempotency_key = $1 ORDER BY created_at",
    )
    .bind(key)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok((
                row.try_get("charge_id").map_err(upstream)?,
                row.try_get("refund_id").map_err(upstream)?,
                row.try_get("amount_minor").map_err(upstream)?,
            ))
        })
        .collect()
}

/// What claiming a refund decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefundClaim {
    /// Claimed now, or already claimed under this key (a retry).
    Held {
        /// What OTHER refunds of the flow have claimed.
        others: i64,
    },
    /// Refused: the flow's claims already total this much, and this one would pass the sale.
    Exceeds {
        /// What other refunds of the flow have claimed.
        claimed: i64,
    },
}

/// Claims `amount` of a flow for one refund movement, under a row lock on the flow, so concurrent
/// refunds under different keys are decided one after the other and never together exceed what
/// the sale charged (`ceiling`). A key that already holds a claim keeps it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn claim_refund(
    conn: &mut PgConnection,
    flow: &str,
    key: &str,
    amount: i64,
    ceiling: i64,
) -> Result<RefundClaim> {
    use sqlx::Acquire as _;
    let mut tx = conn.begin().await.map_err(upstream)?;
    sqlx::query("SELECT 1 FROM p_payments_ever_pay.movement WHERE id = $1 FOR UPDATE")
        .bind(flow)
        .execute(&mut *tx)
        .await
        .map_err(upstream)?;
    let held: Option<i64> = sqlx::query_scalar(
        "SELECT amount_minor FROM p_payments_ever_pay.refund_claim WHERE idempotency_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    let others: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund_claim
          WHERE flow_id = $1 AND idempotency_key <> $2",
    )
    .bind(flow)
    .bind(key)
    .fetch_one(&mut *tx)
    .await
    .map_err(upstream)?;
    if held.is_some() {
        tx.commit().await.map_err(upstream)?;
        return Ok(RefundClaim::Held { others });
    }
    if others + amount > ceiling {
        tx.commit().await.map_err(upstream)?;
        return Ok(RefundClaim::Exceeds { claimed: others });
    }
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.refund_claim (idempotency_key, flow_id, amount_minor)
         VALUES ($1, $2, $3)",
    )
    .bind(key)
    .bind(flow)
    .bind(amount)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    tx.commit().await.map_err(upstream)?;
    Ok(RefundClaim::Held { others })
}

/// Gives back a claim whose refund was refused for good, so it does not block a later one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn release_refund_claim(conn: &mut PgConnection, key: &str) -> Result<()> {
    sqlx::query("DELETE FROM p_payments_ever_pay.refund_claim WHERE idempotency_key = $1")
        .bind(key)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// What every refund movement has returned on a flow so far: `(from captures, never taken)`.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn refunded_on_flow(conn: &mut PgConnection, flow: &str) -> Result<(i64, i64)> {
    let row = sqlx::query(
        "SELECT COALESCE(SUM(amount_minor) FILTER (WHERE charge_id <> ''), 0)::BIGINT AS taken,
                COALESCE(SUM(amount_minor) FILTER (WHERE charge_id = ''), 0)::BIGINT AS never
           FROM p_payments_ever_pay.refund WHERE flow_id = $1",
    )
    .bind(flow)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok((
        row.try_get("taken").map_err(upstream)?,
        row.try_get("never").map_err(upstream)?,
    ))
}

/// Records one refund leg.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_refund(
    conn: &mut PgConnection,
    key: &str,
    charge: &str,
    flow: &str,
    refund_id: Option<&str>,
    minor: i64,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.refund
             (idempotency_key, charge_id, flow_id, refund_id, amount_minor)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT DO NOTHING",
    )
    .bind(key)
    .bind(charge)
    .bind(flow)
    .bind(refund_id)
    .bind(minor)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

// ── deliveries ──────────────────────────────────────────────────────────────────────────────────

/// What recording a delivery decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claim {
    /// This caller holds it.
    Proceed,
    /// Already processed with this outcome.
    Replayed(String),
    /// Another handler holds it.
    InFlight,
}

/// A delivery about to be claimed.
#[derive(Debug, Clone, Copy)]
pub struct Delivery<'a> {
    /// The entity.
    pub entity: &'a str,
    /// `platform` | `payees`.
    pub audience: &'a str,
    /// `evt_…`
    pub event_id: &'a str,
    /// The event type.
    pub event_type: &'a str,
    /// The object it is about.
    pub object_id: Option<&'a str>,
    /// sha256 of the raw body.
    pub payload_digest: &'a str,
}

/// Records a delivery and claims it (the handler's first transaction).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn claim_delivery(
    conn: &mut PgConnection,
    delivery: Delivery<'_>,
    now: OffsetDateTime,
) -> Result<Claim> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.delivery
             (id, entity, audience, type, object_id, payload_digest)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(delivery.event_id)
    .bind(delivery.entity)
    .bind(delivery.audience)
    .bind(delivery.event_type)
    .bind(delivery.object_id)
    .bind(delivery.payload_digest)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    // `NOWAIT`: a second handler for one delivery learns at once that the first holds it.
    let row = sqlx::query(
        "SELECT processed_at, outcome, claimed_at
           FROM p_payments_ever_pay.delivery WHERE id = $1 FOR UPDATE NOWAIT",
    )
    .bind(delivery.event_id)
    .fetch_one(&mut *conn)
    .await;
    let row = match row {
        Ok(row) => row,
        Err(error) if error.to_string().contains("could not obtain lock") => {
            return Ok(Claim::InFlight);
        }
        Err(error) => return Err(upstream(error)),
    };
    let processed_at: Option<OffsetDateTime> = row.try_get("processed_at").map_err(upstream)?;
    if processed_at.is_some() {
        let outcome: Option<String> = row.try_get("outcome").map_err(upstream)?;
        return Ok(Claim::Replayed(
            outcome.unwrap_or_else(|| "processed".to_owned()),
        ));
    }
    let claimed_at: Option<OffsetDateTime> = row.try_get("claimed_at").map_err(upstream)?;
    if claimed_at.is_some_and(|at| now - at < time::Duration::seconds(DELIVERY_LEASE_SECONDS)) {
        return Ok(Claim::InFlight);
    }
    sqlx::query(
        "UPDATE p_payments_ever_pay.delivery SET claimed_at = $2, attempts = attempts + 1
          WHERE id = $1",
    )
    .bind(delivery.event_id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Claim::Proceed)
}

/// Marks a delivery processed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn finish_delivery(
    conn: &mut PgConnection,
    event_id: &str,
    outcome: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.delivery
            SET processed_at = $2, outcome = $3, claimed_at = NULL
          WHERE id = $1",
    )
    .bind(event_id)
    .bind(now)
    .bind(outcome)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Releases a delivery's claim without processing it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn release_delivery(conn: &mut PgConnection, event_id: &str, note: &str) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.delivery SET claimed_at = NULL, outcome = $2 WHERE id = $1",
    )
    .bind(event_id)
    .bind(note)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

// ── hosted sessions ─────────────────────────────────────────────────────────────────────────────

/// A hosted session as this rail recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedRow {
    /// `cs_…`
    pub session: String,
    /// `save_method` | `connect`.
    pub kind: String,
    /// `pyr_…` / `pye_…`.
    pub party_id: String,
    /// What the checkout prepared it for.
    pub amount_minor: Option<i64>,
    /// ISO code.
    pub currency: Option<String>,
    /// The checkout it serves.
    pub checkout_id: Option<String>,
    /// Set when the checkout abandoned it.
    pub voided: bool,
    /// Set when the page finished — or, for a saved card paying a checkout, when the buyer
    /// pressed Pay (`confirm_saved`).
    pub completed: bool,
    /// What the page produced, or, for a saved-card checkout, the card that pays it.
    pub payment: Option<String>,
}

/// Records a session the rail just created.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
#[expect(
    clippy::too_many_arguments,
    reason = "one session row: which, whose, of what kind, for how much, for which checkout"
)]
pub async fn record_session(
    conn: &mut PgConnection,
    session: &str,
    entity: &str,
    kind: &str,
    party_id: &str,
    amount_minor: Option<i64>,
    currency: Option<&str>,
    checkout_id: Option<&str>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.hosted
             (session, entity, kind, party_id, amount_minor, currency, checkout_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (session) DO NOTHING",
    )
    .bind(session)
    .bind(entity)
    .bind(kind)
    .bind(party_id)
    .bind(amount_minor)
    .bind(currency)
    .bind(checkout_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// A session by id.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn session(conn: &mut PgConnection, session: &str) -> Result<Option<HostedRow>> {
    let row = sqlx::query(
        "SELECT session, kind, party_id, amount_minor, currency, checkout_id,
                voided_at IS NOT NULL AS voided, completed_at IS NOT NULL AS completed, payment
           FROM p_payments_ever_pay.hosted WHERE session = $1",
    )
    .bind(session)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(HostedRow {
            session: row.try_get("session").map_err(upstream)?,
            kind: row.try_get("kind").map_err(upstream)?,
            party_id: row.try_get("party_id").map_err(upstream)?,
            amount_minor: row.try_get("amount_minor").map_err(upstream)?,
            currency: row.try_get("currency").map_err(upstream)?,
            checkout_id: row.try_get("checkout_id").map_err(upstream)?,
            voided: row.try_get("voided").map_err(upstream)?,
            completed: row.try_get("completed").map_err(upstream)?,
            payment: row.try_get("payment").map_err(upstream)?,
        })
    })
    .transpose()
}

/// The checkouts this payer's save-a-card pages serve, newest page first, at most `limit`.
///
/// Ever Pay's `payer.payment_method_saved` names the payer and not the page, so this is how its
/// delivery finds the checkouts to read back. Pages a checkout abandoned are left out; checkouts
/// already decided are not (the caller reads only the open ones), so a payer who opened more than
/// `limit` newer pages leaves the oldest to the sweep.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn payer_checkouts(
    conn: &mut PgConnection,
    payer: &str,
    limit: i64,
) -> Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT checkout_id FROM p_payments_ever_pay.hosted
          WHERE party_id = $1 AND kind = 'save_method'
            AND checkout_id IS NOT NULL AND voided_at IS NULL
          GROUP BY checkout_id
          ORDER BY MAX(created_at) DESC
          LIMIT $2",
    )
    .bind(payer)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)
}

/// The prefix of a saved-card reference: a checkout paid with a card the payer saved before, with
/// no page of its own. Its row lives beside the pages (kind `save_method`, the card in `payment`),
/// so everything that reads a checkout's page reads it too.
pub const SAVED_PREFIX: &str = "saved_";

/// Records a checkout that a card the payer saved before will pay: `id` starts with
/// [`SAVED_PREFIX`], `payment` is the card. Not yet confirmed: the buyer has not pressed Pay.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
#[expect(
    clippy::too_many_arguments,
    reason = "one row: which, whose, of what amount, for which checkout, with which card"
)]
pub async fn record_saved(
    conn: &mut PgConnection,
    id: &str,
    entity: &str,
    payer: &str,
    amount_minor: i64,
    currency: &str,
    checkout_id: Option<&str>,
    method: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.hosted
             (session, entity, kind, party_id, amount_minor, currency, checkout_id, payment)
         VALUES ($1, $2, 'save_method', $3, $4, $5, $6, $7)
         ON CONFLICT (session) DO NOTHING",
    )
    .bind(id)
    .bind(entity)
    .bind(payer)
    .bind(amount_minor)
    .bind(currency)
    .bind(checkout_id)
    .bind(method)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The buyer pressed Pay on a checkout a saved card pays: from here it is a commitment, as a
/// completed page is. `false` when `id` is no open saved-card row (unknown, voided, or a page).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn confirm_saved(conn: &mut PgConnection, id: &str, now: OffsetDateTime) -> Result<bool> {
    if !id.starts_with(SAVED_PREFIX) {
        return Ok(false);
    }
    let updated = sqlx::query(
        "UPDATE p_payments_ever_pay.hosted SET completed_at = COALESCE(completed_at, $2)
          WHERE session = $1 AND kind = 'save_method' AND voided_at IS NULL",
    )
    .bind(id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?
    .rows_affected();
    Ok(updated == 1)
}

/// Attaches the checkout a session serves (a session recorded before the checkout row existed).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_session_checkout(
    conn: &mut PgConnection,
    session: &str,
    checkout_id: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.hosted SET checkout_id = COALESCE(checkout_id, $2)
          WHERE session = $1",
    )
    .bind(session)
    .bind(checkout_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Records what a session produced.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn session_completed(
    conn: &mut PgConnection,
    session: &str,
    payment: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.hosted SET payment = $2, completed_at = COALESCE(completed_at, $3)
          WHERE session = $1",
    )
    .bind(session)
    .bind(payment)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Marks a session abandoned by its checkout.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn void_session(conn: &mut PgConnection, session: &str) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_ever_pay.hosted SET voided_at = COALESCE(voided_at, now())
          WHERE session = $1",
    )
    .bind(session)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Payee routing (spec 034 FR-026–FR-033 on the direct pipe; spec 034 FR-026a–FR-029c).
//
// The Stripe rail's shapes, over this schema's `party` rows of role `payee`. A route moves which
// payee's OWN account a workspace seller's flow is opened on; Ever holds no money either way.
// ---------------------------------------------------------------------------------------------

/// The grant kind of a workspace's own payee, connected by its owner (FR-027).
pub const GRANT_OWN: &str = "own";
/// The grant kind of an attached seller-of-record payee, registered by staff (FR-028).
pub const GRANT_SELLER_OF_RECORD: &str = "seller_of_record";

/// The payee party an account is charged on: its `account_payout` route when one is set, else its
/// own payee party (FR-029). `None` when it has neither.
///
/// The route is read first because a workspace-owned seller account has no payee party of its own —
/// it is paid on the payee its workspace routed it to — and a personal seller has no route, so its
/// answer is exactly what it was before routes existed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn payee_position(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
) -> Result<Option<String>> {
    if let Some(routed) = account_route(conn, entity, account_id).await? {
        return Ok(Some(routed));
    }
    Ok(party(conn, entity, Role::Payee, account_id)
        .await?
        .map(|row| row.party_id))
}

/// A payee staff registered as attachable by any workspace under its entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SellerOfRecordRow {
    /// The payee and its standing.
    pub payee: PartyRow,
    /// The name a workspace owner chooses it by.
    pub label: String,
    /// When staff registered it.
    pub registered_at: OffsetDateTime,
}

/// Registers the payee `holder_account_id` connected as a seller-of-record payee (FR-028).
///
/// Answers the payee party, or `None` when the holder has no payee party under the entity — staff
/// registers a payee that exists, never one it names by hand. A second registration renames it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn register_seller_of_record(
    conn: &mut PgConnection,
    entity: &str,
    holder_account_id: &str,
    label: &str,
    registered_by: &str,
    now: OffsetDateTime,
) -> Result<Option<String>> {
    let Some(payee) = party(conn, entity, Role::Payee, holder_account_id).await? else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.seller_of_record
             (entity, party_id, label, registered_by, registered_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (entity, party_id) DO UPDATE SET label = EXCLUDED.label",
    )
    .bind(entity)
    .bind(&payee.party_id)
    .bind(label.trim())
    .bind(registered_by)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Some(payee.party_id))
}

/// The party columns of `p` (a `party` row joined beside a grant or a registration).
macro_rules! joined_party_columns {
    () => {
        "p.account_id, p.party_id, p.can_receive, p.onboarding_complete, p.blocked_reason, \
         p.outstanding, p.last_read_at"
    };
}

/// Every seller-of-record payee registered under `entity`, oldest first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn sellers_of_record(
    conn: &mut PgConnection,
    entity: &str,
) -> Result<Vec<SellerOfRecordRow>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        joined_party_columns!(),
        ", s.label, s.registered_at
           FROM p_payments_ever_pay.seller_of_record s
           JOIN p_payments_ever_pay.party p
             ON p.entity = s.entity AND p.role = s.role AND p.party_id = s.party_id
          WHERE s.entity = $1
          ORDER BY s.registered_at, s.party_id"
    ))
    .bind(entity)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(SellerOfRecordRow {
                payee: party_row(row)?,
                label: row.try_get("label").map_err(upstream)?,
                registered_at: row.try_get("registered_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// One live grant of a payee to a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRow {
    /// The payee and its standing; `payee.account_id` is the account that connected it.
    pub payee: PartyRow,
    /// [`GRANT_OWN`] or [`GRANT_SELLER_OF_RECORD`].
    pub kind: String,
    /// The seller-of-record label, when it is one.
    pub label: Option<String>,
    /// When the workspace was granted it.
    pub granted_at: OffsetDateTime,
    /// How many of the workspace's accounts are routed to it.
    pub routed_accounts: i64,
}

/// Grants `workspace_id` the right to route its sellers to a payee. Idempotent: a live grant stays
/// as it is, whatever kind a repeat names.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure, including a payee with no `party` row.
pub async fn grant_payee(
    conn: &mut PgConnection,
    entity: &str,
    party_id: &str,
    workspace_id: &str,
    kind: &str,
    granted_by: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.payee_grant
             (entity, party_id, workspace_id, kind, granted_by, granted_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (entity, party_id, workspace_id) WHERE revoked_at IS NULL
         DO NOTHING",
    )
    .bind(entity)
    .bind(party_id)
    .bind(workspace_id)
    .bind(kind)
    .bind(granted_by)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The live grants of a workspace under `entity`, oldest first, each with its standing.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn workspace_grants(
    conn: &mut PgConnection,
    entity: &str,
    workspace_id: &str,
) -> Result<Vec<GrantRow>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        joined_party_columns!(),
        ", g.kind, g.granted_at, s.label,
                (SELECT count(*)
                   FROM p_payments_ever_pay.account_payout r
                   JOIN account a ON a.id = r.account_id
                  WHERE r.entity = g.entity AND r.party_id = g.party_id
                    AND a.workspace_id = g.workspace_id) AS routed
           FROM p_payments_ever_pay.payee_grant g
           JOIN p_payments_ever_pay.party p
             ON p.entity = g.entity AND p.role = g.role AND p.party_id = g.party_id
           LEFT JOIN p_payments_ever_pay.seller_of_record s
             ON s.entity = g.entity AND s.party_id = g.party_id
          WHERE g.entity = $1 AND g.workspace_id = $2 AND g.revoked_at IS NULL
          ORDER BY g.granted_at, g.party_id"
    ))
    .bind(entity)
    .bind(workspace_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(GrantRow {
                payee: party_row(row)?,
                kind: row.try_get("kind").map_err(upstream)?,
                label: row.try_get("label").map_err(upstream)?,
                granted_at: row.try_get("granted_at").map_err(upstream)?,
                routed_accounts: row.try_get("routed").map_err(upstream)?,
            })
        })
        .collect()
}

/// What revoking a grant decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevokeGrant {
    /// Revoked now.
    Revoked,
    /// The workspace held no live grant of it.
    NotGranted,
    /// Refused: this many of the workspace's accounts are still routed to it (FR-033).
    InUse(i64),
}

/// Revokes a workspace's grant of a payee — refused while any of its accounts is routed there.
///
/// The grant row is locked `FOR UPDATE`, and [`route_account`] locks it `FOR SHARE`, so a route
/// written concurrently either lands before the count (and refuses this) or waits and finds no
/// grant: no account is ever left routed to a payee its workspace no longer holds.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn revoke_grant(
    conn: &mut PgConnection,
    entity: &str,
    party_id: &str,
    workspace_id: &str,
    revoked_by: &str,
    now: OffsetDateTime,
) -> Result<RevokeGrant> {
    let live: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM p_payments_ever_pay.payee_grant
          WHERE entity = $1 AND party_id = $2 AND workspace_id = $3 AND revoked_at IS NULL
          FOR UPDATE",
    )
    .bind(entity)
    .bind(party_id)
    .bind(workspace_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    if live.is_none() {
        return Ok(RevokeGrant::NotGranted);
    }
    let routed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_payments_ever_pay.account_payout r
           JOIN account a ON a.id = r.account_id
          WHERE r.entity = $1 AND r.party_id = $2 AND a.workspace_id = $3",
    )
    .bind(entity)
    .bind(party_id)
    .bind(workspace_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    if routed > 0 {
        return Ok(RevokeGrant::InUse(routed));
    }
    sqlx::query(
        "UPDATE p_payments_ever_pay.payee_grant SET revoked_at = $5, revoked_by = $4
          WHERE entity = $1 AND party_id = $2 AND workspace_id = $3 AND revoked_at IS NULL",
    )
    .bind(entity)
    .bind(party_id)
    .bind(workspace_id)
    .bind(revoked_by)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(RevokeGrant::Revoked)
}

/// What routing an account decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteAccount {
    /// The account is routed there now; `changed` is false when it already was.
    Routed {
        /// Whether the route moved.
        changed: bool,
    },
    /// Refused: the workspace holds no live grant of that payee (FR-033).
    NotAttached,
}

/// Routes `account_id`'s sales to a payee its workspace holds a live grant of (FR-033).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn route_account(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
    workspace_id: &str,
    party_id: &str,
    set_by: &str,
    now: OffsetDateTime,
) -> Result<RouteAccount> {
    let granted: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM p_payments_ever_pay.payee_grant
          WHERE entity = $1 AND party_id = $2 AND workspace_id = $3 AND revoked_at IS NULL
          FOR SHARE",
    )
    .bind(entity)
    .bind(party_id)
    .bind(workspace_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    if granted.is_none() {
        return Ok(RouteAccount::NotAttached);
    }
    let before = account_route(conn, entity, account_id).await?;
    if before.as_deref() == Some(party_id) {
        return Ok(RouteAccount::Routed { changed: false });
    }
    sqlx::query(
        "INSERT INTO p_payments_ever_pay.account_payout
             (entity, account_id, party_id, set_by, set_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (entity, account_id) DO UPDATE SET
             party_id = EXCLUDED.party_id,
             set_by = EXCLUDED.set_by,
             set_at = EXCLUDED.set_at",
    )
    .bind(entity)
    .bind(account_id)
    .bind(party_id)
    .bind(set_by)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(RouteAccount::Routed { changed: true })
}

/// The payee party an account's sales are routed to, if a route is set.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn account_route(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT party_id FROM p_payments_ever_pay.account_payout
          WHERE entity = $1 AND account_id = $2",
    )
    .bind(entity)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// Whether `party_id` is a payee a sale by `account_id` could have been charged on: the account's
/// own payee, or a payee its workspace was EVER granted (a grant revoked since still counts).
///
/// On the direct pipe the money moves at capture, on the payee the route named THEN; a transfer
/// only reports it, later, after the route may have moved (spec 034 FR-029a). So a transfer whose
/// current route differs from the flow's payee is not a wrong destination when this holds — and
/// is still refused when it does not (a flow paid to a payee the seller never had).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn payee_reachable_for_account(
    conn: &mut PgConnection,
    entity: &str,
    party_id: &str,
    account_id: &str,
) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
                SELECT 1 FROM p_payments_ever_pay.party p
                 WHERE p.entity = $1 AND p.role = 'payee' AND p.party_id = $2 AND p.account_id = $3)
             OR EXISTS (
                SELECT 1 FROM p_payments_ever_pay.payee_grant g
                  JOIN account a ON a.workspace_id = g.workspace_id
                 WHERE g.entity = $1 AND g.party_id = $2 AND a.id = $3)",
    )
    .bind(entity)
    .bind(party_id)
    .bind(account_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}
