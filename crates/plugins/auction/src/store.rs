// SPDX-License-Identifier: Apache-2.0
//! Persistence for auction state, inside the caller's transaction.
//!
//! Every function takes `&mut PgConnection` for the same reason the ledger's `post` does: the
//! decision, its money and its events commit together or not at all. Concurrency safety (US5)
//! comes from **row locks taken here** — `lock_listing` serialises every bid against a seller, so
//! two simultaneous bids decide one after the other and two winners for one slot cannot exist.

use std::collections::HashMap;

use ever_now_core::{Currency, EverNowError, MinimumSale, Money, Result};
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use crate::engine;
use crate::engine::{IdleListing, OpenAuction, SlotCommitment, Standing};
use crate::fixed::{BillingMode, HourOffer, ListingMode, Pricing};
use crate::floor;
use crate::pool::Settlement;

/// A seller's listing row, locked for the rest of the transaction.
#[derive(Debug, Clone)]
pub struct ListingRow {
    /// The seller's account.
    pub seller: String,
    /// Slot length.
    pub block: Duration,
    /// The ratchet floor in force.
    pub floor: Money,
    /// A reset waiting for the next boundary, if any (D9).
    pub pending_floor: Option<Money>,
    /// Paused (D43).
    pub paused: bool,
    /// "Paid after work" (D40, spec 005).
    pub escrow: bool,
    /// "Start after" offset, capped at one block (D36).
    pub lead_offset: Duration,
    /// Queue tail.
    pub queue_until: OffsetDateTime,
    /// When a sold slot starts: after the queue, or at the first free operator window (FR-038).
    pub start_rule: crate::operator::StartRule,
    /// How the listing is sold, and — for a fixed price — its list price, hour-block offers and
    /// billing mode (spec 037). An auction listing's pricing is [`Pricing::auction`], or that with
    /// the standard price it states (spec 049).
    pub pricing: Pricing,
    /// How many hours a trial of this listing lasts, or `None` when it offers none (spec 040).
    pub trial_hours: Option<i16>,
    /// Whether the seller is paid a sale whole or as its hours are used (spec 039).
    pub settlement: Settlement,
}

impl ListingRow {
    /// Whether this listing is sold at a fixed price (spec 037): no ratchet, no rounds.
    #[must_use]
    pub fn is_fixed_price(&self) -> bool {
        self.pricing.mode == ListingMode::FixedPrice
    }

    /// The engine's view of this listing when no auction is open.
    #[must_use]
    pub fn as_idle(&self, now: OffsetDateTime) -> IdleListing {
        IdleListing {
            seller: self.seller.clone(),
            block: self.block,
            floor: self.floor,
            paused: self.paused,
            escrow: self.escrow,
            queue_until: core::cmp::max(self.queue_until, now),
            lead_offset: self.lead_offset,
            operator_start: false,
        }
    }
}

/// Every storage failure in this plugin wears the same face.
pub(crate) fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

fn nanos_to_duration(nanos: i64) -> Duration {
    Duration::nanoseconds(nanos)
}

/// A duration as an i64 nanosecond column value.
///
/// The largest slot is a month (176 h ≈ 6.3e14 ns), far inside i64; anything that does not fit
/// is a corrupt input, refused rather than truncated.
fn duration_nanos(duration: Duration) -> Result<i64> {
    i64::try_from(duration.whole_nanoseconds())
        .map_err(|_| EverNowError::invalid("duration exceeds the storable range"))
}

/// Locks and returns a seller's listing. `None` if the seller lists nothing.
///
/// This lock is the concurrency story: every mutation of a seller's auction state starts here,
/// so mutations serialise per seller and nowhere else.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Invalid`] on an unreadable row.
pub async fn lock_listing(conn: &mut PgConnection, seller: &str) -> Result<Option<ListingRow>> {
    listing_row(conn, seller, true).await
}

/// Reads a seller's listing WITHOUT locking it — for a quote.
///
/// A quote must not serialise the auction: a checkout being prepared is a read of the market as
/// it stands, and taking the listing lock for it would make every bid wait behind every buyer
/// who opened a sheet. The quote is re-decided under the lock when the payment books.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Invalid`] on an unreadable row.
pub async fn read_listing(conn: &mut PgConnection, seller: &str) -> Result<Option<ListingRow>> {
    listing_row(conn, seller, false).await
}

/// What a seller sells, as a LIST of sellers states it beside each name: the mode, the price,
/// the block and whether it is paused. The listing row's own columns and nothing derived from
/// them (no offers, no quote), which is why a page of sellers costs one read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedTerms {
    /// The seller.
    pub seller: String,
    /// `auction` or `fixed_price`, as stored.
    pub mode: String,
    /// The hourly list price: a fixed price's price, or the standard price an auction states beside
    /// its floor (spec 049); `None` for an auction that states none.
    pub list_price_minor: Option<i64>,
    /// The floor of one block, in minor units.
    pub floor_minor: i64,
    /// The block, in nanoseconds.
    pub block_nanos: i64,
    /// The ISO-4217 code.
    pub currency: String,
    /// Whether the seller has paused sales.
    pub paused: bool,
}

/// The listed terms of every one of `sellers` that has a listing, in ONE query. A page that lists
/// a provider's sellers reads this; a read per seller was a query per row on a public route.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn listed_terms(conn: &mut PgConnection, sellers: &[String]) -> Result<Vec<ListedTerms>> {
    let rows = sqlx::query(
        "SELECT seller, mode, list_price_minor, floor_minor, block_nanos, currency, paused
           FROM p_auction.listing WHERE seller = ANY($1)",
    )
    .bind(sellers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(ListedTerms {
                seller: row.try_get("seller").map_err(upstream)?,
                mode: row.try_get("mode").map_err(upstream)?,
                list_price_minor: row.try_get("list_price_minor").map_err(upstream)?,
                floor_minor: row.try_get("floor_minor").map_err(upstream)?,
                block_nanos: row.try_get("block_nanos").map_err(upstream)?,
                currency: row.try_get("currency").map_err(upstream)?,
                paused: row.try_get("paused").map_err(upstream)?,
            })
        })
        .collect()
}

async fn listing_row(
    conn: &mut PgConnection,
    seller: &str,
    lock: bool,
) -> Result<Option<ListingRow>> {
    // Two literals, chosen by a bool this module owns — nothing from a request reaches the SQL.
    let query = if lock {
        sqlx::query(
            "SELECT seller, block_nanos, floor_minor, currency, pending_floor_minor, paused, escrow,
                    lead_offset_nanos, queue_until, start_rule, mode, list_price_minor, billing_mode,
                    CASE WHEN trial_offered THEN trial_hours END AS trial_hours,
                    settlement, pool_validity_days
             FROM p_auction.listing WHERE seller = $1 FOR UPDATE",
        )
    } else {
        sqlx::query(
            "SELECT seller, block_nanos, floor_minor, currency, pending_floor_minor, paused, escrow,
                    lead_offset_nanos, queue_until, start_rule, mode, list_price_minor, billing_mode,
                    CASE WHEN trial_offered THEN trial_hours END AS trial_hours,
                    settlement, pool_validity_days
             FROM p_auction.listing WHERE seller = $1",
        )
    };
    let Some(row) = query
        .bind(seller)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?
    else {
        return Ok(None);
    };

    let currency = Currency::from_code(&row.try_get::<String, _>("currency").map_err(upstream)?)?;
    let seller_id: String = row.try_get("seller").map_err(upstream)?;
    let pricing = pricing_of(conn, &row, &seller_id, currency).await?;
    Ok(Some(ListingRow {
        pricing,
        seller: row.try_get("seller").map_err(upstream)?,
        block: nanos_to_duration(row.try_get("block_nanos").map_err(upstream)?),
        floor: Money::from_minor(row.try_get("floor_minor").map_err(upstream)?, currency),
        pending_floor: row
            .try_get::<Option<i64>, _>("pending_floor_minor")
            .map_err(upstream)?
            .map(|minor| Money::from_minor(minor, currency)),
        paused: row.try_get("paused").map_err(upstream)?,
        escrow: row.try_get("escrow").map_err(upstream)?,
        lead_offset: nanos_to_duration(row.try_get("lead_offset_nanos").map_err(upstream)?),
        queue_until: row.try_get("queue_until").map_err(upstream)?,
        start_rule: crate::operator::StartRule::parse(
            &row.try_get::<String, _>("start_rule").map_err(upstream)?,
        )
        .ok_or_else(|| EverNowError::invalid("listing has an unknown start rule"))?,
        trial_hours: row.try_get("trial_hours").map_err(upstream)?,
        settlement: settlement_of(&row)?,
    }))
}

fn settlement_of(row: &sqlx::postgres::PgRow) -> Result<Settlement> {
    let token: String = row.try_get("settlement").map_err(upstream)?;
    if token == Settlement::Block.token() {
        return Ok(Settlement::Block);
    }
    Ok(Settlement::Pool {
        validity_days: row.try_get("pool_validity_days").map_err(upstream)?,
    })
}

/// The pricing columns of a listing row just read, plus — for a fixed price only — its offers. An
/// auction listing costs no second query: it has no offers to read.
async fn pricing_of(
    conn: &mut PgConnection,
    row: &sqlx::postgres::PgRow,
    seller: &str,
    currency: Currency,
) -> Result<Pricing> {
    let mode = ListingMode::parse(&row.try_get::<String, _>("mode").map_err(upstream)?)
        .ok_or_else(|| EverNowError::invalid("listing has an unknown mode"))?;
    let billing_mode = row
        .try_get::<Option<String>, _>("billing_mode")
        .map_err(upstream)?
        .map(|token| {
            BillingMode::parse(&token)
                .ok_or_else(|| EverNowError::invalid("listing has an unknown billing mode"))
        })
        .transpose()?;
    let list_price = row
        .try_get::<Option<i64>, _>("list_price_minor")
        .map_err(upstream)?
        .map(|minor| Money::from_minor(minor, currency));
    let offers = if mode == ListingMode::FixedPrice {
        hour_offers(conn, seller).await?
    } else {
        Vec::new()
    };
    Ok(Pricing {
        mode,
        list_price,
        offers,
        billing_mode,
    })
}

/// A listing's stored hour-block offers, in the seller's order.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hour_offers(conn: &mut PgConnection, seller: &str) -> Result<Vec<HourOffer>> {
    let rows: Vec<(i32, i32)> = sqlx::query_as(
        "SELECT hours, discount_bps FROM p_auction.block_offer
          WHERE seller = $1 ORDER BY position",
    )
    .bind(seller)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(rows
        .into_iter()
        .map(|(hours, discount_bps)| HourOffer {
            hours,
            discount_bps,
        })
        .collect())
}

/// Writes a listing's pricing WHOLESALE (spec 037 FR-006, FR-023): the mode, the list price, the
/// billing mode, and the submitted offers replacing the stored ones — in the caller's transaction,
/// so a reader sees the old set or the new one and never half of each. Validation is the caller's
/// ([`crate::fixed::validate`]); the schema's CHECKs are the backstop.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure, including a CHECK the caller failed to validate.
pub async fn set_pricing(conn: &mut PgConnection, seller: &str, pricing: &Pricing) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.listing
            SET mode = $2, list_price_minor = $3, billing_mode = $4, updated_at = now()
          WHERE seller = $1",
    )
    .bind(seller)
    .bind(pricing.mode.token())
    .bind(pricing.list_price.map(Money::minor))
    .bind(pricing.billing_mode.map(BillingMode::token))
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    sqlx::query("DELETE FROM p_auction.block_offer WHERE seller = $1")
        .bind(seller)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    for (position, offer) in pricing.offers.iter().enumerate() {
        let position = i16::try_from(position)
            .map_err(|_| EverNowError::invalid("too many offers for a list position"))?;
        sqlx::query(
            "INSERT INTO p_auction.block_offer (seller, hours, discount_bps, position)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(seller)
        .bind(offer.hours)
        .bind(offer.discount_bps)
        .bind(position)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(())
}

/// Every stored lane tail of a listing (spec 037 FR-016): lane 0 is the listing's own
/// `queue_until`, lanes 1… are `listing_lane` rows. With `lock` the lane rows are locked for the
/// transaction — the listing row the caller locked first already serialises every sale of this
/// seller, and these locks say the same thing about the rows that are written.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn lane_tails(
    conn: &mut PgConnection,
    listing: &ListingRow,
    lock: bool,
) -> Result<Vec<(i16, OffsetDateTime)>> {
    // Two literals, chosen by a bool this module owns.
    let query = if lock {
        "SELECT lane, queue_until FROM p_auction.listing_lane WHERE seller = $1
          ORDER BY lane FOR UPDATE"
    } else {
        "SELECT lane, queue_until FROM p_auction.listing_lane WHERE seller = $1 ORDER BY lane"
    };
    let mut tails: Vec<(i16, OffsetDateTime)> = sqlx::query_as(query)
        .bind(&listing.seller)
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)?;
    tails.retain(|(lane, _)| *lane != 0);
    tails.insert(0, (0, listing.queue_until));
    Ok(tails)
}

