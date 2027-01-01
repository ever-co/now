// SPDX-License-Identifier: Apache-2.0
//! The `checkout_intent` row: the action-layer record of "somebody is paying for X".
//!
//! Every mutation here is a state transition a notification, the sweep or the worker decided;
//! none is reachable from a browser. The row lock (`lock`) is the serialisation point for two
//! deliveries about one payment, and every transition is written `WHERE state = …` so a
//! transition decided against a stale read updates nothing rather than clobbering a later one.

use ever_now_core::{Currency, EverNowError, Money, Result};
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// What a checkout is paying for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A bid for a seller's next slot.
    Bid,
    /// A rank claim on a daily board.
    Claim,
    /// The Account Activation SKU (D93).
    Activation,
    /// One offer of a fixed-price listing, at the seller's price (spec 037 FR-011).
    Purchase,
    /// The fee of an approved trial application (spec 040 FR-011).
    Trial,
}

impl Kind {
    /// The stored token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bid => "bid",
            Self::Claim => "claim",
            Self::Activation => "activation",
            Self::Purchase => "purchase",
            Self::Trial => "trial",
        }
    }

    /// Parses the stored token.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] for anything else.
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "bid" => Ok(Self::Bid),
            "claim" => Ok(Self::Claim),
            "activation" => Ok(Self::Activation),
            "purchase" => Ok(Self::Purchase),
            "trial" => Ok(Self::Trial),
            other => Err(EverNowError::invalid(format!(
                "unknown checkout kind `{other}`"
            ))),
        }
    }
}

/// Which lane moves the money (D1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    /// Authorise now, capture at win.
    Hold,
    /// Charge now, refund if displaced.
    Capture,
}

impl Lane {
    /// The stored token.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Capture => "capture",
        }
    }

    /// Parses the stored token.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] for anything else.
    pub fn parse(text: &str) -> Result<Self> {
        match text {
            "hold" => Ok(Self::Hold),
            "capture" => Ok(Self::Capture),
            other => Err(EverNowError::invalid(format!(
                "unknown checkout lane `{other}`"
            ))),
        }
    }
}

/// One checkout, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckoutRow {
    /// ULID.
    pub id: String,
    /// The token a browser presents to read the row.
    pub public_token: String,
    /// What is being paid for.
    pub kind: Kind,
    /// `element` or `hosted`.
    pub surface: String,
    /// Where it stands.
    pub state: String,
    /// The buyer's account, once known.
    pub account_id: Option<String>,
    /// The address collected at checkout, normalised.
    pub buyer_email: String,
    /// The bid's seller.
    pub seller: Option<String>,
    /// The claim's tag.
    pub tag: Option<String>,
    /// The claim's market.
    pub market: Option<String>,
    /// The claim's locale (`''` = unscoped).
    pub locale: String,
    /// The handle a signed-out claim wants.
    pub handle: Option<String>,
    /// The bid / claim amount.
    pub amount: Money,
    /// The buyer fee (D32).
    pub fee: Money,
    /// What the payer is charged.
    pub charged: Money,
    /// Which lane.
    pub lane: Lane,
    /// The merchant of record (D66).
    pub platform_entity: String,
    /// The rail.
    pub rail: String,
    /// `test` or `live`.
    pub rail_mode: String,
    /// The payment (element) or the page (hosted), as the rail knows it.
    pub rail_ref: Option<String>,
    /// The rail's payer object.
    pub rail_payer: Option<String>,
    /// What the browser needs to complete the payment.
    pub browser_credential: Option<String>,
    /// The caller's key.
    pub idempotency_key: String,
    /// The request's fingerprint.
    pub request_fingerprint: String,
    /// The terms version displayed.
    pub tos_version: String,
    /// The privacy version displayed.
    pub privacy_version: String,
    /// The disclosures version displayed.
    pub disclosures_version: String,
    /// What the checkout produced.
    pub domain_ref: Option<String>,
    /// Why it was refused.
    pub refusal_reason: Option<String>,
    /// The last payment failure, opaque text.
    pub last_failure: Option<String>,
    /// The refund movement a refused captured payment is returned through.
    pub refund_movement: Option<String>,
    /// Whether the booking minted the account.
    pub account_created: bool,
    /// Whether a sign-in link was queued.
    pub signin_link_sent: bool,
    /// When it was prepared.
    pub created_at: OffsetDateTime,
    /// When it was booked.
    pub booked_at: Option<OffsetDateTime>,
    /// When it last moved — what the sweep judges a stale `superseding` by.
    pub updated_at: OffsetDateTime,
    /// The application a trial's fee is paid for (spec 040 FR-011); `None` for every other kind.
    pub trial_application_id: Option<String>,
    /// A purchase's frozen quote (spec 037 FR-011): list price, hours or block, discount, price,
    /// buyer fee, total, currency and the start shown. `None` for every other kind.
    pub purchase_quote: Option<serde_json::Value>,
    /// The opaque `ref` the checkout was opened with (spec 033 FR-009), copied to the sale's
    /// `time.slot_won.engagement_ref`. Never rendered.
    pub engagement_ref: Option<String>,
    /// Where the buyer is offered the way back to (spec 043 FR-004): validated when the checkout
    /// was prepared, and offered only while its origin is still one of the deployment's.
    pub return_to: Option<String>,
}

