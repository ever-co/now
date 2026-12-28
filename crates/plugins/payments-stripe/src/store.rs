// SPDX-License-Identifier: Apache-2.0
//! The plugin's own schema, queried by the plugin: payer and payee mappings, delivery replay
//! guard, hosted-session mapping.
//!
//! Every function takes `&mut PgConnection` for the reason every store in this workspace does —
//! the caller composes it into the transaction that needs it. The composition root invokes these;
//! the rail object itself never holds a pool ("the rail maps them to whatever it needs in its own
//! schema", and the schema is here).
//!
//! Stripe identifiers are strings here and nowhere above: `cus_`, `pm_`, `acct_`, `cs_`, `evt_`.
//! What leaves this module is an opaque [`RailRef`] or a plain fact.

use ever_now_core::{EverNowError, Result};
use ever_now_payments_api::PayeeStanding;
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// Every account that has paid with a given card, within one entity.
///
/// The first input FR-040 allows for deciding two accounts are one party: *"shared payment
/// instrument"*. The query is keyed on the card's peppered identity rather than the `pm_…` id, because
/// the id is per-customer — the same plastic saved by two accounts has two of them, and a lookup
/// keyed on it would answer "nobody else" for the exact case it exists to find.
///
/// # Why a blank fingerprint can never match
///
/// `digest` is `&str`, not `Option<&str>`, and the statement excludes NULLs. A caller holding
/// an unknown identity has nothing to ask about, and the type says so rather than letting a `None`
/// travel into a query where `fingerprint IS NOT DISTINCT FROM NULL` would quietly return every
/// account whose card was never recorded — a linkage engine that groups all its ignorance into one
/// enormous false party. Unknown is unknown; it is neither a match nor a distinctness.
///
/// One account always appears in its own answer. Callers asking "who else" subtract themselves;
/// the query does not, because a set that silently omits its subject cannot tell a caller whether
/// the card is on file at all.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn accounts_sharing_card(
    conn: &mut PgConnection,
    entity: &str,
    digest: &str,
) -> Result<Vec<String>> {
    let rows = sqlx::query(
        "SELECT DISTINCT account_id FROM p_payments_stripe.instrument
          WHERE entity = $1 AND instrument_digest IS NOT NULL AND instrument_digest = $2
          ORDER BY account_id",
    )
    .bind(entity)
    .bind(digest)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(rows.iter().map(|row| row.get::<String, _>(0)).collect())
}

/// Which `(seller, buyer)` pairs hold the same card — FR-040's linkage, for a whole board page.
///
/// # One statement, not a lookup then a comparison
///
/// The sellers' cards and the buyers' cards are joined on the digest inside the database, so what
/// comes back is the answer rather than the material for one. Doing it in two reads would mean
/// carrying a list of sellers' card identities up into a crate that has no business holding them:
/// the digests are not the provider's identifier, but they are still the key this deployment links
/// people by, and the fewer places they exist the better.
///
/// One statement for a whole board page, too. Asking per seller would be twenty-five reads on the
/// most-visited page in the product, and a rule that makes the home page slower every time it is
/// enforced is a rule somebody eventually proposes enforcing less often.
///
/// # Why NULL digests cannot match
///
/// `IS NOT NULL` on the seller's side, and the join is an equality — so a row with no recorded
/// identity matches nothing, including another row with no recorded identity. That is the whole of
/// the rule stated once: unknown is neither a match nor a distinctness, and a linkage engine that
/// grouped its own ignorance would report every historic instrument as one enormous party.
///
/// # The seller appears in their own answer only if they bought from themselves
///
/// The query does not exclude the seller's own account, and that is deliberate: a seller whose
/// account also appears in `buyers` HAS bought their own time, which is the case FR-041 is about.
/// Filtering them out here would hide the most direct form of the thing being caught.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure — never an empty set, which a caller would read as
/// "nobody is linked" and credit accordingly.
pub async fn parties_sharing_a_card(
    conn: &mut PgConnection,
    entity: &str,
    sellers: &[String],
    buyers: &[String],
) -> Result<Vec<(String, String)>> {
    if sellers.is_empty() || buyers.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(
        "SELECT DISTINCT a.handle, b.account_id
           FROM p_payments_stripe.instrument s
           JOIN account a
             ON a.id = s.account_id AND a.handle = ANY($2)
           JOIN p_payments_stripe.instrument b
             ON b.entity = s.entity
            AND b.instrument_digest = s.instrument_digest
          WHERE s.entity = $1
            AND s.instrument_digest IS NOT NULL
            AND b.account_id = ANY($3)",
    )
    .bind(entity)
    .bind(sellers)
    .bind(buyers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(rows
        .iter()
        .map(|row| (row.get::<String, _>(0), row.get::<String, _>(1)))
        .collect())
}

/// How long a delivery may be claimed before another handler may take it over.
///
/// Longer than one read-back at the rail (hundreds of milliseconds) and shorter than Stripe's
/// first retry (minutes), so an in-flight delivery is never run twice and a crashed one is not
/// wedged for long.
pub const DELIVERY_LEASE_SECONDS: i64 = 60;

/// What recording a delivery decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryClaim {
    /// This caller holds the delivery and should process it.
    Proceed {
        /// How many handlers have begun this delivery, this one included.
        attempts: i32,
    },
    /// The delivery was already processed; answer `200 replay` and do nothing.
    Replayed {
        /// The outcome recorded then.
        outcome: String,
    },
    /// Another handler holds the lease; answer so the rail retries later.
    InFlight,
}