/// Creates or replaces a listing (the seller's settings surface).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn upsert_listing(
    conn: &mut PgConnection,
    seller: &str,
    block: Duration,
    floor: Money,
    lead_offset: Duration,
    escrow: bool,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency, lead_offset_nanos, escrow)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (seller) DO UPDATE SET
             block_nanos = EXCLUDED.block_nanos,
             floor_minor = EXCLUDED.floor_minor,
             currency = EXCLUDED.currency,
             lead_offset_nanos = EXCLUDED.lead_offset_nanos,
             escrow = EXCLUDED.escrow,
             updated_at = now()",
    )
    .bind(seller)
    .bind(duration_nanos(block)?)
    .bind(floor.minor())
    .bind(floor.currency().code())
    .bind(duration_nanos(lead_offset)?)
    .bind(escrow)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Sets the listing's start rule (spec 034 FR-038). The seller's choice, never derived from a
/// kind or a badge (D50 §1).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_start_rule(
    conn: &mut PgConnection,
    seller: &str,
    rule: crate::operator::StartRule,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.listing SET start_rule = $2, updated_at = now() WHERE seller = $1",
    )
    .bind(seller)
    .bind(rule.token())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Sets how the listing's sales reach its seller (spec 039 FR-001). A block leaves the stored validity
/// alone, so a seller who turns pools off and on again finds the days they had chosen. Who may choose
/// a pool is the caller's to check: this plugin reads no workspace.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure, a pool on an escrow listing included.
pub async fn set_settlement(
    conn: &mut PgConnection,
    seller: &str,
    settlement: Settlement,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.listing
            SET settlement = $2, pool_validity_days = COALESCE($3, pool_validity_days),
                updated_at = now()
          WHERE seller = $1",
    )
    .bind(seller)
    .bind(settlement.token())
    .bind(settlement.validity_days())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Offers a trial of `hours`, or none (spec 040 FR-001). The seller's choice, never derived from a
/// kind or a badge (D50 §1).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_trial(conn: &mut PgConnection, seller: &str, hours: Option<i16>) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.listing
            SET trial_offered = $2 IS NOT NULL, trial_hours = $2, updated_at = now()
          WHERE seller = $1",
    )
    .bind(seller)
    .bind(hours)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Sets or clears the paused flag (D43).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_paused(conn: &mut PgConnection, seller: &str, paused: bool) -> Result<()> {
    sqlx::query("UPDATE p_auction.listing SET paused = $2, updated_at = now() WHERE seller = $1")
        .bind(seller)
        .bind(paused)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// What a floor reset found when it went to record itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FloorReset {
    /// Recorded against the listing; it lands at the next auction boundary (D9).
    Recorded,
    /// The seller lists nothing, so nothing was recorded.
    NoListing,
    /// The listing is priced in another currency, so nothing was recorded.
    ///
    /// `pending_floor_minor` has no currency column of its own: it is read back in the LISTING's
    /// currency. Writing a reset in any other currency would therefore re-denominate the seller's
    /// number at one-to-one, which D72 §2 and §5 forbid — a mixed write is refused, never converted.
    CurrencyMismatch {
        /// The listing's ISO-4217 code, for the refusal.
        listing: String,
    },
}

/// Records a floor reset, effective at the next auction boundary (D9) — only when the reset is in
/// the listing's own currency.
///
/// The minimum sale is NOT judged here: the API refuses a sub-minimum reset before this runs, and
/// the boundary refuses a stored one ([`apply_pending_floor`]).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn reset_floor(
    conn: &mut PgConnection,
    seller: &str,
    floor: Money,
) -> Result<FloorReset> {
    let recorded = sqlx::query(
        "UPDATE p_auction.listing SET pending_floor_minor = $2, updated_at = now()
         WHERE seller = $1 AND currency = $3",
    )
    .bind(seller)
    .bind(floor.minor())
    .bind(floor.currency().code())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?
    .rows_affected();
    if recorded > 0 {
        return Ok(FloorReset::Recorded);
    }
    let listing: Option<String> =
        sqlx::query_scalar("SELECT currency FROM p_auction.listing WHERE seller = $1")
            .bind(seller)
            .fetch_optional(&mut *conn)
            .await
            .map_err(upstream)?;
    Ok(listing.map_or(FloorReset::NoListing, |listing| {
        FloorReset::CurrencyMismatch { listing }
    }))
}

/// The open round for a seller, if any. The listing lock already serialises writers; this read
/// does not take its own.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Invalid`] on an unreadable row.
pub async fn open_round(
    conn: &mut PgConnection,
    listing: &ListingRow,
) -> Result<Option<OpenAuction>> {
    let Some(row) = sqlx::query(
        "SELECT id, block_nanos, floor_minor, currency, escrow, lead_offset_nanos,
                scheduled_close, hard_cap, opened_at,
                leader_bidder, leader_amount_minor, leader_charged_minor, leader_money_ref,
                leader_placed_at, queue_until
         FROM p_auction.round WHERE seller = $1 AND status = 'open'",
    )
    .bind(&listing.seller)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(None);
    };

    let currency = Currency::from_code(&row.try_get::<String, _>("currency").map_err(upstream)?)?;
    let leader = match row
        .try_get::<Option<String>, _>("leader_bidder")
        .map_err(upstream)?
    {
        None => None,
        Some(bidder) => Some(Standing {
            bidder,
            amount: Money::from_minor(
                row.try_get::<Option<i64>, _>("leader_amount_minor")
                    .map_err(upstream)?
                    .ok_or_else(|| EverNowError::invalid("leader without an amount"))?,
                currency,
            ),
            charged: Money::from_minor(
                row.try_get::<Option<i64>, _>("leader_charged_minor")
                    .map_err(upstream)?
                    .ok_or_else(|| EverNowError::invalid("leader without a charged amount"))?,
                currency,
            ),
            money_ref: row
                .try_get::<Option<String>, _>("leader_money_ref")
                .map_err(upstream)?
                .ok_or_else(|| EverNowError::invalid("leader without a money reference"))?,
            placed_at: row
                .try_get::<Option<OffsetDateTime>, _>("leader_placed_at")
                .map_err(upstream)?
                .ok_or_else(|| EverNowError::invalid("leader without a placed_at"))?,
        }),
    };

    // The terms come from the ROUND, not from `listing`, and that distinction is the whole point of
    // this function. A round is a contract with the people bidding in it: they are competing for
    // the block, the escrow promise and the start time the page showed them. Reading any of those
    // from the seller's current listing lets an edit mid-round change what the winner actually
    // bought — an hour's price for five minutes, or escrow switched off so their money settles
    // instead of being held until they confirm the time happened. The listing governs the NEXT
    // round; `insert_round` is where it is consulted.
    //
    // `queue_until` is the exception and is genuinely live: it is not a term of the round but the
    // seller's scheduling horizon. A seller holds only one open round at a time (D74 §2.11), so no
    // other SALE moves it underneath an open round; a block that will not be given can move it
    // BACK (spec 037 FR-027), which only lets the winner start earlier, never overlap: the start
    // is still `max(close, queue_until) + lead`. A paid trial is the one sale made beside an open
    // round; it goes after the round's own slot and leaves the round the queue its bidders saw
    // (`keep_round_queue`).
    Ok(Some(OpenAuction {
        id: row.try_get("id").map_err(upstream)?,
        seller: listing.seller.clone(),
        block: nanos_to_duration(row.try_get("block_nanos").map_err(upstream)?),
        floor: Money::from_minor(row.try_get("floor_minor").map_err(upstream)?, currency),
        scheduled_close: row.try_get("scheduled_close").map_err(upstream)?,
        hard_cap: row.try_get("hard_cap").map_err(upstream)?,
        leader,
        escrow: row.try_get("escrow").map_err(upstream)?,
        queue_until: row
            .try_get::<Option<OffsetDateTime>, _>("queue_until")
            .map_err(upstream)?
            .unwrap_or(listing.queue_until),
        lead_offset: nanos_to_duration(row.try_get("lead_offset_nanos").map_err(upstream)?),
        operator_start: false,
    }))
}

/// Opens a round for the seller's next slot.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure — including the partial unique index refusing a
/// second open round for one seller, which is D74 §2.11 as a database fact.
pub async fn insert_round(
    conn: &mut PgConnection,
    listing: &ListingRow,
    floor: Money,
    now: OffsetDateTime,
    scheduled_close: OffsetDateTime,
    hard_cap: OffsetDateTime,
) -> Result<String> {
    let id = Ulid::new().to_string();
    sqlx::query(
        // Every term the round will be judged by is frozen HERE, from the listing as it stands at
        // the moment the round opens. After this insert the listing has no say over this round —
        // see `open_round`.
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, escrow, lead_offset_nanos, status,
              opened_at, scheduled_close, hard_cap)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'open', $8, $9, $10)",
    )
    .bind(&id)
    .bind(&listing.seller)
    .bind(duration_nanos(listing.block)?)
    .bind(floor.minor())
    .bind(floor.currency().code())
    .bind(listing.escrow)
    .bind(duration_nanos(listing.lead_offset)?)
    .bind(now)
    .bind(scheduled_close)
    .bind(hard_cap)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(id)
}

/// Records the new leader and the (possibly extended) close on an open round, and the bid row.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_leader(
    conn: &mut PgConnection,
    round_id: &str,
    leader: &Standing,
    scheduled_close: OffsetDateTime,
    outbid: Option<&Standing>,
    outbid_money: Option<&crate::engine::DisplacedMoney>,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.round SET
             leader_bidder = $2, leader_amount_minor = $3, leader_charged_minor = $4,
             leader_money_ref = $5, leader_placed_at = $6, scheduled_close = $7
         WHERE id = $1",
    )
    .bind(round_id)
    .bind(&leader.bidder)
    .bind(leader.amount.minor())
    .bind(leader.charged.minor())
    .bind(&leader.money_ref)
    .bind(leader.placed_at)
    .bind(scheduled_close)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;

    sqlx::query(
        "INSERT INTO p_auction.bid
             (id, round_id, bidder, amount_minor, charged_minor, currency, money_ref, outcome,
              placed_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'leading', $8)",
    )
    .bind(Ulid::new().to_string())
    .bind(round_id)
    .bind(&leader.bidder)
    .bind(leader.amount.minor())
    .bind(leader.charged.minor())
    .bind(leader.amount.currency().code())
    .bind(&leader.money_ref)
    .bind(leader.placed_at)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;

    if let Some(previous) = outbid {
        // The movement key lands in the SAME statement that marks the bid outbid, because the two
        // facts are one fact: "this bid stopped leading" and "this is the release or refund that
        // displacing it booked". Written separately they could disagree — an outbid row with no
        // movement key reads as "we do not know where the money is", which is the correct reading
        // for a bid displaced before this column existed and a lie about one displaced after.
        sqlx::query(
            "UPDATE p_auction.bid SET outcome = 'outbid', outbid_movement_key = $4
             WHERE round_id = $1 AND bidder = $2 AND outcome = 'leading' AND placed_at = $3",
        )
        .bind(round_id)
        .bind(&previous.bidder)
        .bind(previous.placed_at)
        .bind(outbid_money.map(crate::engine::DisplacedMoney::movement_key))
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(())
}

/// Closes a round as settled or lapsed.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn close_round(
    conn: &mut PgConnection,
    round_id: &str,
    settled: bool,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query("UPDATE p_auction.round SET status = $2, closed_at = $3 WHERE id = $1")
        .bind(round_id)
        .bind(if settled { "settled" } else { "lapsed" })
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    if settled {
        sqlx::query(
            "UPDATE p_auction.bid SET outcome = 'won'
             WHERE round_id = $1 AND outcome = 'leading'",
        )
        .bind(round_id)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(())
}

/// Records a sold slot and advances the seller's queue tail and ratchet.
///
/// The ratchet (D9): the floor becomes the winning bid. A pending reset survives only where it
/// does not undercut the bid a buyer just committed — `max(reset, winning bid)` — because a
/// committed bidder cannot have the market moved down beneath them by the seller (US3.4).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
/// One sale, grouped — the same clippy reasoning as the settle inputs: past seven parameters a
/// caller can transpose two of them unnoticed, and half of these are money.
#[derive(Debug, Clone)]
pub struct Sale<'a> {
    /// The slot's identifier, minted by the caller with [`new_slot_id`].
    ///
    /// It travels IN rather than back out because the buy-now response names it, and that response
    /// has to be complete before the idempotency key is claimed (`service::place_bid`): a caller
    /// that loses the race for the key must be turned away having written nothing, which is only
    /// possible while every write still lies ahead of it.
    pub id: &'a str,
    /// The seller whose queue and ratchet advance.
    pub seller: &'a str,
    /// The settled round, when the sale came from one.
    pub round_id: Option<&'a str>,
    /// The buyer now owed the slot.
    pub buyer: &'a str,
    /// The winning bid.
    pub amount: Money,
    /// The commitment shown to the buyer (D36).
    pub slot: SlotCommitment,
    /// A pending floor reset, applied per D9 at this boundary.
    pub pending_floor: Option<Money>,
    /// The money facts stored for a deferred settle or a refund.
    pub money: SaleMoney,
    /// The application a trial was sold for (spec 040); `None` on every other sale.
    pub trial: Option<&'a str>,
    /// Whether the sale is a pool (spec 039): paid out as its hours are used, so nothing of it is
    /// settled yet, and it takes no more of the seller's queue than its start. A trial's pool is
    /// settled: its fee is the whole money, and it was paid with the sale.
    pub pool: bool,
}