/// The columns every read returns, in one place.
macro_rules! columns {
    () => {
        "id, public_token, kind, surface, state, account_id, buyer_email, seller, tag, market, \
         locale, handle, amount_minor, fee_minor, charged_minor, currency, lane, platform_entity, \
         rail, rail_mode, rail_ref, rail_payer, browser_credential, idempotency_key, \
         request_fingerprint, tos_version, privacy_version, disclosures_version, domain_ref, \
         refusal_reason, last_failure, refund_movement, account_created, signin_link_sent, \
         created_at, booked_at, updated_at, purchase_quote, engagement_ref, return_to, \
         trial_application_id"
    };
}

fn parse(row: &sqlx::postgres::PgRow) -> Result<CheckoutRow> {
    let currency = Currency::from_code(&row.try_get::<String, _>("currency").map_err(upstream)?)?;
    let money = |column: &str| -> Result<Money> {
        Ok(Money::from_minor(
            row.try_get::<i64, _>(column).map_err(upstream)?,
            currency,
        ))
    };
    Ok(CheckoutRow {
        id: row.try_get("id").map_err(upstream)?,
        public_token: row.try_get("public_token").map_err(upstream)?,
        kind: Kind::parse(&row.try_get::<String, _>("kind").map_err(upstream)?)?,
        surface: row.try_get("surface").map_err(upstream)?,
        state: row.try_get("state").map_err(upstream)?,
        account_id: row.try_get("account_id").map_err(upstream)?,
        buyer_email: row.try_get("buyer_email").map_err(upstream)?,
        seller: row.try_get("seller").map_err(upstream)?,
        tag: row.try_get("tag").map_err(upstream)?,
        market: row.try_get("market").map_err(upstream)?,
        locale: row.try_get("locale").map_err(upstream)?,
        handle: row.try_get("handle").map_err(upstream)?,
        amount: money("amount_minor")?,
        fee: money("fee_minor")?,
        charged: money("charged_minor")?,
        lane: Lane::parse(&row.try_get::<String, _>("lane").map_err(upstream)?)?,
        platform_entity: row.try_get("platform_entity").map_err(upstream)?,
        rail: row.try_get("rail").map_err(upstream)?,
        rail_mode: row.try_get("rail_mode").map_err(upstream)?,
        rail_ref: row.try_get("rail_ref").map_err(upstream)?,
        rail_payer: row.try_get("rail_payer").map_err(upstream)?,
        browser_credential: row.try_get("browser_credential").map_err(upstream)?,
        idempotency_key: row.try_get("idempotency_key").map_err(upstream)?,
        request_fingerprint: row.try_get("request_fingerprint").map_err(upstream)?,
        tos_version: row.try_get("tos_version").map_err(upstream)?,
        privacy_version: row.try_get("privacy_version").map_err(upstream)?,
        disclosures_version: row.try_get("disclosures_version").map_err(upstream)?,
        domain_ref: row.try_get("domain_ref").map_err(upstream)?,
        refusal_reason: row.try_get("refusal_reason").map_err(upstream)?,
        last_failure: row.try_get("last_failure").map_err(upstream)?,
        refund_movement: row.try_get("refund_movement").map_err(upstream)?,
        account_created: row.try_get("account_created").map_err(upstream)?,
        signin_link_sent: row.try_get("signin_link_sent").map_err(upstream)?,
        created_at: row.try_get("created_at").map_err(upstream)?,
        booked_at: row.try_get("booked_at").map_err(upstream)?,
        updated_at: row.try_get("updated_at").map_err(upstream)?,
        purchase_quote: row.try_get("purchase_quote").map_err(upstream)?,
        trial_application_id: row.try_get("trial_application_id").map_err(upstream)?,
        engagement_ref: row.try_get("engagement_ref").map_err(upstream)?,
        return_to: row.try_get("return_to").map_err(upstream)?,
    })
}