/// What a delivery says about itself: the identity the replay guard keys on, and the few fields
/// worth keeping. The raw body is deliberately not among them — only its digest (§5.7).
#[derive(Debug, Clone, Copy)]
pub struct Delivery<'a> {
    /// The platform entity the endpoint belongs to (D66).
    pub entity: &'a str,
    /// `platform` or `payees` — the two endpoints sign with different secrets.
    pub audience: &'a str,
    /// The rail's event id; the primary key, and so the replay guard.
    pub event_id: &'a str,
    /// The rail's event type, for the audit trail.
    pub event_type: &'a str,
    /// The object the event is about, when it names one.
    pub object_id: Option<&'a str>,
    /// SHA-256 of the raw bytes that were verified.
    pub payload_digest: &'a str,
}

/// Records a delivery and claims it, in the caller's transaction (tx1 of the handler).
///
/// Insert-or-find, then lock the row: a redelivery of a processed event answers as a replay; one
/// arriving while the first handler is mid-flight (the lease is live) is told to come back; a
/// crashed handler's lease expires and the next delivery takes over.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn claim_delivery(
    conn: &mut PgConnection,
    delivery: Delivery<'_>,
    now: OffsetDateTime,
) -> Result<DeliveryClaim> {
    let Delivery {
        entity,
        audience,
        event_id,
        event_type,
        object_id,
        payload_digest,
    } = delivery;
    sqlx::query(
        "INSERT INTO p_payments_stripe.event (id, entity, audience, type, object_id, payload_digest)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(event_id)
    .bind(entity)
    .bind(audience)
    .bind(event_type)
    .bind(object_id)
    .bind(payload_digest)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;

    // `NOWAIT`: two handlers for one delivery must not queue behind each other; the second learns
    // at once that the first holds the row and answers "later".
    let row = sqlx::query(
        "SELECT processed_at, outcome, claimed_at, attempts
           FROM p_payments_stripe.event WHERE id = $1 FOR UPDATE NOWAIT",
    )
    .bind(event_id)
    .fetch_one(&mut *conn)
    .await;
    let row = match row {
        Ok(row) => row,
        Err(error) if error.to_string().contains("could not obtain lock") => {
            return Ok(DeliveryClaim::InFlight);
        }
        Err(error) => return Err(upstream(error)),
    };
    let processed_at: Option<OffsetDateTime> = row.try_get("processed_at").map_err(upstream)?;
    if processed_at.is_some() {
        let outcome: Option<String> = row.try_get("outcome").map_err(upstream)?;
        return Ok(DeliveryClaim::Replayed {
            outcome: outcome.unwrap_or_else(|| "processed".to_owned()),
        });
    }
    let claimed_at: Option<OffsetDateTime> = row.try_get("claimed_at").map_err(upstream)?;
    if claimed_at.is_some_and(|at| now - at < time::Duration::seconds(DELIVERY_LEASE_SECONDS)) {
        return Ok(DeliveryClaim::InFlight);
    }
    let attempts: i32 = sqlx::query_scalar(
        "UPDATE p_payments_stripe.event
            SET claimed_at = $2, attempts = attempts + 1
          WHERE id = $1
      RETURNING attempts",
    )
    .bind(event_id)
    .bind(now)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(DeliveryClaim::Proceed { attempts })
}

/// Marks a delivery processed with its outcome, releasing the lease (tx2 of the handler).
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
        "UPDATE p_payments_stripe.event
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

/// Releases a delivery's lease without processing it, so the next delivery may take it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn release_delivery(conn: &mut PgConnection, event_id: &str, note: &str) -> Result<()> {
    sqlx::query("UPDATE p_payments_stripe.event SET claimed_at = NULL, outcome = $2 WHERE id = $1")
        .bind(event_id)
        .bind(note)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// One account's payer mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomerRow {
    /// `cus_…`
    pub customer: String,
    /// `pm_…`, once an instrument is on file.
    pub default_payment_method: Option<String>,
    /// D93's off-session consent, once captured.
    pub mandate_accepted_at: Option<OffsetDateTime>,
}