impl Sale<'_> {
    /// Where the seller's queue goes on after this sale.
    fn queue_end(&self) -> OffsetDateTime {
        if self.pool {
            self.slot.start
        } else {
            self.slot.end
        }
    }
}

/// A fresh slot identifier.
///
/// Minted by the caller rather than by [`record_sale`] so the response naming it can be built —
/// and stored under the idempotency key — before the sale row exists. See [`Sale::id`].
#[must_use]
pub fn new_slot_id() -> String {
    Ulid::new().to_string()
}

/// Records a sold slot and advances the seller's queue tail and ratchet.
///
/// The ratchet (D9): the floor becomes the winning bid. A pending reset survives only where it
/// does not undercut the bid a buyer just committed — `max(reset, winning bid)` — because a
/// committed bidder cannot have the market moved down beneath them by the seller (US3.4).
///
/// # The listing's mode decides whether the ratchet runs (D122, spec 037 FR-004)
///
/// A FIXED-PRICE listing is never ratcheted: a sale there writes neither the floor nor the pending
/// reset (nor the list price, which nothing on a sale ever writes). The mode is read off the row
/// this statement updates — under the listing lock every caller holds — rather than passed in, so
/// no caller can sell on a fixed-price listing and ratchet it by forgetting an argument. An auction
/// listing is ratcheted exactly as before.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_sale(conn: &mut PgConnection, sale: &Sale<'_>) -> Result<()> {
    insert_slot(conn, sale, None).await?;

    let new_floor = match sale.pending_floor {
        Some(reset) if reset.minor() > sale.amount.minor() => reset.minor(),
        Some(_) | None => sale.amount.minor(),
    };
    sqlx::query(
        "UPDATE p_auction.listing SET
             floor_minor = CASE WHEN mode = 'fixed_price' THEN floor_minor ELSE $2 END,
             pending_floor_minor = CASE WHEN mode = 'fixed_price' THEN pending_floor_minor
                                        ELSE NULL END,
             queue_until = GREATEST(queue_until, $3), updated_at = now()
         WHERE seller = $1",
    )
    .bind(sale.seller)
    .bind(new_floor)
    .bind(sale.slot.end)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The floor of an auction listing that its latest sale by bids holds (the ratchet, D9): what that
/// sale went for, or the stored floor where the seller has lowered it since. `None` when nothing was
/// sold by bids yet, or for a fixed price, whose floor no sale moves (D122).
///
/// For a writer that restates a seller's terms from outside, a roster import, which must not undo
/// what a buyer's bid did to the floor (D9: only the seller resets it).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn floor_held_by_sale(
    conn: &mut PgConnection,
    listing: &ListingRow,
) -> Result<Option<Money>> {
    if listing.is_fixed_price() {
        return Ok(None);
    }
    // A sale at a fixed price carries its lane; one by bids carries none. A trial's fee was never
    // bid, whatever the listing sells by.
    let last_sale: Option<i64> = sqlx::query_scalar(
        "SELECT amount_minor FROM p_auction.slot
          WHERE seller = $1 AND currency = $2 AND lane IS NULL AND trial_application_id IS NULL
          ORDER BY created_at DESC, id DESC LIMIT 1",
    )
    .bind(&listing.seller)
    .bind(listing.floor.currency().code())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let held = last_sale.map(|amount| amount.min(listing.floor.minor()));
    Ok(held.map(|minor| Money::from_minor(minor, listing.floor.currency())))
}

/// Records a fixed-price purchase on `lane` (spec 037 FR-013, FR-016): the slot, and the lane's
/// tail advanced to the sale's end. Lane 0 is the listing's own `queue_until`; any other lane is a
/// `listing_lane` row, written the first time a sale lands on it. Nothing a ratchet reads is
/// touched (D122): not the floor, not the pending reset, not the list price.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
///
/// A pool's sale moves the tail to its start and no further (spec 039 FR-004): its hours are used over
/// weeks, beside other buyers', and how many buyers fit is the operator's windows to say.
pub async fn record_purchase(conn: &mut PgConnection, sale: &Sale<'_>, lane: i16) -> Result<()> {
    insert_slot(conn, sale, Some(lane)).await?;
    if lane == 0 {
        sqlx::query(
            "UPDATE p_auction.listing SET queue_until = GREATEST(queue_until, $2), updated_at = now()
              WHERE seller = $1",
        )
        .bind(sale.seller)
        .bind(sale.queue_end())
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    } else {
        sqlx::query(
            "INSERT INTO p_auction.listing_lane (seller, lane, queue_until) VALUES ($1, $2, $3)
             ON CONFLICT (seller, lane) DO UPDATE SET queue_until = EXCLUDED.queue_until",
        )
        .bind(sale.seller)
        .bind(lane)
        .bind(sale.queue_end())
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    Ok(())
}

/// Keeps an open round's start where its bidders were shown it while a trial takes the end of the
/// seller's queue: the round reads `queue_until` from its own row from now on. Once written it stays:
/// a second trial sold beside the same round finds the value the first one kept.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn keep_round_queue(conn: &mut PgConnection, round: &OpenAuction) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.round SET queue_until = $2
          WHERE id = $1 AND status = 'open' AND queue_until IS NULL",
    )
    .bind(&round.id)
    .bind(round.queue_until)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Records a trial in an operator window (spec 040 FR-014): the slot alone. The window is what its
/// start is counted in, and the trial may be days ahead, so the seller's queue keeps its end and sells
/// what comes before it. A trial that starts after the queue is [`record_purchase`]'s.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_windowed_trial(conn: &mut PgConnection, sale: &Sale<'_>) -> Result<()> {
    insert_slot(conn, sale, Some(0)).await
}

/// Gives a block that will not be given back to its seller's queue.
///
/// A voided block (its capture declined) "is not sold time" (spec 033 FR-011), and a block the
/// buyer cancelled before its start will not happen either; yet a sale had moved its lane's tail
/// to the block's end, so the next buyer started an hour later than the seller was free. When the
/// block IS the tail of its lane, the tail moves back to the end of the latest block still
/// standing on that lane, or to the block's own start when none stands. A block in the middle of
/// the queue is left as it is: the queue only appends, and moving the blocks after it would move
/// times already promised to their buyers. With no block standing on the lane, the tail goes back
/// to no later than now. Hours sold as a pool took the queue to their start and no further
/// ([`Sale::pool`]), so that is the tail they give back. Under the listing's row lock (the lock a sale takes), so a sale landing
/// meanwhile is either seen as the new tail or waits.
///
/// Returns whether the tail moved.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn give_back_queue_time(conn: &mut PgConnection, slot_id: &str) -> Result<bool> {
    let row = sqlx::query(
        "SELECT seller, COALESCE(lane, 0)::SMALLINT AS lane, start_at,
                CASE WHEN EXISTS (SELECT 1 FROM p_auction.pool p WHERE p.slot_id = slot.id)
                     THEN start_at ELSE end_at END AS end_at
           FROM p_auction.slot WHERE id = $1",
    )
    .bind(slot_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Ok(false);
    };
    let seller: String = row.try_get("seller").map_err(upstream)?;
    let lane: i16 = row.try_get("lane").map_err(upstream)?;
    let start: OffsetDateTime = row.try_get("start_at").map_err(upstream)?;
    let end: OffsetDateTime = row.try_get("end_at").map_err(upstream)?;
    sqlx::query("SELECT 1 FROM p_auction.listing WHERE seller = $1 FOR UPDATE")
        .bind(&seller)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    let standing: Option<OffsetDateTime> = sqlx::query_scalar(
        "SELECT MAX(end_at) FROM p_auction.slot
          WHERE seller = $1 AND COALESCE(lane, 0) = $2 AND id <> $3
            AND release_state NOT IN ('void', 'refunded')
            -- A pool's end is the last day its hours can be used, which the queue never reached.
            AND NOT EXISTS (SELECT 1 FROM p_auction.pool p WHERE p.slot_id = slot.id)
            -- A trial in an operator window never took the end of the queue (`record_windowed_trial`).
            AND NOT (trial_application_id IS NOT NULL
                     AND EXISTS (SELECT 1 FROM p_auction.operator_hold h
                                  WHERE h.holder_kind = 'slot' AND h.holder_id = slot.id))",
    )
    .bind(&seller)
    .bind(lane)
    .bind(slot_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    // A standing block that ends after this one makes this one no tail.
    if standing.is_some_and(|other| other > end) {
        return Ok(false);
    }
    // Back to the latest block still standing (no block on a lane overlaps another, so it ends by
    // this one's start). With none standing the seller is free from now on (any earlier block on
    // the lane is void or cancelled too), so no later than now: the next sale starts from now.
    let back_to = match standing {
        Some(other) => other.min(start),
        None => start.min(db_clock(conn).await?),
    };
    let moved = if lane == 0 {
        sqlx::query(
            "UPDATE p_auction.listing SET queue_until = $3, updated_at = now()
              WHERE seller = $1 AND queue_until = $2",
        )
        .bind(&seller)
        .bind(end)
        .bind(back_to)
        .execute(&mut *conn)
        .await
    } else {
        sqlx::query(
            "UPDATE p_auction.listing_lane SET queue_until = $4
              WHERE seller = $1 AND lane = $2 AND queue_until = $3",
        )
        .bind(&seller)
        .bind(lane)
        .bind(end)
        .bind(back_to)
        .execute(&mut *conn)
        .await
    }
    .map_err(upstream)?
    .rows_affected();
    Ok(moved == 1)
}

/// The slot row of a sale — one statement for both lanes of selling, so an auction sale and a
/// fixed-price purchase are the same row shape to every reader.
async fn insert_slot(conn: &mut PgConnection, sale: &Sale<'_>, lane: Option<i16>) -> Result<()> {
    let Sale {
        id,
        seller,
        round_id,
        buyer,
        amount,
        slot,
        pending_floor: _,
        ref money,
        trial,
        pool,
    } = *sale;
    sqlx::query(
        // `settled_at` is stamped here, in the same statement as the sale, for the IMMEDIATE lane
        // only: a non-escrow sale settles at close, which is this instant and is also when
        // `ever_now_ledger` credits `seller:{handle}`. The escrow lane leaves it NULL and earns it
        // later, in `set_release_state`. A pool earns it with its first reported minutes, unless it
        // is a trial's, whose fee settles at once. `status` stays `'scheduled'` — it describes delivery, and
        // nothing on Ever Now observes delivery yet.
        "INSERT INTO p_auction.slot
             (id, seller, round_id, buyer, amount_minor, currency, start_at, end_at, status,
              charged_minor, capture_ref, release_state, release_at, settled_at, lane,
              trial_application_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'scheduled', $9, $10, $11, $12,
                 CASE WHEN $12::timestamptz IS NULL AND NOT $15 THEN now() ELSE NULL END, $13,
                 $14)",
    )
    .bind(id)
    .bind(seller)
    .bind(round_id)
    .bind(buyer)
    .bind(amount.minor())
    .bind(amount.currency().code())
    .bind(slot.start)
    .bind(slot.end)
    .bind(money.charged.minor())
    .bind(&money.capture_ref)
    .bind(if money.release_at.is_some() {
        "pending"
    } else {
        "none"
    })
    .bind(money.release_at)
    .bind(lane)
    .bind(trial)
    .bind(pool && trial.is_none())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// What became of a pending floor reset at a lapse boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingFloor {
    /// No reset was waiting (or the seller lists nothing).
    Nothing,
    /// The reset landed; this is the floor now.
    Applied {
        /// The floor in force after the boundary, in the listing's minor units.
        floor_minor: i64,
    },
    /// The reset was under the minimum sale, so it was NOT applied: the floor in force stands.
    RefusedBelowMinimum {
        /// The stored reset that was refused.
        pending_floor_minor: i64,
        /// The floor that stays in force.
        floor_minor: i64,
    },
}