/// A checkout about to be written.
#[derive(Debug, Clone)]
pub struct NewCheckout {
    /// ULID.
    pub id: String,
    /// The read token.
    pub public_token: String,
    /// What is being paid for.
    pub kind: Kind,
    /// The buyer's account, when signed in.
    pub account_id: Option<String>,
    /// The address collected, normalised.
    pub buyer_email: String,
    /// The bid's seller.
    pub seller: Option<String>,
    /// The claim's tag.
    pub tag: Option<String>,
    /// The claim's market.
    pub market: Option<String>,
    /// The claim's locale.
    pub locale: String,
    /// The handle a signed-out claim wants.
    pub handle: Option<String>,
    /// The amount.
    pub amount: Money,
    /// The fee.
    pub fee: Money,
    /// The buyer's month-to-date volume the fee was priced from (D115, FR-004); `None` for a
    /// checkout with no fee schedule behind it (a claim, activation).
    pub fee_basis_minor: Option<i64>,
    /// The calendar month that volume is from.
    pub fee_month: Option<time::Date>,
    /// What the payer is charged.
    pub charged: Money,
    /// The lane.
    pub lane: Lane,
    /// The entity.
    pub platform_entity: String,
    /// The rail.
    pub rail: String,
    /// `test` or `live`.
    pub rail_mode: String,
    /// The payment.
    pub rail_ref: String,
    /// The rail's payer object.
    pub rail_payer: Option<String>,
    /// What the browser needs.
    pub browser_credential: String,
    /// The caller's key.
    pub idempotency_key: String,
    /// The request's fingerprint.
    pub request_fingerprint: String,
    /// The terms version displayed.
    pub tos_version: String,
    /// The privacy version displayed.
    pub privacy_version: String,
    /// The disclosures version displayed.
    pub disclosures_version: String,
    /// Where the request came from.
    pub client_ip: Option<String>,
    /// A purchase's frozen quote (spec 037 FR-011); `None` for every other kind.
    pub purchase_quote: Option<serde_json::Value>,
    /// The application a trial's fee is paid for (spec 040 FR-011); `None` for every other kind.
    pub trial_application_id: Option<String>,
    /// The opaque `ref` (spec 033 FR-009), already checked.
    pub engagement_ref: Option<String>,
    /// The way back (spec 043 FR-004), already validated.
    pub return_to: Option<String>,
}