/// The payer mapping for an account under an entity.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn customer_for_account(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
) -> Result<Option<CustomerRow>> {
    let row = sqlx::query(
        "SELECT customer, default_payment_method, mandate_accepted_at
           FROM p_payments_stripe.customer WHERE entity = $1 AND account_id = $2",
    )
    .bind(entity)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        Ok(CustomerRow {
            customer: row.try_get("customer").map_err(upstream)?,
            default_payment_method: row.try_get("default_payment_method").map_err(upstream)?,
            mandate_accepted_at: row.try_get("mandate_accepted_at").map_err(upstream)?,
        })
    })
    .transpose()
}

/// The customer created for an address before it had an account, if any.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn customer_pending(
    conn: &mut PgConnection,
    entity: &str,
    email: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT customer FROM p_payments_stripe.customer_pending WHERE entity = $1 AND email = $2",
    )
    .bind(entity)
    .bind(email)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// Remembers the customer created for an address with no account yet. First one wins: two
/// concurrent signed-out checkouts for one address converge on one customer.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remember_pending_customer(
    conn: &mut PgConnection,
    entity: &str,
    email: &str,
    customer: &str,
) -> Result<String> {
    sqlx::query(
        "INSERT INTO p_payments_stripe.customer_pending (entity, email, customer)
         VALUES ($1, $2, $3) ON CONFLICT (entity, email) DO NOTHING",
    )
    .bind(entity)
    .bind(email)
    .bind(customer)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    customer_pending(conn, entity, email)
        .await?
        .ok_or_else(|| EverNowError::internal("pending customer vanished between insert and read"))
}

/// Upserts an account's payer mapping.
///
/// `COALESCE` keeps an instrument and a mandate already on file when the caller has none to add;
/// a mandate, once captured, is never un-captured by a later purchase that did not ask.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remember_customer(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
    customer: &str,
    payment_method: Option<&str>,
    mandate_accepted_at: Option<OffsetDateTime>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_stripe.customer
             (entity, account_id, customer, default_payment_method, mandate_accepted_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (entity, account_id) DO UPDATE SET
             customer = EXCLUDED.customer,
             default_payment_method = COALESCE(EXCLUDED.default_payment_method,
                                               p_payments_stripe.customer.default_payment_method),
             mandate_accepted_at = COALESCE(p_payments_stripe.customer.mandate_accepted_at,
                                            EXCLUDED.mandate_accepted_at),
             updated_at = now()",
    )
    .bind(entity)
    .bind(account_id)
    .bind(customer)
    .bind(payment_method)
    .bind(mandate_accepted_at)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Records an instrument the rail charged for an account, and the card behind it.
///
/// `digest` is the rail's PEPPERED digest of the card's identity — stable across customers, which
/// is the input D10's wash-trade defences need and the thing the `pm_…` id cannot be, because that
/// id is per-customer and the same card saved by two accounts has two of them.
///
/// 🛑 It is a digest and not the provider's own fingerprint, and that is a requirement rather than
/// a preference: FR-043 forbids storing a reusable provider identifier, and Stripe's fingerprint is
/// one. The peppering happens inside the rail, at the boundary where the raw value is produced, so
/// nothing below that line has ever held it — see `rail::instrument_digest`.
///
/// `None` is a real answer (an unexpanded charge, a non-card method, a deployment with no pepper)
/// and means UNKNOWN, never "distinct".
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remember_instrument(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
    customer: &str,
    payment_method: &str,
    digest: Option<&str>,
) -> Result<()> {
    // `DO UPDATE` on the digest rather than `DO NOTHING`, and only ever to FILL it.
    //
    // The same instrument is remembered on every charge it makes, and the first of those may have
    // arrived without an expanded charge — so a `DO NOTHING` would pin the row at the first
    // observation and a card whose identity we learned on the second payment would stay unknown
    // for ever. `COALESCE(existing, excluded)` fills a blank and never overwrites a value: a digest
    // that CHANGED for one payment method is not a correction, it is a contradiction, and quietly
    // taking the newer one would let a later charge erase the evidence an earlier one established.
    sqlx::query(
        "INSERT INTO p_payments_stripe.instrument
             (entity, account_id, payment_method, customer, instrument_digest)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (entity, payment_method) DO UPDATE
            SET instrument_digest = COALESCE(
                    p_payments_stripe.instrument.instrument_digest, excluded.instrument_digest)",
    )
    .bind(entity)
    .bind(account_id)
    .bind(payment_method)
    .bind(customer)
    .bind(digest)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The instrument the worker charges an account with off-session: `(customer, payment method)`.
///
/// `None` when the account has no mandate — D93 makes the mandate the permission, and an
/// instrument on file without one is not chargeable.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn default_instrument(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
) -> Result<Option<(String, String)>> {
    let row = customer_for_account(conn, entity, account_id).await?;
    Ok(row.and_then(|row| {
        let mandate = row.mandate_accepted_at?;
        let _ = mandate;
        row.default_payment_method.map(|pm| (row.customer, pm))
    }))
}