/// Applies a pending floor reset at a lapse boundary (no committed bid stands in the way) — unless
/// the reset is under the minimum sale.
///
/// # Why a stored reset can be under the minimum at all
///
/// `PUT /v1/sellers/{seller}/floor` accepted any non-negative value until it shared the listing
/// route's minimum-sale refusal, so rows written before that are still waiting for a boundary. The
/// route cannot refuse what is already stored; this is the last place that can.
///
/// # Refused loudly, and spent either way
///
/// A refused reset keeps the floor in force, is logged at WARN under
/// [`crate::floor::REFUSED_RESET_TARGET`] with the listing id and the two amounts — never any text
/// the seller wrote — so the refusals are countable, and is cleared like an applied one. Leaving it
/// stored would re-decide the same reset at every later lapse, and would land it unannounced on
/// the day the minimum it failed was lowered.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn apply_pending_floor(
    conn: &mut PgConnection,
    seller: &str,
    minimum: MinimumSale,
) -> Result<PendingFloor> {
    let Some(row) = sqlx::query(
        "SELECT floor_minor, pending_floor_minor FROM p_auction.listing
         WHERE seller = $1 FOR UPDATE",
    )
    .bind(seller)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(PendingFloor::Nothing);
    };
    let floor_minor: i64 = row.try_get("floor_minor").map_err(upstream)?;
    let Some(pending_floor_minor) = row
        .try_get::<Option<i64>, _>("pending_floor_minor")
        .map_err(upstream)?
    else {
        return Ok(PendingFloor::Nothing);
    };

    let (outcome, new_floor) = if floor::below_minimum_sale(pending_floor_minor, minimum) {
        tracing::warn!(
            target: floor::REFUSED_RESET_TARGET,
            listing = seller,
            pending_floor_minor,
            floor_minor,
            minimum_minor = minimum.amount().minor(),
            "a stored floor reset under the minimum sale was NOT applied at the boundary; the \
             floor in force stands and the reset is cleared"
        );
        let refused = PendingFloor::RefusedBelowMinimum {
            pending_floor_minor,
            floor_minor,
        };
        (refused, floor_minor)
    } else {
        let applied = PendingFloor::Applied {
            floor_minor: pending_floor_minor,
        };
        (applied, pending_floor_minor)
    };
    sqlx::query(
        "UPDATE p_auction.listing SET
             floor_minor = $2, pending_floor_minor = NULL, updated_at = now()
         WHERE seller = $1",
    )
    .bind(seller)
    .bind(new_floor)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(outcome)
}

/// A spent bid key: the answer it holds, and the fingerprint of the bid that earned it.
///
/// The fingerprint is carried out of storage rather than compared here, because the comparison is
/// a domain ruling — [`crate::service`] owns which fields make a bid what it is, and this module
/// owns getting them off the row.
#[derive(Debug, Clone)]
pub struct SpentBidKey {
    /// The response the original bid returned, to be handed back verbatim on a genuine replay.
    pub response: serde_json::Value,
    /// The canonical fingerprint of that bid (`ever_now_core::idempotency`). Never `NULL`: the
    /// column is `NOT NULL`, and keys claimed before it existed carry
    /// [`ever_now_core::idempotency::UNFINGERPRINTED`].
    pub request_fingerprint: String,
}

/// Reads a bid idempotency key. `Ok(None)` = never spent; `Ok(Some(_))` = spent, with the answer
/// it holds **and** the fingerprint of the request that earned it (FR-4).
///
/// Both come back together deliberately. Selecting the response alone is precisely the defect this
/// signature exists to make impossible to reintroduce: a caller cannot obtain the stored answer
/// without also obtaining the means to check that it is theirs.
///
/// `Ok(None)` means the key looked free at this instant, not that it will still be free when the
/// bid writes — [`record_bid_response`] settles that.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn claim_bid_key(conn: &mut PgConnection, key: &str) -> Result<Option<SpentBidKey>> {
    let existing = sqlx::query(
        "SELECT response, request_fingerprint FROM p_auction.bid_claim WHERE idempotency_key = $1",
    )
    .bind(key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = existing else {
        return Ok(None);
    };
    Ok(Some(SpentBidKey {
        response: row.try_get("response").map_err(upstream)?,
        request_fingerprint: row.try_get("request_fingerprint").map_err(upstream)?,
    }))
}

/// Takes the bid's idempotency key, recording the response and the request's fingerprint under it
/// in the same transaction as everything the bid did.
///
/// `Ok(true)` = the key is now this caller's. `Ok(false)` = another transaction committed it
/// first, and the caller must be answered from the row that transaction wrote rather than from its
/// own work.
///
/// **`ON CONFLICT DO NOTHING` is load-bearing, not defensive.** A plain `INSERT` here made the
/// unique index the arbiter of a concurrent retry: two callers with one key both passed
/// [`claim_bid_key`] on separate connections, both did the domain work, and the loser died on
/// `bid_claim_pkey` — a `409` whose body was the constraint's name. `DO NOTHING` makes Postgres
/// wait on the conflicting transaction instead of failing, so a "not inserted" answer means the
/// winner has COMMITTED and the next statement can read what it wrote.
///
/// The conflict target is named rather than left bare so that a violation of some other constraint
/// on this table stays an error instead of being read as "somebody else got here first".
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_bid_response(
    conn: &mut PgConnection,
    key: &str,
    seller: &str,
    request_fingerprint: &str,
    response: &serde_json::Value,
) -> Result<bool> {
    let inserted = sqlx::query(
        "INSERT INTO p_auction.bid_claim (idempotency_key, seller, request_fingerprint, response)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (idempotency_key) DO NOTHING
         RETURNING idempotency_key",
    )
    .bind(key)
    .bind(seller)
    .bind(request_fingerprint)
    .bind(response)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(inserted.is_some())
}

/// The money facts a sale stores on its slot: what a deferred settle or a refund will need.
#[derive(Debug, Clone)]
pub struct SaleMoney {
    /// What the buyer was charged (bid + buyer fee).
    pub charged: Money,
    /// The capture's reference.
    pub capture_ref: String,
    /// When silence releases (spec 005). `None` = settled at sale.
    pub release_at: Option<OffsetDateTime>,
}

/// A slot's release-gate row, locked for the rest of the transaction.
///
/// The lock is what serialises the three ways a pending escrow can move — buyer confirm, buyer
/// dispute, and the silence-release job — so exactly one of them wins a race.
#[derive(Debug, Clone)]
pub struct SlotRow {
    /// The slot.
    pub id: String,
    /// Parties and money, as [`crate::engine::PendingRelease`] needs them.
    pub pending: crate::engine::PendingRelease,
    /// Where the gate stands: none | pending | released | disputed | refunded | void.
    pub release_state: String,
    /// When silence releases.
    pub release_at: Option<OffsetDateTime>,
    /// The application a trial was sold for (spec 040); `None` on every other sale.
    pub trial: Option<String>,
}

fn slot_row_from(row: &sqlx::postgres::PgRow) -> Result<SlotRow> {
    let currency = Currency::from_code(&row.try_get::<String, _>("currency").map_err(upstream)?)?;
    let id: String = row.try_get("id").map_err(upstream)?;
    Ok(SlotRow {
        pending: crate::engine::PendingRelease {
            slot_id: id.clone(),
            seller: row.try_get("seller").map_err(upstream)?,
            buyer: row.try_get("buyer").map_err(upstream)?,
            amount: Money::from_minor(row.try_get("amount_minor").map_err(upstream)?, currency),
            charged: Money::from_minor(
                row.try_get::<Option<i64>, _>("charged_minor")
                    .map_err(upstream)?
                    .ok_or_else(|| EverNowError::invalid("slot has no charged amount"))?,
                currency,
            ),
            capture_ref: row
                .try_get::<Option<String>, _>("capture_ref")
                .map_err(upstream)?
                .ok_or_else(|| EverNowError::invalid("slot has no capture reference"))?,
            start_at: row.try_get("start_at").map_err(upstream)?,
            end_at: row.try_get("end_at").map_err(upstream)?,
        },
        id,
        release_state: row.try_get("release_state").map_err(upstream)?,
        release_at: row.try_get("release_at").map_err(upstream)?,
        trial: row.try_get("trial_application_id").map_err(upstream)?,
    })
}

/// Locks a slot by id. `None` if it does not exist.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Invalid`] on an unreadable row.
pub async fn lock_slot(conn: &mut PgConnection, slot_id: &str) -> Result<Option<SlotRow>> {
    let Some(row) = sqlx::query(
        "SELECT id, seller, buyer, amount_minor, currency, charged_minor, capture_ref,
                release_state, release_at, start_at, end_at, trial_application_id
         FROM p_auction.slot WHERE id = $1 FOR UPDATE",
    )
    .bind(slot_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(None);
    };
    slot_row_from(&row).map(Some)
}

/// One sold slot as a **billing block** — the two parties and the window it occupied.
///
/// Deliberately a separate, read-only shape rather than more fields on [`SlotRow`]: `SlotRow`
/// exists for the release gate and every field on it is money the gate has to move. This is what a
/// surface attaching to a *completed* slot needs, and it holds no money at all, so nothing that
/// consumes it can be handed an amount by accident.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoldBlock {
    /// The slot's id — which is also the billing block's identity (D50).
    pub id: String,
    /// The seller.
    pub seller: String,
    /// The buyer.
    pub buyer: String,
    /// When the slot starts.
    pub start_at: OffsetDateTime,
    /// When it ends. Nothing that attaches to a finished block may act before this.
    pub end_at: OffsetDateTime,
    /// `scheduled` | `running` | `done` | `moved`.
    pub status: String,
    /// Where the escrow gate stands, or `none` when the sale settled at once.
    pub release_state: String,
    /// Whether its hours are used over weeks (spec 039): then the start and the end say when they can
    /// be used, and usage reports say when they were.
    pub pool: bool,
}

/// Reads one sold slot as a billing block. `None` if it does not exist.
///
/// No lock: every caller so far is a read surface, and taking a row lock on a read would queue
/// page loads behind the escrow gate's own transactions for no benefit.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn sold_block(conn: &mut PgConnection, slot_id: &str) -> Result<Option<SoldBlock>> {
    let Some(row) = sqlx::query(
        "SELECT id, seller, buyer, start_at, end_at, status, release_state,
                EXISTS (SELECT 1 FROM p_auction.pool p WHERE p.slot_id = slot.id) AS pool
         FROM p_auction.slot WHERE id = $1",
    )
    .bind(slot_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(None);
    };
    Ok(Some(SoldBlock {
        id: row.try_get("id").map_err(upstream)?,
        seller: row.try_get("seller").map_err(upstream)?,
        buyer: row.try_get("buyer").map_err(upstream)?,
        start_at: row.try_get("start_at").map_err(upstream)?,
        end_at: row.try_get("end_at").map_err(upstream)?,
        status: row.try_get("status").map_err(upstream)?,
        release_state: row.try_get("release_state").map_err(upstream)?,
        pool: row.try_get("pool").map_err(upstream)?,
    }))
}

/// The seller and buyer of sold slot `slot_id` when it is funded by `capture_ref`, or `None` —
/// what a refund of that sale tells its seller (spec 033 FR-013). Both are required to match: the
/// refund names the capture it returns and its key names the slot, and a refund whose two names
/// disagree is not one this plugin booked for that sale.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn sale_parties(
    conn: &mut PgConnection,
    slot_id: &str,
    capture_ref: &str,
) -> Result<Option<(String, String)>> {
    sqlx::query_as("SELECT seller, buyer FROM p_auction.slot WHERE id = $1 AND capture_ref = $2")
        .bind(slot_id)
        .bind(capture_ref)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}

/// Who bought the slot, or `None` for an unknown one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn buyer_of(conn: &mut PgConnection, slot_id: &str) -> Result<Option<String>> {
    sqlx::query_scalar("SELECT buyer FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}

/// The idempotency key of the bid that won the round slot `slot_id` was sold from, or `None` for a
/// slot no round sold (a buy-now), an unknown slot, or a leader whose reference no caller key
/// minted (spec 033).
///
/// Read off the ROUND's leader rather than the slot's capture: under the hold lane the slot is
/// funded by the close's own capture (`close:{round}:capture`), which names no request, while the
/// round keeps the leader's reference after it closes (`close_round`).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn winning_bid_key(conn: &mut PgConnection, slot_id: &str) -> Result<Option<String>> {
    let money_ref: Option<Option<String>> = sqlx::query_scalar(
        "SELECT r.leader_money_ref
           FROM p_auction.slot s JOIN p_auction.round r ON r.id = s.round_id
          WHERE s.id = $1 AND r.leader_bidder = s.buyer",
    )
    .bind(slot_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(money_ref
        .flatten()
        .as_deref()
        .and_then(engine::bid_key_of)
        .map(str::to_owned))
}

/// The idempotency key of the request that bought each of `slot_ids`, as `(slot id, key)`. A slot
/// whose money names no request is absent.
///
/// A buy-now's and a fixed-price sale's capture names its own request; a slot an auction sold is
/// captured by the close, so its key is the winning bid's ([`winning_bid_key`]).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn sale_request_keys(
    conn: &mut PgConnection,
    slot_ids: &[String],
) -> Result<Vec<(String, String)>> {
    let rows: Vec<(String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT s.id, s.capture_ref, r.leader_money_ref
           FROM p_auction.slot s
           LEFT JOIN p_auction.round r ON r.id = s.round_id AND r.leader_bidder = s.buyer
          WHERE s.id = ANY($1)",
    )
    .bind(slot_ids)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(rows
        .into_iter()
        .filter_map(|(slot, capture, leader)| {
            let capture = capture.as_deref();
            let key = capture
                .and_then(engine::bid_key_of)
                .or_else(|| capture.and_then(engine::purchase_key_of))
                .or_else(|| leader.as_deref().and_then(engine::bid_key_of))?
                .to_owned();
            Some((slot, key))
        })
        .collect())
}