/// Writes a prepared checkout. `Ok(false)` when the key was already taken by a concurrent
/// preparation — the caller answers from the stored row.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn insert(conn: &mut PgConnection, new: &NewCheckout) -> Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO checkout_intent
             (id, public_token, kind, account_id, buyer_email, seller, tag, market, locale, handle,
              amount_minor, fee_minor, charged_minor, currency, lane, platform_entity, rail,
              rail_mode, rail_ref, rail_payer, browser_credential, idempotency_key,
              request_fingerprint, tos_version, privacy_version, disclosures_version, client_ip,
              fee_basis_minor, fee_month, purchase_quote, engagement_ref, return_to,
              trial_application_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                 $19, $20, $21, $22, $23, $24, $25, $26, $27, $28, $29, $30, $31, $32, $33)
         ON CONFLICT (idempotency_key) DO NOTHING
         RETURNING id",
    )
    .bind(&new.id)
    .bind(&new.public_token)
    .bind(new.kind.as_str())
    .bind(&new.account_id)
    .bind(&new.buyer_email)
    .bind(&new.seller)
    .bind(&new.tag)
    .bind(&new.market)
    .bind(&new.locale)
    .bind(&new.handle)
    .bind(new.amount.minor())
    .bind(new.fee.minor())
    .bind(new.charged.minor())
    .bind(new.amount.currency().code())
    .bind(new.lane.as_str())
    .bind(&new.platform_entity)
    .bind(&new.rail)
    .bind(&new.rail_mode)
    .bind(&new.rail_ref)
    .bind(&new.rail_payer)
    .bind(&new.browser_credential)
    .bind(&new.idempotency_key)
    .bind(&new.request_fingerprint)
    .bind(&new.tos_version)
    .bind(&new.privacy_version)
    .bind(&new.disclosures_version)
    .bind(&new.client_ip)
    .bind(new.fee_basis_minor)
    .bind(new.fee_month)
    .bind(&new.purchase_quote)
    .bind(&new.engagement_ref)
    .bind(&new.return_to)
    .bind(&new.trial_application_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(inserted.is_some())
}

/// Reads a checkout by id, without locking.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn by_id(conn: &mut PgConnection, id: &str) -> Result<Option<CheckoutRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM checkout_intent WHERE id = $1"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(parse).transpose()
}

/// Locks a checkout for the rest of the transaction — the serialisation point for two
/// deliveries about one payment.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn lock(conn: &mut PgConnection, id: &str) -> Result<Option<CheckoutRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM checkout_intent WHERE id = $1 FOR UPDATE"
    ))
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(parse).transpose()
}

/// The engagement `ref` of the booked bid checkout `buyer` placed on `seller` under `key`, or
/// `None` — what an auction close copies onto the sale it writes long after the booking (spec 033).
///
/// All three must match. The key alone is unique, but a bid placed straight on the API is keyed by
/// whatever its caller typed, and a key somebody else spent on a checkout must not lend that
/// checkout's `ref` to a stranger's sale.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn bid_engagement_ref(
    conn: &mut PgConnection,
    key: &str,
    buyer: &str,
    seller: &str,
) -> Result<Option<String>> {
    let found: Option<Option<String>> = sqlx::query_scalar(
        "SELECT engagement_ref FROM checkout_intent
          WHERE idempotency_key = $1 AND account_id = $2 AND seller = $3
            AND kind = 'bid' AND state = 'booked'",
    )
    .bind(key)
    .bind(buyer)
    .bind(seller)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(found.flatten())
}

/// What opens the receipt of one booked purchase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptLink {
    /// The key the purchase was made under.
    pub idempotency_key: String,
    /// Who sold it.
    pub seller: String,
    /// The checkout, which is the receipt's id.
    pub checkout_id: String,
    /// Its read token. Only for the buyer.
    pub token: String,
}