/// One account's payee mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayeeRow {
    /// `acct_…`
    pub connected_account: String,
    /// What the rail last said.
    pub can_receive: bool,
    /// What the rail last said.
    pub onboarding_complete: bool,
    /// What the rail last said.
    pub blocked_reason: Option<String>,
    /// What the rail last said.
    pub outstanding: Vec<String>,
    /// When the rail last said it.
    pub last_read_at: Option<OffsetDateTime>,
}

/// The payee mapping for an account under an entity.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn payee_for_account(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
) -> Result<Option<PayeeRow>> {
    let row = sqlx::query(
        "SELECT connected_account, can_receive, onboarding_complete, blocked_reason, outstanding,
                last_read_at
           FROM p_payments_stripe.payee WHERE entity = $1 AND account_id = $2",
    )
    .bind(entity)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        let outstanding: serde_json::Value = row.try_get("outstanding").map_err(upstream)?;
        Ok(PayeeRow {
            connected_account: row.try_get("connected_account").map_err(upstream)?,
            can_receive: row.try_get("can_receive").map_err(upstream)?,
            onboarding_complete: row.try_get("onboarding_complete").map_err(upstream)?,
            blocked_reason: row.try_get("blocked_reason").map_err(upstream)?,
            outstanding: serde_json::from_value(outstanding).unwrap_or_default(),
            last_read_at: row.try_get("last_read_at").map_err(upstream)?,
        })
    })
    .transpose()
}

/// The account behind a connected account — how an `account.updated` delivery finds its row.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn account_for_payee(
    conn: &mut PgConnection,
    entity: &str,
    connected_account: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT account_id FROM p_payments_stripe.payee
          WHERE entity = $1 AND connected_account = $2",
    )
    .bind(entity)
    .bind(connected_account)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// Records a freshly created receiving position for an account. First one wins.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn remember_payee(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
    connected_account: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_stripe.payee (entity, account_id, connected_account)
         VALUES ($1, $2, $3) ON CONFLICT (entity, account_id) DO NOTHING",
    )
    .bind(entity)
    .bind(account_id)
    .bind(connected_account)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Stores what the rail last said about a position.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn update_payee_standing(
    conn: &mut PgConnection,
    entity: &str,
    standing: &PayeeStanding,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_stripe.payee SET
             can_receive = $3, onboarding_complete = $4, blocked_reason = $5, outstanding = $6,
             last_read_at = $7, updated_at = now()
         WHERE entity = $1 AND connected_account = $2",
    )
    .bind(entity)
    .bind(&standing.position.id)
    .bind(standing.can_receive)
    .bind(standing.onboarding_complete)
    .bind(&standing.blocked_reason)
    .bind(serde_json::to_value(&standing.outstanding).unwrap_or_default())
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The receiving position an account is paid at: its `account_payout` route when one is set,
/// else its own payee row (spec 034 FR-029). `None` when neither exists.
///
/// The route is read first because a workspace-owned seller account has no payee row of its own —
/// it is paid at the payee its workspace routed it to — and a personal seller has no route, so its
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
    Ok(payee_for_account(conn, entity, account_id)
        .await?
        .map(|row| row.connected_account))
}

/// The grant kind of a workspace's own payee, onboarded by its owner (FR-027).
pub const GRANT_OWN: &str = "own";
/// The grant kind of an attached seller-of-record payee, registered by staff (FR-028).
pub const GRANT_SELLER_OF_RECORD: &str = "seller_of_record";