/// Reads one sold slot as a billing block by its capture reference (the sale's identity). `None`
/// if no slot carries it.
///
/// The read-only twin of [`lock_slot_by_capture`], for a consumer of `time.slot_ended` rows written
/// before the event named its slot (spec 033's version 2 adds `slot_id`): the Gauzy connector finds
/// the slot by the sale it does name. No lock, for the reason [`sold_block`] takes none.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn sold_block_by_capture(
    conn: &mut PgConnection,
    capture_ref: &str,
) -> Result<Option<SoldBlock>> {
    let id: Option<String> =
        sqlx::query_scalar("SELECT id FROM p_auction.slot WHERE capture_ref = $1")
            .bind(capture_ref)
            .fetch_optional(&mut *conn)
            .await
            .map_err(upstream)?;
    match id {
        Some(id) => sold_block(conn, &id).await,
        None => Ok(None),
    }
}

/// When the capture behind a sale LANDED — its rail call's last state change, where that state is
/// `succeeded` — or `None` when it has not. A call reconciled by hand is recorded through the same
/// `finish` the dispatcher uses (`ever-now-admin reconcile-capture`), so this is when the money was
/// known to have arrived, not when it was first asked for (spec 033).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn capture_landed_at(
    conn: &mut PgConnection,
    capture_ref: &str,
) -> Result<Option<OffsetDateTime>> {
    sqlx::query_scalar(
        "SELECT updated_at FROM ever_now_rail_call
          WHERE movement_key = $1 AND state = 'succeeded'",
    )
    .bind(engine::capture_movement_key(capture_ref))
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// Moves the close of an escrowed sale's refusal window (spec 033).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn set_release_at(
    conn: &mut PgConnection,
    slot_id: &str,
    at: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.slot SET release_at = $2 WHERE id = $1 AND release_at IS NOT NULL",
    )
    .bind(slot_id)
    .bind(at)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Locks a slot by its capture reference — how the silence-release job addresses it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Invalid`] on an unreadable row.
pub async fn lock_slot_by_capture(
    conn: &mut PgConnection,
    capture_ref: &str,
) -> Result<Option<SlotRow>> {
    let Some(row) = sqlx::query(
        "SELECT id, seller, buyer, amount_minor, currency, charged_minor, capture_ref,
                release_state, release_at, start_at, end_at, trial_application_id
         FROM p_auction.slot WHERE capture_ref = $1 FOR UPDATE",
    )
    .bind(capture_ref)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    else {
        return Ok(None);
    };
    slot_row_from(&row).map(Some)
}

/// A slot's timing, as the transfer job needs it: when it ends, and how long it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotWindow {
    /// When the slot ends — the refusal window opens here (D79).
    pub end: OffsetDateTime,
    /// The block length, which sizes the refusal window.
    pub block: Duration,
    /// How much time was bought: the block, or a pool's hours, which are used over weeks.
    pub bought: Duration,
}

/// The slot's end and block length.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn slot_window(conn: &mut PgConnection, slot_id: &str) -> Result<Option<SlotWindow>> {
    let row = sqlx::query(
        "SELECT s.start_at, s.end_at, p.minutes_total
           FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
          WHERE s.id = $1",
    )
    .bind(slot_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    row.map(|row| {
        let start: OffsetDateTime = row.try_get("start_at").map_err(upstream)?;
        let end: OffsetDateTime = row.try_get("end_at").map_err(upstream)?;
        let pooled: Option<i32> = row.try_get("minutes_total").map_err(upstream)?;
        let block = end - start;
        let bought = pooled.map_or(block, |minutes| Duration::minutes(i64::from(minutes)));
        Ok(SlotWindow { end, block, bought })
    })
    .transpose()
}

/// The slot's start, read for the buyer's pre-start cancellation boundary.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn slot_start(conn: &mut PgConnection, slot_id: &str) -> Result<Option<OffsetDateTime>> {
    sqlx::query_scalar("SELECT start_at FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}

/// The database's own clock, **sampled now** rather than at the transaction's start.
///
/// # Why this exists and why it is a separate statement
///
/// Spec 015 FR-007 requires the pre-start boundary to be decided against time read AFTER the row
/// lock is held. The reason is a race: two cancellations, or a cancellation and the slot starting,
/// must not both be able to see "before start". Whoever loses the lock has to re-read the clock
/// and find it has moved.
///
/// 🔑 `clock_timestamp()`, never `now()`. Postgres's `now()` is `transaction_timestamp()` — the
/// moment the TRANSACTION began, which is before the lock was taken and does not advance while the
/// caller waits for it. A cancellation that blocked for a minute behind another transaction would
/// read the clock as it was a minute ago and admit a slot that had since started. `mail.rs` and
/// the mail drain already take this care for the same reason.
///
/// And it is its own statement rather than a column on the locking SELECT, so that "after the
/// lock" is unambiguous: within one statement the order of row locking and target-list evaluation
/// is the planner's business, and this boundary decides whether money moves.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn db_clock(conn: &mut PgConnection) -> Result<OffsetDateTime> {
    sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)
}

/// The key of the transfer already made for a slot, if any.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn transfer_key(conn: &mut PgConnection, slot_id: &str) -> Result<Option<String>> {
    sqlx::query_scalar("SELECT transfer_key FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
        .map(Option::flatten)
}

/// The price of everything `buyer` won since `since`, minor units: D115's buyer volume (FR-003).
///
/// One row per won sale, at its price (the fee is not volume). A trial's fee is no price of time, so
/// it is not volume either (spec 040 FR-013). A refunded sale is removed, and so
/// is a sale whose capture the rail declined or failed: the buyer never paid for it, so it cannot
/// move them toward the Pro rate. A capture still in flight counts, because the sale stands until
/// the rail says otherwise. Beaten bids never made a slot and never count; rank claims and
/// activation are other plugins' and never reach this table.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn buyer_volume_since(
    conn: &mut PgConnection,
    buyer: &str,
    since: OffsetDateTime,
) -> Result<i64> {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(s.amount_minor), 0)::bigint
           FROM p_auction.slot s
           LEFT JOIN ever_now_rail_call rc ON rc.movement_key = $3 || s.capture_ref
          WHERE s.buyer = $1
            AND s.created_at >= $2
            AND s.trial_application_id IS NULL
            AND s.release_state <> 'refunded'
            AND (rc.state IS NULL OR rc.state NOT IN ('declined', 'failed_permanent', 'parked'))",
    )
    .bind(buyer)
    .bind(since)
    .bind(engine::capture_movement_key(""))
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// Makes one buyer's purchases from one workspace wait for each other, to the end of the transaction:
/// two sold at the same moment would otherwise both read that there is none before them. Taken once the
/// sale's `slot` row is written and before anything touches the ledger.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn lock_first_purchase(
    conn: &mut PgConnection,
    workspace: &str,
    buyer: &str,
) -> Result<()> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("first-purchase:{workspace}:{buyer}"))
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// Whether `buyer` bought from any of `sellers` before, other than in the sale `excluding` — the
/// question behind `time.slot_won`'s `first_purchase` (spec 033 FR-005).
///
/// A sale only counts if it stood: a refunded one (cancelled before its start, or a refusal
/// upheld) and one whose capture the rail declined or failed for good are not purchases the buyer
/// made. The same condition [`buyer_volume_since`] counts a buyer's volume by; a capture still in
/// flight counts, because the sale stands until the rail says otherwise.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn bought_before(
    conn: &mut PgConnection,
    buyer: &str,
    sellers: &[String],
    excluding: &str,
) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM p_auction.slot s
               LEFT JOIN ever_now_rail_call rc ON rc.movement_key = $4 || s.capture_ref
              WHERE s.buyer = $1 AND s.seller = ANY($2) AND s.id <> $3
                AND s.release_state <> 'refunded'
                AND (rc.state IS NULL OR rc.state NOT IN ('declined', 'failed_permanent', 'parked')))",
    )
    .bind(buyer)
    .bind(sellers)
    .bind(excluding)
    .bind(engine::capture_movement_key(""))
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// A sold block's start and end, by its capture reference — read without a lock, for a caller
/// that only needs to know whether those instants have passed (the rail dispatcher, when the
/// capture lands).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn window_by_capture(
    conn: &mut PgConnection,
    capture_ref: &str,
) -> Result<Option<(OffsetDateTime, OffsetDateTime)>> {
    sqlx::query_as("SELECT start_at, end_at FROM p_auction.slot WHERE capture_ref = $1")
        .bind(capture_ref)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}

/// The sold slot `capture_ref` funds, or `None` — what a transfer of that capture paid for (spec 033
/// FR-016's `sale` line).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn slot_of_capture(conn: &mut PgConnection, capture_ref: &str) -> Result<Option<String>> {
    sqlx::query_scalar("SELECT id FROM p_auction.slot WHERE capture_ref = $1")
        .bind(capture_ref)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}

/// The application the sale of a capture was a trial for; `None` for every other sale.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn trial_of_capture(
    conn: &mut PgConnection,
    capture_ref: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar("SELECT trial_application_id FROM p_auction.slot WHERE capture_ref = $1")
        .bind(capture_ref)
        .fetch_optional(&mut *conn)
        .await
        .map(Option::flatten)
        .map_err(upstream)
}

/// The standing sale of a trial application, if it has one: neither void nor refunded.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn slot_of_trial(
    conn: &mut PgConnection,
    application_id: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar(
        "SELECT id FROM p_auction.slot
          WHERE trial_application_id = $1 AND release_state NOT IN ('void', 'refunded')",
    )
    .bind(application_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)
}

/// A trial whose fee the seller has been credited, as the wallet needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CreditedTrial {
    /// The fee.
    pub fee: Money,
    /// When the seller was credited.
    pub settled_at: OffsetDateTime,
    /// When the trial starts: the fee is paid out counting from here (spec 040 FR-015).
    pub start_at: OffsetDateTime,
}

/// The seller's trials that start after `since` and whose fee still stands.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Invalid`] on an unreadable currency.
pub async fn trials_starting_after(
    conn: &mut PgConnection,
    seller: &str,
    since: OffsetDateTime,
) -> Result<Vec<CreditedTrial>> {
    let rows = sqlx::query(
        "SELECT amount_minor, currency, settled_at, start_at FROM p_auction.slot
          WHERE seller = $1 AND trial_application_id IS NOT NULL AND settled_at IS NOT NULL
            AND start_at > $2 AND release_state <> 'refunded'
          ORDER BY start_at",
    )
    .bind(seller)
    .bind(since)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let code: String = row.try_get("currency").map_err(upstream)?;
            Ok(CreditedTrial {
                fee: Money::from_minor(
                    row.try_get("amount_minor").map_err(upstream)?,
                    Currency::from_code(&code)?,
                ),
                settled_at: row.try_get("settled_at").map_err(upstream)?,
                start_at: row.try_get("start_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// What the rail said about the capture that is supposed to fund a transfer.
///
/// `None` means no call was ever recorded for it — which is NOT the same as a call that failed,
/// and both are answered the same way by the caller: do not pay out. The distinction is kept here
/// rather than collapsed to a boolean because the reason belongs in the skip message a reader of
/// the job log sees.
///
/// The key is composed by [`engine::capture_movement_key`], which is the single place that
/// composition lives — the settlement pass joins on the same expression
/// (`crates/plugins/auction/src/settlement.rs`), and two spellings of one key would be a gate that
/// silently matches nothing.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn capture_rail_state(
    conn: &mut PgConnection,
    capture_ref: &str,
) -> Result<Option<String>> {
    sqlx::query_scalar("SELECT state FROM ever_now_rail_call WHERE movement_key = $1")
        .bind(engine::capture_movement_key(capture_ref))
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}

/// Records that a slot's transfer was booked — the guard that makes the transfer job idempotent.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn mark_transferred(
    conn: &mut PgConnection,
    slot_id: &str,
    key: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.slot SET transfer_key = $2, transferred_at = $3
          WHERE id = $1 AND transfer_key IS NULL",
    )
    .bind(slot_id)
    .bind(key)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Moves a slot's release gate to a new state.
///
/// # `settled_at` rides along on `released`
///
/// This is the escrow lane's half of the settle stamp; [`record_sale`] holds the immediate lane's.
/// `'released'` is the only transition by which escrowed money becomes the seller's, so it is the
/// only one that may write `settled_at`, and it writes it here rather than at the call sites
/// because there are two of those (the buyer's confirm and the silence timer) and a stamp missing
/// from either one would zero that seller's public track record with no way to tell it apart from
/// a seller who has never sold.
///
/// `COALESCE` keeps it write-once: a re-release of an already-settled slot cannot move the date
/// the money landed. A move to `'refunded'` leaves it alone — but note that a refund AFTER a
/// release is an unwind, and the readers exclude `release_state = 'refunded'` explicitly rather
/// than trusting the stamp's absence.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
/// # `void` clears `settled_at` (spec 033)
///
/// `settled_at` is "this money is the seller's", and every reader of sold time, buyers and GMV — the
/// earned pool's hours and "Time sold", `seller_stats`, `seller_track`, `/v1/stats`, the share
/// card — counts a slot by it, beside `release_state <> 'refunded'`. A sale on the ordinary lane is
/// stamped at close; when its capture is then declined the block is voided, and the stamp is
/// cleared HERE, in the one writer, so every reader drops it at once rather than each learning a
/// new state to exclude.
pub async fn set_release_state(
    conn: &mut PgConnection,
    slot_id: &str,
    state: &str,
    note: Option<&str>,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.slot SET
             release_state = $2,
             disputed_at = CASE WHEN $2 = 'disputed' THEN $4 ELSE disputed_at END,
             dispute_note = COALESCE($3, dispute_note),
             resolved_at = CASE WHEN $2 IN ('released', 'refunded') AND release_state = 'disputed'
                                THEN $4 ELSE resolved_at END,
             settled_at = CASE WHEN $2 = 'released' THEN COALESCE(settled_at, $4)
                               WHEN $2 = 'void' THEN NULL
                               ELSE settled_at END
         WHERE id = $1",
    )
    .bind(slot_id)
    .bind(state)
    .bind(note)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// A seller's market track record, as the boards display it (D48's second and third signals).
#[derive(Debug, Clone, serde::Serialize)]
pub struct SellerStats {
    /// The seller.
    pub seller: String,
    /// Total time sold, in seconds — SETTLED slots only: money that actually moved to this
    /// seller, which is the same clock the `earned` column beside it runs on.
    ///
    /// Not `done` slots only ("a scheduled slot is a promise, not a track record"): the sentiment
    /// is right and the predicate is dead, because nothing in production writes `status = 'done'`
    /// (see the `20260905120000_slot_settled_at` migration), so it would return 0 for every real
    /// seller while `earned_minor` beside it returned the money from the very same sale. Two columns of one row cannot run on two clocks; this is the clock the money uses.
    pub seconds_sold: i64,
    /// The block this seller sells, in nanoseconds (from their listing).
    pub block_nanos: i64,
    /// **How many DIFFERENT buyers those delivered seconds went to** — the denominator D10 puts
    /// *beside the rate*, and the one user-visible half of the wash-trade defences that ruling
    /// makes product requirements rather than post-launch hardening.
    ///
    /// It was on [`SellerTrack`] (one seller, the profile) and nowhere on a board row, so
    /// `1,232h · $688,275` on the front page was indistinguishable from the same two figures
    /// produced by a single counterparty paying one seller over and over — which is the exact
    /// reading D10 exists to prevent, on the exact surface where a stranger forms their first
    /// impression of a market.
    ///
    /// Same `done`-only filter as [`SellerStats::seconds_sold`], and for the same reason: a
    /// scheduled slot is a promise, and a buyer who has booked but not been served has not yet
    /// proved anything about this seller's reach. It counts buyer IDENTITIES as recorded, so it
    /// is an upper bound on independence — catching two accounts held by one person is the
    /// linkage half of D10 and it is not built. The row therefore says "sold to N buyers", a
    /// count of something that happened, and never presents it as evidence of anything.
    pub distinct_buyers: i64,
    /// **Whether this seller has paused time sales** (D43).
    ///
    /// Carried on the BOARD read, not only on the profile, because D43 rule 4 is a rule about
    /// boards: *"Boards still show them, labelled honestly. A paused seller keeps their rank
    /// position with a clear indicator ('not selling right now'). Hiding them would silently
    /// devalue a paid claim; showing them unlabelled would waste buyers' clicks."* Rule 5 says it
    /// on the profile; without rule 4, a buyer clicking a paid #3 row would land on "Not selling
    /// right now" with no warning.
    ///
    /// It is the LISTING's flag — the seller's intention — exactly as `market_state` reads it, so
    /// the board and the profile cannot disagree about whether somebody is selling.
    pub paused: bool,
}
/// The seconds a sale counts for in its seller's record: a block's length, and of a pool the minutes
/// its buyer has used (spec 039 FR-026), never the weeks they can be used in. For a query that reads
/// the slot as `s` and its pool, left-joined, as `p`.
macro_rules! time_used {
    () => {
        "CASE WHEN p.id IS NULL THEN EXTRACT(EPOCH FROM (s.end_at - s.start_at))
              ELSE p.drawn_minutes * 60 END"
    };
}

/// Each seller's delivered seconds, split by BUYER — the input D10's counted-hours cap needs.
///
/// # Why this is a separate read from `seller_stats`
///
/// `seller_stats` answers one row per seller; this answers one row per `(seller, buyer)` pair, and
/// the two cannot be one query without either fanning the first out or aggregating the second away.
/// It is a fourth indexed read on a board page, on the same `(seller, settled, not refunded)`
/// filter as the seconds beside it — so the two numbers can never disagree about which sales they
/// are made of, which is the failure that would make a withheld figure unanswerable.
///
/// # What the caller must still do
///
/// Nothing here decides identity. FR-041 excludes sales between LINKED accounts before the cap is
/// applied, and linkage is not built (see `ever-now-plugin-risk`); when it is, the exclusion belongs
/// between this read and the allocation, not inside this query — a store that quietly dropped rows
/// on a risk judgement would make the disclosure impossible to explain to the seller it withheld
/// hours from.
///
/// Buyers are DISTINCT rows: one buyer's many purchases are summed here, because the cap is about
/// how much of a record one counterparty accounts for and ten blocks from one person is one
/// counterparty. A seller with no settled sales is absent from the map rather than present with an
/// empty vector — the two mean the same thing to the allocation, and the absence costs a row.
///
/// # The buyer's identity travels with their seconds, and that is load-bearing
///
/// It would be smaller to return the seconds alone — the allocation never reads who paid them. But
/// FR-041 excludes LINKED-account sales before the cap is applied, and an exclusion cannot be made
/// from a list of anonymous numbers. Returning the pair is what lets the composition drop a buyer
/// the rail says is the seller, without this query having to know anything about identity.
///
/// The identity is the buyer as RECORDED, which for an authed buyer is their account ULID. It is
/// not a verified-distinct human, and nothing here pretends otherwise.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn seller_hours_by_buyer(
    conn: &mut PgConnection,
    sellers: &[String],
) -> Result<HashMap<String, Vec<(String, i64)>>> {
    if sellers.is_empty() {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query(concat!(
        "SELECT s.seller, s.buyer, SUM(",
        time_used!(),
        ")::bigint AS seconds
               FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
              WHERE s.seller = ANY($1)
                AND s.settled_at IS NOT NULL
                AND s.release_state <> 'refunded'
              GROUP BY s.seller, s.buyer"
    ))
    .bind(sellers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut by_seller: HashMap<String, Vec<(String, i64)>> = HashMap::new();
    for row in &rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        let buyer: String = row.try_get("buyer").map_err(upstream)?;
        let seconds: Option<i64> = row.try_get("seconds").map_err(upstream)?;
        by_seller
            .entry(seller)
            .or_default()
            .push((buyer, seconds.unwrap_or(0)));
    }
    Ok(by_seller)
}

/// Every seller's seconds SETTLED in `[since, until)` (`None` leaves that side open), split by
/// buyer: [`seller_hours_by_buyer`]'s rows for a span of the whole market rather than for a page of
/// sellers. What a global board's "time sold" counter is composed from (D114's spans).
///
/// The same filter as every other track-record read (settled, not refunded), dated by
/// `settled_at`: the moment the sale's money reached the seller, which is also the moment the
/// ledger dates the seller's credit by. So a span's time sold and its earnings are made of one set
/// of sales, and a slot settling is what moves both.
///
/// Dated by the stamp, never by `start_at`: a block bought today for next week is time SOLD today.
/// A pool's hours are dated one report at a time, each by its own settlement, and a correction by its
/// own day, as the ledger dates their money (spec 039 FR-026): a span can therefore come out negative
/// for a buyer whose hours were only corrected in it.
/// The bounds are written as `COALESCE` ranges rather than `$1 IS NULL OR …`, so a generic plan can
/// still walk `slot_settled` for a bounded span instead of scanning every slot ever sold.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn hours_by_buyer_settled_in(
    conn: &mut PgConnection,
    since: Option<OffsetDateTime>,
    until: Option<OffsetDateTime>,
) -> Result<HashMap<String, Vec<(String, i64)>>> {
    let rows = sqlx::query(
        "WITH span AS (
             SELECT COALESCE($1::timestamptz, '-infinity'::timestamptz) AS since,
                    COALESCE($2::timestamptz, 'infinity'::timestamptz) AS until)
         SELECT seller, buyer, SUM(seconds)::bigint AS seconds FROM (
             SELECT s.seller, s.buyer, EXTRACT(EPOCH FROM (s.end_at - s.start_at)) AS seconds
               FROM p_auction.slot s
              WHERE s.settled_at IS NOT NULL
                AND s.settled_at >= (SELECT since FROM span)
                AND s.settled_at <  (SELECT until FROM span)
                AND s.release_state <> 'refunded'
                AND NOT EXISTS (SELECT 1 FROM p_auction.pool p WHERE p.slot_id = s.id)
             UNION ALL
             SELECT s.seller, s.buyer, x.minutes * 60
               FROM p_auction.pool_slice x
               JOIN p_auction.pool p ON p.id = x.pool_id
               JOIN p_auction.slot s ON s.id = p.slot_id
              WHERE x.version_id IS NOT NULL
                AND x.settled_at >= (SELECT since FROM span)
                AND x.settled_at <  (SELECT until FROM span)
                AND s.release_state <> 'refunded'
             UNION ALL
             SELECT s.seller, s.buyer, -r.minutes * 60
               FROM p_auction.pool_reversal r
               JOIN p_auction.pool_slice x ON x.id = r.slice_id
               JOIN p_auction.pool p ON p.id = x.pool_id
               JOIN p_auction.slot s ON s.id = p.slot_id
              WHERE r.reversed_at >= (SELECT since FROM span)
                AND r.reversed_at <  (SELECT until FROM span)
                AND s.release_state <> 'refunded') sold
          GROUP BY seller, buyer",
    )
    .bind(since)
    .bind(until)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut by_seller: HashMap<String, Vec<(String, i64)>> = HashMap::new();
    for row in &rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        let buyer: String = row.try_get("buyer").map_err(upstream)?;
        let seconds: Option<i64> = row.try_get("seconds").map_err(upstream)?;
        by_seller
            .entry(seller)
            .or_default()
            .push((buyer, seconds.unwrap_or(0)));
    }
    Ok(by_seller)
}