/// The receipts of `buyer`'s booked purchases made under `keys`.
///
/// The buyer is part of the question and not a filter for the caller to remember: a purchase placed
/// straight on the API is keyed by whatever its caller typed, and typing a key somebody else's
/// checkout used must not open that checkout's receipt. Compare the seller too.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn receipt_links(
    conn: &mut PgConnection,
    buyer: &str,
    keys: &[String],
) -> Result<Vec<ReceiptLink>> {
    let rows: Vec<(String, String, String, String)> = sqlx::query_as(
        "SELECT idempotency_key, seller, id, public_token FROM checkout_intent
          WHERE idempotency_key = ANY($1) AND account_id = $2 AND state = 'booked'
            AND kind IN ('bid', 'purchase') AND seller IS NOT NULL",
    )
    .bind(keys)
    .bind(buyer)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(rows
        .into_iter()
        .map(
            |(idempotency_key, seller, checkout_id, token)| ReceiptLink {
                idempotency_key,
                seller,
                checkout_id,
                token,
            },
        )
        .collect())
}

/// Reads a checkout by the caller's key.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn by_key(conn: &mut PgConnection, key: &str) -> Result<Option<CheckoutRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM checkout_intent WHERE idempotency_key = $1"
    ))
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(parse).transpose()
}

/// Reads the checkout a rail object belongs to.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn by_rail_ref(
    conn: &mut PgConnection,
    rail: &str,
    rail_ref: &str,
) -> Result<Option<CheckoutRow>> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM checkout_intent WHERE rail = $1 AND rail_ref = $2 LIMIT 1"
    ))
    .bind(rail)
    .bind(rail_ref)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.as_ref().map(parse).transpose()
}

/// The key the per-address preparation limit counts over.
///
/// `ever_now_auth::normalise_email` is `trim().to_lowercase()` and nothing else, which is right
/// for IDENTITY — `a+work@x.com` and `a@x.com` are the same person only if their provider says
/// so, and Ever Now must not decide that on their behalf. It is wrong for a LIMIT: sub-addressing
/// gives one attacker an unbounded supply of distinct keys, so "five checkouts per address per
/// fifteen minutes" counted addresses rather than people.
///
/// So the rate key strips a `+tag` from the local part, and ONLY the rate key does. Nothing about
/// the account, the booking or D86's contact disclosure is affected. The same expression is
/// indexed in `20260903120000_checkout_hardening.sql`; if one changes the other must.
#[must_use]
pub fn rate_key(email: &str) -> String {
    let Some((local, domain)) = email.split_once('@') else {
        return email.to_owned();
    };
    let stem = local.split_once('+').map_or(local, |(head, _)| head);
    format!("{stem}@{domain}")
}

/// How many checkouts an address prepared since `since` — the per-address limit's input.
///
/// Counted over [`rate_key`], not over the stored address: see that function for why.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn recent_by_email(
    conn: &mut PgConnection,
    email: &str,
    since: OffsetDateTime,
) -> Result<i64> {
    sqlx::query_scalar(
        r"SELECT count(*)::bigint FROM checkout_intent
          WHERE regexp_replace(buyer_email, '\+[^@]*@', '@') = $1 AND created_at > $2",
    )
    .bind(rate_key(email))
    .bind(since)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// How many checkouts an origin prepared since `since`.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn recent_by_ip(conn: &mut PgConnection, ip: &str, since: OffsetDateTime) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*)::bigint FROM checkout_intent WHERE client_ip = $1 AND created_at > $2",
    )
    .bind(ip)
    .bind(since)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// Is a claim's handle held by ANOTHER buyer's in-flight checkout? A pending claim intent naming
/// `handle`, created since `since` (the hold window), by an address other than `buyer_email`.
///
/// This is the 15-minute handle hold (spec 007 US3, the soft-hold): a claim intent takes a hold on
/// the handle it wants for the pending window, so a second, unrelated guest cannot start paying for
/// the same handle while the first is mid-checkout — the failure this closes is TWO pending intents
/// for one handle, both able to pay, the loser charged for a name they can never get. The hold is
/// keyed on the exact handle, and released by time (`created_at <= since`) or by the intent leaving
/// `pending`, whichever comes first — the account-uniqueness constraint remains the final arbiter
/// at booking.
///
/// The buyer's OWN address is excluded, so the same person may retry (a replay under the same key,
/// or a fresh key) without being blocked by the hold they themselves placed. Only `pending` counts:
/// a `superseding` row is a hosted fallback the same buyer is completing, and a booked/refused/
/// expired one is settled and holds nothing.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn handle_held_by_other(
    conn: &mut PgConnection,
    handle: &str,
    buyer_email: &str,
    since: OffsetDateTime,
) -> Result<bool> {
    let held: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM checkout_intent
              WHERE kind = 'claim' AND state = 'pending'
                AND handle = $1 AND buyer_email <> $2 AND created_at > $3
         )",
    )
    .bind(handle)
    .bind(buyer_email)
    .bind(since)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(held)
}