/// What the rail last said about a payee, read beside a grant or a registration.
fn payee_row_from(row: &sqlx::postgres::PgRow) -> Result<PayeeRow> {
    let outstanding: serde_json::Value = row.try_get("outstanding").map_err(upstream)?;
    Ok(PayeeRow {
        connected_account: row.try_get("connected_account").map_err(upstream)?,
        can_receive: row.try_get("can_receive").map_err(upstream)?,
        onboarding_complete: row.try_get("onboarding_complete").map_err(upstream)?,
        blocked_reason: row.try_get("blocked_reason").map_err(upstream)?,
        outstanding: serde_json::from_value(outstanding).unwrap_or_default(),
        last_read_at: row.try_get("last_read_at").map_err(upstream)?,
    })
}

/// A payee staff registered as attachable by any workspace under its entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SellerOfRecordRow {
    /// The payee and its standing.
    pub payee: PayeeRow,
    /// The name a workspace owner chooses it by.
    pub label: String,
    /// When staff registered it.
    pub registered_at: OffsetDateTime,
}

/// Registers the payee `holder_account_id` onboarded as a seller-of-record payee (FR-028).
///
/// Answers the connected account, or `None` when the holder has no payee row under the entity —
/// staff registers a position that exists, never one it names by hand. A second registration of
/// the same payee renames it.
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
    let Some(payee) = payee_for_account(conn, entity, holder_account_id).await? else {
        return Ok(None);
    };
    sqlx::query(
        "INSERT INTO p_payments_stripe.seller_of_record
             (entity, connected_account, label, registered_by, registered_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (entity, connected_account) DO UPDATE SET label = EXCLUDED.label",
    )
    .bind(entity)
    .bind(&payee.connected_account)
    .bind(label.trim())
    .bind(registered_by)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Some(payee.connected_account))
}