/// Each of `sellers`' billing modes (spec 037 FR-018) and whether their sales are pools, for the badge
/// on their board rows (FR-021). A seller with no listing, or a listing with no billing mode, is absent from the map.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn billing_modes(
    conn: &mut PgConnection,
    sellers: &[String],
) -> Result<HashMap<String, (BillingMode, bool)>> {
    let rows = sqlx::query(
        "SELECT seller, billing_mode, settlement = 'pool' AS is_pool FROM p_auction.listing
          WHERE seller = ANY($1) AND billing_mode IS NOT NULL",
    )
    .bind(sellers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut modes = HashMap::with_capacity(rows.len());
    for row in rows {
        let seller: String = row.try_get("seller").map_err(upstream)?;
        let token: String = row.try_get("billing_mode").map_err(upstream)?;
        // The column's CHECK admits only the two tokens; one that does not parse is skipped rather
        // than shown as a badge nobody defined.
        if let Some(mode) = BillingMode::parse(&token) {
            modes.insert(seller, (mode, row.try_get("is_pool").map_err(upstream)?));
        }
    }
    Ok(modes)
}

/// Track records for a set of sellers, one query.
///
/// Written for board composition (up to ~50 sellers per call), which is why it takes the set:
/// per-row queries against a 150k-slot table would be fifty round trips per page render.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn seller_stats(conn: &mut PgConnection, sellers: &[String]) -> Result<Vec<SellerStats>> {
    if sellers.is_empty() {
        return Ok(Vec::new());
    }
    let rows = sqlx::query(concat!(
        "SELECT l.seller,
                COALESCE((SELECT SUM(",
        time_used!(),
        ")::bigint
                          FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
                          WHERE s.seller = l.seller
                            AND s.settled_at IS NOT NULL
                            AND s.release_state <> 'refunded'), 0) AS seconds_sold,
                -- D10's denominator, on the same SETTLED filter as the seconds above: the
                -- slots table already knows each sale's buyer, so the count the ruling names as
                -- DISPLAYED needs no linkage engine, no fingerprinting and no new table. One more
                -- correlated subquery on a read that already runs two.
                COALESCE((SELECT COUNT(DISTINCT s.buyer)::bigint
                          FROM p_auction.slot s
                          WHERE s.seller = l.seller
                            AND s.settled_at IS NOT NULL
                            AND s.release_state <> 'refunded'), 0) AS distinct_buyers,
                l.block_nanos,
                -- D43 rule 4: the board shows a paused seller, LABELLED. Read from the listing so
                -- the board and the profile answer from one field.
                l.paused
         FROM p_auction.listing l
         WHERE l.seller = ANY($1)"
    ))
    .bind(sellers)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(SellerStats {
                seller: row.try_get("seller").map_err(upstream)?,
                seconds_sold: row.try_get("seconds_sold").map_err(upstream)?,
                block_nanos: row.try_get("block_nanos").map_err(upstream)?,
                distinct_buyers: row.try_get("distinct_buyers").map_err(upstream)?,
                paused: row.try_get("paused").map_err(upstream)?,
            })
        })
        .collect()
}