/// Open checkouts older than `cutoff`, oldest first — the sweep's working set.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn open_older_than(
    conn: &mut PgConnection,
    cutoff: OffsetDateTime,
    limit: i64,
) -> Result<Vec<CheckoutRow>> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM checkout_intent
          WHERE state IN ('pending', 'superseding', 'refused') AND created_at < $1
          ORDER BY created_at LIMIT $2"
    ))
    .bind(cutoff)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter().map(parse).collect()
}

/// A booking's outcome, written in the transaction that booked it.
#[derive(Debug, Clone)]
pub struct Booked<'a> {
    /// What was produced (auction id, slot id, board key, account id).
    pub domain_ref: &'a str,
    /// The account it was booked under.
    pub account_id: &'a str,
    /// Whether this booking minted it.
    pub account_created: bool,
    /// Whether a sign-in link was queued.
    pub signin_link_sent: bool,
    /// The payment, when it changed (a hosted page's payment replacing the page reference).
    pub rail_ref: Option<&'a str>,
}

/// Moves a checkout to `booked`. Returns `false` when the row was no longer bookable (a
/// concurrent transition won) — the caller must then not apply the booking's effects.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_booked(
    conn: &mut PgConnection,
    id: &str,
    booked: &Booked<'_>,
    now: OffsetDateTime,
) -> Result<bool> {
    let updated = sqlx::query(
        "UPDATE checkout_intent SET
             state = 'booked', domain_ref = $2, account_id = $3, account_created = $4,
             signin_link_sent = $5, rail_ref = COALESCE($6, rail_ref),
             accepted_at = $7, authorized_at = COALESCE(authorized_at, $7), booked_at = $7,
             updated_at = $7
         WHERE id = $1 AND state IN ('pending', 'superseding')",
    )
    .bind(id)
    .bind(booked.domain_ref)
    .bind(booked.account_id)
    .bind(booked.account_created)
    .bind(booked.signin_link_sent)
    .bind(booked.rail_ref)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    let moved = updated.rows_affected() == 1;
    // A booked checkout's window hold has done its job: the sale converted it, or the bid went to
    // a round that holds its own. Anything still held under its key is released (FR-040).
    if moved {
        release_operator_hold(conn, id, now).await?;
    }
    Ok(moved)
}

/// Moves a checkout to a refusal state (`refused` for a hold being voided, `refunding` for a
/// captured payment being returned).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_refused(
    conn: &mut PgConnection,
    id: &str,
    state: &str,
    reason: &str,
    account_id: Option<&str>,
    refund_movement: Option<&str>,
    now: OffsetDateTime,
) -> Result<bool> {
    let updated = sqlx::query(
        "UPDATE checkout_intent SET
             state = $2, refusal_reason = $3, account_id = COALESCE($4, account_id),
             refund_movement = COALESCE($5, refund_movement), closed_at = $6, updated_at = $6
         WHERE id = $1 AND state IN ('pending', 'superseding')",
    )
    .bind(id)
    .bind(state)
    .bind(reason)
    .bind(account_id)
    .bind(refund_movement)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    let moved = updated.rows_affected() == 1;
    if moved {
        release_operator_hold(conn, id, now).await?;
    }
    Ok(moved)
}