/// Every seller-of-record payee registered under `entity`, oldest first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn sellers_of_record(
    conn: &mut PgConnection,
    entity: &str,
) -> Result<Vec<SellerOfRecordRow>> {
    let rows = sqlx::query(
        "SELECT p.connected_account, p.can_receive, p.onboarding_complete, p.blocked_reason,
                p.outstanding, p.last_read_at, s.label, s.registered_at
           FROM p_payments_stripe.seller_of_record s
           JOIN p_payments_stripe.payee p
             ON p.entity = s.entity AND p.connected_account = s.connected_account
          WHERE s.entity = $1
          ORDER BY s.registered_at, s.connected_account",
    )
    .bind(entity)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(SellerOfRecordRow {
                payee: payee_row_from(row)?,
                label: row.try_get("label").map_err(upstream)?,
                registered_at: row.try_get("registered_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// One live grant of a payee to a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantRow {
    /// The payee and its standing.
    pub payee: PayeeRow,
    /// [`GRANT_OWN`] or [`GRANT_SELLER_OF_RECORD`].
    pub kind: String,
    /// The seller-of-record label, when it is one.
    pub label: Option<String>,
    /// The account that onboarded the payee and holds its KYC row.
    pub holder_account_id: String,
    /// When the workspace was granted it.
    pub granted_at: OffsetDateTime,
    /// How many of the workspace's accounts are routed to it.
    pub routed_accounts: i64,
}

/// Grants `workspace_id` the right to route payouts to a payee. Idempotent: a live grant stays as
/// it is, whatever kind a repeat names.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure, including a connected account with no payee row.
pub async fn grant_payee(
    conn: &mut PgConnection,
    entity: &str,
    connected_account: &str,
    workspace_id: &str,
    kind: &str,
    granted_by: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_stripe.payee_grant
             (entity, connected_account, workspace_id, kind, granted_by, granted_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (entity, connected_account, workspace_id) WHERE revoked_at IS NULL
         DO NOTHING",
    )
    .bind(entity)
    .bind(connected_account)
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
    let rows = sqlx::query(
        "SELECT p.connected_account, p.can_receive, p.onboarding_complete, p.blocked_reason,
                p.outstanding, p.last_read_at, p.account_id AS holder, g.kind, g.granted_at,
                s.label,
                (SELECT count(*)
                   FROM p_payments_stripe.account_payout r
                   JOIN account a ON a.id = r.account_id
                  WHERE r.entity = g.entity AND r.connected_account = g.connected_account
                    AND a.workspace_id = g.workspace_id) AS routed
           FROM p_payments_stripe.payee_grant g
           JOIN p_payments_stripe.payee p
             ON p.entity = g.entity AND p.connected_account = g.connected_account
           LEFT JOIN p_payments_stripe.seller_of_record s
             ON s.entity = g.entity AND s.connected_account = g.connected_account
          WHERE g.entity = $1 AND g.workspace_id = $2 AND g.revoked_at IS NULL
          ORDER BY g.granted_at, g.connected_account",
    )
    .bind(entity)
    .bind(workspace_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(GrantRow {
                payee: payee_row_from(row)?,
                kind: row.try_get("kind").map_err(upstream)?,
                label: row.try_get("label").map_err(upstream)?,
                holder_account_id: row.try_get("holder").map_err(upstream)?,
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
    connected_account: &str,
    workspace_id: &str,
    revoked_by: &str,
    now: OffsetDateTime,
) -> Result<RevokeGrant> {
    let live: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM p_payments_stripe.payee_grant
          WHERE entity = $1 AND connected_account = $2 AND workspace_id = $3
            AND revoked_at IS NULL
          FOR UPDATE",
    )
    .bind(entity)
    .bind(connected_account)
    .bind(workspace_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    if live.is_none() {
        return Ok(RevokeGrant::NotGranted);
    }
    let routed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_payments_stripe.account_payout r
           JOIN account a ON a.id = r.account_id
          WHERE r.entity = $1 AND r.connected_account = $2 AND a.workspace_id = $3",
    )
    .bind(entity)
    .bind(connected_account)
    .bind(workspace_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    if routed > 0 {
        return Ok(RevokeGrant::InUse(routed));
    }
    sqlx::query(
        "UPDATE p_payments_stripe.payee_grant SET revoked_at = $5, revoked_by = $4
          WHERE entity = $1 AND connected_account = $2 AND workspace_id = $3
            AND revoked_at IS NULL",
    )
    .bind(entity)
    .bind(connected_account)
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

/// Routes `account_id`'s payouts to a payee its workspace holds a live grant of (FR-033).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn route_account(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
    workspace_id: &str,
    connected_account: &str,
    set_by: &str,
    now: OffsetDateTime,
) -> Result<RouteAccount> {
    let granted: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM p_payments_stripe.payee_grant
          WHERE entity = $1 AND connected_account = $2 AND workspace_id = $3
            AND revoked_at IS NULL
          FOR SHARE",
    )
    .bind(entity)
    .bind(connected_account)
    .bind(workspace_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    if granted.is_none() {
        return Ok(RouteAccount::NotAttached);
    }
    let before = account_route(conn, entity, account_id).await?;
    if before.as_deref() == Some(connected_account) {
        return Ok(RouteAccount::Routed { changed: false });
    }
    sqlx::query(
        "INSERT INTO p_payments_stripe.account_payout
             (entity, account_id, connected_account, set_by, set_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (entity, account_id) DO UPDATE SET
             connected_account = EXCLUDED.connected_account,
             set_by = EXCLUDED.set_by,
             set_at = EXCLUDED.set_at",
    )
    .bind(entity)
    .bind(account_id)
    .bind(connected_account)
    .bind(set_by)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(RouteAccount::Routed { changed: true })
}

/// The connected account an account's payouts are routed to, if a route is set.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn account_route(
    conn: &mut PgConnection,
    entity: &str,
    account_id: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT connected_account FROM p_payments_stripe.account_payout
          WHERE entity = $1 AND account_id = $2",
    )
    .bind(entity)
    .bind(account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// Records which checkout a hosted page belongs to.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_hosted_session(
    conn: &mut PgConnection,
    session: &str,
    checkout_id: &str,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_payments_stripe.hosted_session (session, checkout_id) VALUES ($1, $2)
         ON CONFLICT (session) DO NOTHING",
    )
    .bind(session)
    .bind(checkout_id)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Records the payment a hosted page produced.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hosted_session_completed(
    conn: &mut PgConnection,
    session: &str,
    payment_intent: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_payments_stripe.hosted_session
            SET payment_intent = COALESCE(payment_intent, $2), completed_at = COALESCE(completed_at, $3)
          WHERE session = $1",
    )
    .bind(session)
    .bind(payment_intent)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The checkout a hosted page belongs to.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hosted_session_checkout(
    conn: &mut PgConnection,
    session: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT checkout_id FROM p_payments_stripe.hosted_session WHERE session = $1",
    )
    .bind(session)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}