/// One seller's PUBLIC track record, as a profile states it.
///
/// # Why this is a second function beside [`SellerStats`] rather than three more columns on it
///
/// [`seller_stats`] answers a board's question about up to fifty sellers at once, and it answers
/// exactly the two things D48 puts in a board column. A profile asks a different question about
/// **one** seller, and asks more of it: not just how much time was delivered but how many separate
/// commitments that was, when the seller started, and whether any of it was recent. Widening the
/// board's batch read with three columns it never renders would make the busiest page in the
/// product pay for the quietest one.
///
/// # Every field here is a COUNTED fact, and that is a constraint rather than a description
///
/// Spec 018 FR-076 forbids a public feedback aggregate until gate 018-007 defines eligibility,
/// weighting, suppression and display, and FR-075 keeps buyers anonymous. So there is deliberately
/// no rating, no review count, no confirmation rate and — the tempting one — **no on-time
/// percentage**: `p_auction.slot` carries a `moved` status, and dividing it by the rest would
/// manufacture precisely the average that ruling names. Blocks delivered, time delivered and two
/// dates are things that happened; a percentage is a judgement.
///
/// `done` only, for the same reason [`SellerStats::seconds_sold`] is `done` only: a scheduled slot
/// is a promise, not a track record.
#[derive(Debug, Clone)]
pub struct SellerTrack {
    /// When this seller first listed time — the "selling since" date.
    pub listed_since: OffsetDateTime,
    /// How many blocks have been delivered. Zero is a real answer: a new seller.
    pub blocks_done: i64,
    /// Total delivered time, in seconds.
    pub seconds_done: i64,
    /// When the most recent delivered block ended, or `None` when none has.
    ///
    /// The liveness half of a track record. A seller with forty blocks whose last one ended in
    /// March is a different proposition from one who finished yesterday, and a total alone cannot
    /// tell them apart.
    pub last_delivered_at: Option<OffsetDateTime>,
    /// How many DIFFERENT buyers those delivered blocks were sold to.
    ///
    /// **The denominator, and it is the one user-visible half of D10** — which lists *"sold to N
    /// distinct buyers displayed beside the rate"* among the wash-trade defences it rules are
    /// product requirements rather than post-launch hardening.
    ///
    /// Without it `412 blocks · 103h · $2,480` is indistinguishable from the same three figures
    /// produced by one counterparty paying a seller repeatedly, which is exactly the reading the
    /// ruling exists to prevent. A reader cannot judge a total until they know how many people
    /// stand behind it, and this is the cheap half: the slots table already knows each sale's
    /// buyer, so the count needs no linkage engine, no fingerprinting and no new table.
    ///
    /// It is a COUNT, like everything else here — not a ratio, not a concentration score. "One
    /// buyer accounts for 80% of this seller" would be a judgement, and D10's ≤50% rule is
    /// enforcement rather than display. Counting distinct buyers is a fact that happened.
    ///
    /// **It counts buyer IDENTITIES as recorded, not verified-distinct humans.** Two accounts held
    /// by one person count as two here; catching that is the linkage half of D10 and it is not
    /// built. The number is therefore an upper bound on independence, which is why the page states
    /// it as a count of buyers rather than as evidence of anything.
    ///
    /// The surfaces say so in the label rather than only here. They read **"sold to N separate
    /// buyer accounts"**, not "N distinct buyers": "distinct" would be the word doing the
    /// independence work this paragraph says the query cannot do. When
    /// `crates/plugins/risk` lands and this becomes a count of separate UNLINKED accounts, the
    /// label changes with it — in `apps/web/src/profile/view.ts` and its markdown twin, which are
    /// worded identically for that reason.
    pub distinct_buyers: i64,
}

/// One seller's public track record, or `None` when they have never listed time.
///
/// `None` is not "no sales" — it is "no listing", which is a different sentence on the page: a
/// seller who never listed is not selling, while a seller who listed yesterday and sold nothing is
/// new. Spec 018 FR-008 is the rule this shape exists to keep: missing data is absent, never zero.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn seller_track(conn: &mut PgConnection, seller: &str) -> Result<Option<SellerTrack>> {
    let row = sqlx::query(
        // SETTLED, not `done`: no production writer sets `status = 'done'`, so reading it would
        // make every figure below 0 on the profile of a seller whose `earned_minor` — computed one
        // function away, from the ledger — is four figures. See the
        // `20260905120000_slot_settled_at` migration for why the column exists and why the writers
        // do not set `done` instead.
        //
        // A pool counts as one sale, its time is what was used of it, and what it says of how recent
        // this seller is, is its last report.
        concat!(
            "SELECT l.created_at AS listed_since,
                COALESCE((SELECT COUNT(*)::bigint FROM p_auction.slot s
                          WHERE s.seller = l.seller
                            AND s.settled_at IS NOT NULL
                            AND s.release_state <> 'refunded'), 0) AS blocks_done,
                COALESCE((SELECT SUM(",
            time_used!(),
            ")::bigint
                          FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
                          WHERE s.seller = l.seller
                            AND s.settled_at IS NOT NULL
                            AND s.release_state <> 'refunded'), 0) AS seconds_done,
                (SELECT MAX(CASE WHEN p.id IS NULL THEN s.end_at ELSE p.last_report_at END)
                   FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
                  WHERE s.seller = l.seller
                    AND s.settled_at IS NOT NULL
                    AND s.release_state <> 'refunded') AS last_delivered_at,
                -- The same settled-only filter as the three above, deliberately: money that has
                -- not moved proves nothing about this seller's reach, and a buyer whose purchase
                -- was refunded is not a buyer who was served. Counting either would inflate the
                -- denominator D10 asks a reader to divide by.
                COALESCE((SELECT COUNT(DISTINCT s.buyer)::bigint FROM p_auction.slot s
                          WHERE s.seller = l.seller
                            AND s.settled_at IS NOT NULL
                            AND s.release_state <> 'refunded'), 0) AS distinct_buyers
         FROM p_auction.listing l
         WHERE l.seller = $1"
        ),
    )
    .bind(seller)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Ok(None);
    };
    Ok(Some(SellerTrack {
        listed_since: row.try_get("listed_since").map_err(upstream)?,
        blocks_done: row.try_get("blocks_done").map_err(upstream)?,
        seconds_done: row.try_get("seconds_done").map_err(upstream)?,
        last_delivered_at: row.try_get("last_delivered_at").map_err(upstream)?,
        distinct_buyers: row.try_get("distinct_buyers").map_err(upstream)?,
    }))
}

/// A sale whose money reached the seller and whose buyer has since refused it.
///
/// # Why the wallet needs this and cannot compute it
///
/// A refusal moves NO money — `service::dispute_release` is explicit about it, and that is the
/// right design: freezing is not taking. But the wallet's every figure is derived from
/// `ledger_posting`, so a wallet reading the ledger alone cannot tell a settled sale that is
/// disputed from one that is not. The result was two parties told opposite things about the same
/// $58.50 at the same moment: the buyer's Purchases panel read *"The seller is not paid while this
/// is open"*, the seller's Sales row read *"This sale is not paid out while that is open"*, and
/// the Wallet — the panel that Sales row sends the seller to for the payable date — read
/// *"Earned $58.50 · Held $58.50 — becomes payable 72 hours after it settles"*.
///
/// So the fact lives here, where the gate is stored, and travels to the wallet through the API
/// rather than through a cross-schema read: `p_auction` is this plugin's and nothing else may
/// touch it (D21.1).
#[derive(Debug, Clone)]
pub struct FrozenSale {
    /// The slot under refusal.
    pub slot_id: String,
    /// The winning bid — what the seller's net is computed FROM, never the charge. The seller
    /// never receives the buyer fee, so quoting `charged_minor` here would overstate the freeze.
    pub bid: Money,
    /// When this sale's money settled to the seller. Always `Some` for a row this query returns,
    /// and carried rather than assumed because the wallet's guard window is measured against it:
    /// money that is BOTH inside its payout guard and frozen by a refusal must be subtracted once,
    /// not twice.
    pub settled_at: OffsetDateTime,
    /// The capture this sale was paid by, which names its settlement in the ledger: the wallet
    /// reads the seller's POSTED net from that entry (D115 prices the seller fee by the month's
    /// volume at settlement, so it cannot be recomputed from the bid). `None` on a slot written
    /// before the column existed.
    pub capture_ref: Option<String>,
}

/// The sales of `seller` whose money is in their wallet and whose buyer has refused them. Hours paid
/// out as they are used are not here: they reach the wallet part by part ([`crate::pool::unpaid`]).
///
/// **Settled only.** A refusal on the escrow lane arrives before the settle, so the seller was
/// never credited and the wallet has nothing to freeze — showing a figure there would invent one.
/// `settled_at IS NOT NULL` is the same predicate `seller_track` and `/stats` use for "this money
/// is the seller's", so the two cannot drift into describing different sets of sales.
///
/// `refunded` is deliberately not here either — and **not because the wallet's `paid_out`
/// already accounts for it.** It does not:
/// `ever_now_plugin_wallet::store::DISBURSEMENT_ENTRY_KINDS` is `money.paid_out`,
/// `money.transferred` and their two reversals, and **no refund kind is in it**. A refund is not a
/// disbursement toward the seller and never reaches that figure.
///
/// The real reason `refunded` is absent is the same as the first paragraph's: on the only lane
/// where `refunded` is reachable today — escrow — the refusal lands *before* the settle, so the
/// seller was never credited and there is nothing to freeze. The right answer, reached by a wrong
/// route, which is exactly the shape that survives a refactor and then stops being true.
///
/// 🔴 **The condition to re-check the day a settled sale can reach `refunded`.** That is the
/// settled-at-sale lane, where `service::resolve_dispute` currently refuses to uphold a refusal at
/// all because reversing the seller's credit is not built. Whichever way that is resolved:
///
/// - if the credit is **reversed**, the ledger nets it away and this query is right to ignore the
///   slot — the money is gone from `earned`, so freezing it would subtract it twice;
/// - if the credit is **never created** (the settle deferred to window close), the slot has no
///   `settled_at` and this query never saw it anyway.
///
/// What must never happen is a slot reaching `refunded` with its credit **still standing**: it
/// would drop out of this freeze while the ledger still counts it, and the seller's "Available now"
/// would RISE at the moment their buyer was refunded. Neither candidate mechanism produces that
/// state, and nothing here defends against it — so this note is the defence.
///
/// This answers one question — *of what I have, what is frozen* — and a figure that mixed in money
/// the seller never had could exceed their balance.
///
/// # 🛑 Unbounded on purpose — do not add a LIMIT
///
/// Every other read on this page is capped, and this one must not be. A truncated freeze
/// UNDERSTATES it, and the number it understates is the one that decides whether money is shown
/// as payable — so a `LIMIT 50` here would quietly move a refused sale into "Available now", which
/// is the exact defect this function was written to close. The population is a seller's OPEN
/// disputes, which is a handful for anybody legitimate and a fraud signal for anybody else; the
/// answer to a seller with hundreds of them is a review, not a page-size.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure; [`EverNowError::Invalid`] on an unparseable stored
/// currency, which is a broken row rather than a number to guess at.
pub async fn frozen_by_refusal(conn: &mut PgConnection, seller: &str) -> Result<Vec<FrozenSale>> {
    let rows = sqlx::query(
        "SELECT id, amount_minor, currency, settled_at, capture_ref
         FROM p_auction.slot
         WHERE seller = $1 AND release_state = 'disputed' AND settled_at IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM p_auction.pool p WHERE p.slot_id = slot.id)
         ORDER BY settled_at",
    )
    .bind(seller)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let code: String = row.try_get("currency").map_err(upstream)?;
            let currency = Currency::from_code(&code)?;
            let minor: i64 = row.try_get("amount_minor").map_err(upstream)?;
            Ok(FrozenSale {
                slot_id: row.try_get("id").map_err(upstream)?,
                bid: Money::from_minor(minor, currency),
                settled_at: row.try_get("settled_at").map_err(upstream)?,
                capture_ref: row.try_get("capture_ref").map_err(upstream)?,
            })
        })
        .collect()
}