/// Moves a checkout between the states a rail fact drives after booking or refusal, guarded on
/// the state it must be in.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn transition(
    conn: &mut PgConnection,
    id: &str,
    from: &[&str],
    to: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    use sqlx::Acquire as _;
    // One transaction (a savepoint inside a caller's): a state that moved without its hold being
    // released would never be retried, because the retry would find the state already moved.
    let mut tx = conn.begin().await.map_err(upstream)?;
    let updated = sqlx::query(
        "UPDATE checkout_intent SET state = $2, closed_at = COALESCE(closed_at, $3), updated_at = $3
          WHERE id = $1 AND state = ANY($4)",
    )
    .bind(id)
    .bind(to)
    .bind(now)
    .bind(from)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    let moved = updated.rows_affected() == 1;
    // A checkout that will never book gives back the operator window it held (spec 034 FR-040).
    // Every state move goes through here or through `mark_booked` / `mark_refused`, which release
    // too.
    if moved && RELEASES_HOLD.contains(&to) {
        release_operator_hold(&mut tx, id, now).await?;
    }
    tx.commit().await.map_err(upstream)?;
    Ok(moved)
}

/// The states in which a checkout will never book, so its operator hold is released.
const RELEASES_HOLD: &[&str] = &["expired", "canceled", "voided", "refused", "refunding"];

/// Releases the operator-window hold a buy-now checkout took at preparation, if it took one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn release_operator_hold(
    conn: &mut PgConnection,
    id: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let key: Option<String> =
        sqlx::query_scalar("SELECT idempotency_key FROM checkout_intent WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(upstream)?;
    if let Some(key) = key {
        ever_now_plugin_auction::operator::release(
            conn,
            ever_now_plugin_auction::operator::Holder::Checkout(&key),
            now,
        )
        .await?;
    }
    Ok(())
}

/// Records a payment failure, leaving the checkout pending so the buyer may retry.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_failure(conn: &mut PgConnection, id: &str, failure: &str) -> Result<()> {
    record_failure(conn, id, failure).await.map(|_| ())
}

/// Records a payment failure and answers how many this checkout has now had.
///
/// The count is what makes a cap possible. Without it a checkout is an unlimited card-testing
/// rig: the rail happily accepts confirmation after confirmation on one prepared payment, and
/// every limit this crate has is on PREPARING one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_failure(conn: &mut PgConnection, id: &str, failure: &str) -> Result<i32> {
    let count: Option<i32> = sqlx::query_scalar(
        "UPDATE checkout_intent
            SET last_failure = $2, failed_attempts = failed_attempts + 1, updated_at = now()
          WHERE id = $1 AND state IN ('pending', 'superseding')
      RETURNING failed_attempts",
    )
    .bind(id)
    .bind(failure)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(count.unwrap_or(0))
}

/// Flips `refunding` to `refunded` for the checkout whose refund movement the worker just saw
/// settle. Called by the worker, never by a delivery.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn refund_settled(
    conn: &mut PgConnection,
    refund_movement: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let updated = sqlx::query(
        "UPDATE checkout_intent SET state = 'refunded', updated_at = $2
          WHERE refund_movement = $1 AND state = 'refunding'",
    )
    .bind(refund_movement)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(updated.rows_affected() > 0)
}

/// Moves a checkout to the hosted surface: the page is now the rail reference.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_hosted(
    conn: &mut PgConnection,
    id: &str,
    session: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let updated = sqlx::query(
        "UPDATE checkout_intent SET
             state = 'pending', surface = 'hosted', rail_ref = $2, browser_credential = NULL,
             updated_at = $3
          WHERE id = $1 AND state = 'superseding'",
    )
    .bind(id)
    .bind(session)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(updated.rows_affected() == 1)
}

/// Replaces the rail reference (a hosted page's payment replacing the page).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_rail_ref(conn: &mut PgConnection, id: &str, rail_ref: &str) -> Result<()> {
    sqlx::query("UPDATE checkout_intent SET rail_ref = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(rail_ref)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}