/// One sale as the public activity feed shows it.
///
/// **The buyer is not on it, and that is the type doing the enforcing.** The feed is a public,
/// logged-out surface; a struct with no buyer field cannot leak one by a later careless `json!`.
/// The seller is public already — every board row names them.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SaleEvent {
    /// Whose time sold. The feed links this to their profile.
    pub seller: String,
    /// What the buyer paid, minor units — the charged figure (bid + fee) where one was recorded,
    /// otherwise the winning bid. Both are the money that actually moved; neither is a forecast.
    pub amount_minor: i64,
    /// ISO-4217.
    pub currency: String,
    /// RFC3339, when the sale was struck. Sale time, not slot time: the feed reports what just
    /// happened, and a slot bought today for next Tuesday happened today.
    pub at: String,
    /// The same moment as [`Self::at`], unformatted — what a merge across two sources must sort on.
    ///
    /// `#[serde(skip)]`, so no response gains a field: this exists for the comparison, and the
    /// comparison is the whole reason. `at` is RFC3339 with VARIABLE-width fractional seconds, so
    /// two moments a microsecond apart can sort the wrong way round as strings — and the activity
    /// feed sorts a merged list and then TRUNCATES it, which turns a wrong order into a wrong
    /// selection: an item that belongs in the feed dropped, an older one kept.
    #[serde(skip)]
    pub at_utc: OffsetDateTime,
}

/// The most recent sales across every seller, newest first — the other half of the home page's
/// activity feed, which carries time sales beside rank claims deliberately (it is
/// where a cold visitor first learns that time actually sells here).
///
/// Bounded by `created_at DESC` on the `slot_recent` index; `limit` is clamped by the caller.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn recent_sales(conn: &mut PgConnection, limit: i64) -> Result<Vec<SaleEvent>> {
    let rows = sqlx::query(
        // `id` breaks the tie, for the reason the claims query names: two sales created in the
        // same microsecond came back in whatever order the plan produced, so the same feed read
        // twice could differ — and this list is TRUNCATED after a merge, so an unstable order is
        // an unstable membership, not merely an unstable sequence.
        // A trial is not here: the feed shows what time sold for, and its fee is not that.
        "SELECT seller, COALESCE(charged_minor, amount_minor) AS amount_minor, currency, created_at
         FROM p_auction.slot
         WHERE trial_application_id IS NULL
         ORDER BY created_at DESC, id DESC
         LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            let at: OffsetDateTime = row.try_get("created_at").map_err(upstream)?;
            Ok(SaleEvent {
                seller: row.try_get("seller").map_err(upstream)?,
                amount_minor: row.try_get("amount_minor").map_err(upstream)?,
                currency: row.try_get("currency").map_err(upstream)?,
                at: at
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap_or_default(),
                at_utc: at,
            })
        })
        .collect()
}

/// One slot as a dashboard lists it — either side's view; the caller decides whose.
#[derive(Debug, Clone, serde::Serialize)]
pub struct SlotSummary {
    /// The slot's ULID.
    pub id: String,
    /// Who sold the time.
    pub seller: String,
    /// Who bought it — a `guest-…` handle or an account ULID.
    pub buyer: String,
    /// The winning bid, minor units.
    pub amount_minor: i64,
    /// What the buyer was actually charged (bid + fee), minor units.
    pub charged_minor: Option<i64>,
    /// ISO-4217.
    pub currency: String,
    /// RFC3339.
    pub start_at: String,
    /// RFC3339.
    pub end_at: String,
    /// `scheduled` / `running` / `done` / `moved`.
    pub status: String,
    /// The escrow gate: `none` / `pending` / `released` / `disputed` / `refunded`.
    pub release_state: String,
    /// RFC3339, when an escrow gate is pending.
    pub release_at: Option<String>,
    /// RFC3339 — when the settlement window's contact exchange happened (D25/D86). `None` means
    /// the sale's capture has not succeeded at the rail yet, and NOTHING about the counterparty
    /// may be disclosed. It is the one predicate both the mail and the dashboard read.
    pub contact_exchanged_at: Option<String>,
    /// The application a trial was sold for (spec 040); `None` on every other sale.
    pub trial_application_id: Option<String>,
}

/// One bid of a bidder's own history — the dashboard's bids panel (017 US2).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BidSummary {
    /// The bid's ULID.
    pub id: String,
    /// Whose auction it was — a handle, so the panel can link to a real page.
    pub seller: String,
    /// The bid, minor units.
    pub amount_minor: i64,
    /// What was held or captured for it (bid + buyer fee). `None` on a bid placed before the
    /// column existed, which renders as "not known" and never as zero.
    pub charged_minor: Option<i64>,
    /// ISO-4217.
    pub currency: String,
    /// `leading` | `outbid` | `won` | `rejected`.
    pub outcome: String,
    /// RFC3339.
    pub placed_at: String,
    /// The round's state: `open` | `settled` | `lapsed`.
    pub round_status: String,
    /// RFC3339 — when the round closes (or closed).
    pub scheduled_close: String,
    /// What the round's leader stands at, so a rebid can be quoted without a second fetch.
    pub leader_amount_minor: Option<i64>,
    /// The `ever_now_rail_call` movement of the release or refund that displacing this bid booked.
    /// `None` while it still leads, and on a bid displaced before the column existed.
    pub outbid_movement_key: Option<String>,
    /// The slot this bid won, when it won one.
    pub slot_id: Option<String>,
}

/// Where a dashboard page of rows stopped, so the next one can start after it.
///
/// # Why a pair and not a timestamp
///
/// Two slots can start in the same instant and two bids can be placed in the same microsecond, so
/// a timestamp alone is not a position: a page boundary that landed between two equal stamps would
/// either repeat a row or drop one, every time, on the one surface that is somebody's own money
/// history. The id breaks the tie, and the ordering below breaks it the same way — which is what
/// makes `(stamp, id) < (cursor)` the exact complement of `ORDER BY stamp DESC, id DESC`.
///
/// **Postgres row-value comparison does this in one predicate.** Written out by hand it is
/// `stamp < $a OR (stamp = $a AND id < $b)`, which is the same thing said three times worse and
/// is where an off-by-one lives.
#[derive(Debug, Clone)]
pub struct RowCursor {
    /// The last row's ordering stamp — `start_at` for a slot, `placed_at` for a bid.
    pub at: OffsetDateTime,
    /// The last row's id, which breaks a tie on the stamp.
    pub id: String,
}

/// A bidder's own bids, newest first.
///
/// Keyed on `bidder`, which for an authed buyer is their account ULID — the same identity
/// `slots_for_buyer` uses, and the same seam: bids placed as a guest before signing in are not
/// claimed retroactively.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
///
/// `before` resumes after a [`RowCursor`] from an earlier page; `None` starts at the newest.
pub async fn bids_for_bidder(
    conn: &mut PgConnection,
    bidder: &str,
    limit: i64,
    before: Option<&RowCursor>,
) -> Result<Vec<BidSummary>> {
    let rows = sqlx::query(
        "SELECT b.id, b.amount_minor, b.charged_minor, b.currency, b.outcome, b.placed_at,
                b.outbid_movement_key,
                r.seller, r.status AS round_status, r.scheduled_close, r.leader_amount_minor,
                s.id AS slot_id
           FROM p_auction.bid b
           JOIN p_auction.round r ON r.id = b.round_id
           LEFT JOIN p_auction.slot s ON s.round_id = r.id AND s.buyer = b.bidder
          WHERE b.bidder = $1
            AND ($3::timestamptz IS NULL OR (b.placed_at, b.id) < ($3, $4))
          ORDER BY b.placed_at DESC, b.id DESC
          LIMIT $2",
    )
    .bind(bidder)
    .bind(limit.clamp(1, 201))
    // Both halves of the cursor, or both NULL. The `IS NULL` guard on the FIRST page keeps one
    // query rather than two: a second SQL string for the unpaged case is a second place for the
    // ordering to drift, and the ordering is the only reason the cursor means anything.
    .bind(before.map(|cursor| cursor.at))
    .bind(before.map(|cursor| cursor.id.clone()))
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let rfc3339 = |value: OffsetDateTime| {
        value
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    };
    rows.iter()
        .map(|row| {
            Ok(BidSummary {
                id: row.try_get("id").map_err(upstream)?,
                seller: row.try_get("seller").map_err(upstream)?,
                amount_minor: row.try_get("amount_minor").map_err(upstream)?,
                charged_minor: row.try_get("charged_minor").map_err(upstream)?,
                currency: row.try_get("currency").map_err(upstream)?,
                outcome: row.try_get("outcome").map_err(upstream)?,
                placed_at: rfc3339(row.try_get("placed_at").map_err(upstream)?),
                round_status: row.try_get("round_status").map_err(upstream)?,
                scheduled_close: rfc3339(row.try_get("scheduled_close").map_err(upstream)?),
                leader_amount_minor: row.try_get("leader_amount_minor").map_err(upstream)?,
                outbid_movement_key: row.try_get("outbid_movement_key").map_err(upstream)?,
                slot_id: row.try_get("slot_id").map_err(upstream)?,
            })
        })
        .collect()
}

/// A seller's slots, newest first — the dashboard's sales list.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn slots_for_seller(
    conn: &mut PgConnection,
    seller: &str,
    limit: i64,
    before: Option<&RowCursor>,
) -> Result<Vec<SlotSummary>> {
    slot_summaries(conn, "seller", seller, limit, before).await
}

/// A buyer's slots, newest first — the dashboard's purchases list.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn slots_for_buyer(
    conn: &mut PgConnection,
    buyer: &str,
    limit: i64,
    before: Option<&RowCursor>,
) -> Result<Vec<SlotSummary>> {
    slot_summaries(conn, "buyer", buyer, limit, before).await
}

/// How many slots a seller has at all — the dashboard's sales panel is a PAGE of these.
///
/// # Why a count belongs beside the page
///
/// `slots_for_seller` is capped, and a capped list that says nothing about the cap is a page
/// telling somebody they have fifty sales when they have a hundred and thirty-seven. It is their
/// own money history, so the failure is not a missing feature — it is a wrong number, read by the
/// one person who can tell it is wrong and has no way to prove it from the page.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn count_slots_for_seller(conn: &mut PgConnection, seller: &str) -> Result<i64> {
    count_slots(conn, "seller", seller).await
}

/// How many slots a buyer has bought at all — the purchases panel's denominator.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn count_slots_for_buyer(conn: &mut PgConnection, buyer: &str) -> Result<i64> {
    count_slots(conn, "buyer", buyer).await
}

/// How many bids this bidder has placed at all — the bids panel's denominator.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn count_bids_for_bidder(conn: &mut PgConnection, bidder: &str) -> Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM p_auction.bid WHERE bidder = $1")
        .bind(bidder)
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)
}

async fn count_slots(conn: &mut PgConnection, column: &'static str, who: &str) -> Result<i64> {
    // Same two-literal discipline as `slot_summaries` below: the column is chosen by the callers
    // above and nothing from a request reaches it. Counted over the SAME predicate the page
    // selects on — a count with a different `WHERE` would be a denominator for a different list.
    let sql = format!("SELECT count(*) FROM p_auction.slot WHERE {column} = $1");
    sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(who)
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)
}

async fn slot_summaries(
    conn: &mut PgConnection,
    column: &'static str,
    who: &str,
    limit: i64,
    before: Option<&RowCursor>,
) -> Result<Vec<SlotSummary>> {
    // The column name is one of two literals chosen by the callers above — nothing from a
    // request reaches it (the board module's Sort discipline).
    let sql = format!(
        "SELECT id, seller, buyer, amount_minor, charged_minor, currency, start_at, end_at,
                status, release_state, release_at, contact_exchanged_at, trial_application_id
         FROM p_auction.slot
         WHERE {column} = $1
           AND ($3::timestamptz IS NULL OR (start_at, id) < ($3, $4))
         ORDER BY start_at DESC, id DESC
         LIMIT $2"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(who)
        .bind(limit.clamp(1, 201))
        // 🛑 `id DESC` beside `start_at DESC` is not decoration. Two slots can
        // start in the same instant — two bids on the same round settle to the same minute
        // routinely — and an unbroken tie makes the row order between them whatever the planner
        // felt like. That is invisible on one page and fatal across two: the boundary lands
        // between two equal stamps and the same row is served twice, or skipped.
        .bind(before.map(|cursor| cursor.at))
        .bind(before.map(|cursor| cursor.id.clone()))
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)?;
    let rfc3339 = |value: OffsetDateTime| {
        value
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    };
    rows.iter()
        .map(|row| {
            Ok(SlotSummary {
                id: row.try_get("id").map_err(upstream)?,
                seller: row.try_get("seller").map_err(upstream)?,
                buyer: row.try_get("buyer").map_err(upstream)?,
                amount_minor: row.try_get("amount_minor").map_err(upstream)?,
                charged_minor: row.try_get("charged_minor").map_err(upstream)?,
                currency: row.try_get("currency").map_err(upstream)?,
                start_at: rfc3339(row.try_get("start_at").map_err(upstream)?),
                end_at: rfc3339(row.try_get("end_at").map_err(upstream)?),
                status: row.try_get("status").map_err(upstream)?,
                release_state: row.try_get("release_state").map_err(upstream)?,
                release_at: row
                    .try_get::<Option<OffsetDateTime>, _>("release_at")
                    .map_err(upstream)?
                    .map(rfc3339),
                contact_exchanged_at: row
                    .try_get::<Option<OffsetDateTime>, _>("contact_exchanged_at")
                    .map_err(upstream)?
                    .map(rfc3339),
                trial_application_id: row.try_get("trial_application_id").map_err(upstream)?,
            })
        })
        .collect()
}
