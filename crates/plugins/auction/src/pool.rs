// SPDX-License-Identifier: Apache-2.0
//! Minute pools: hours the seller is paid for as they are used (spec 039; ruling D123).
//!
//! # What a pool is
//!
//! A buyer pays for the whole block up front, once, exactly as for any other sale. On a listing whose
//! settlement is [`Settlement::Pool`], the seller is not credited at the sale: the capture stays owed
//! to the buyer's purchase, and each accepted usage report turns the minutes it names into the
//! seller's money. D123 amends D89 for these listings and no others.
//!
//! # How the parts add up
//!
//! A part is never the price of its own minutes. It is the difference of two running totals,
//! `share_of(drawn after) − share_of(drawn before)` ([`Money::share_of`]), so whatever the reports
//! were, the one that draws the last minute ends on the price itself and no cent is left over.
//!
//! # The slot's lock is the pool's
//!
//! Every function here that changes a pool locks its `slot` row first. A report may name several, and
//! takes them in one statement ordered by id, so two reports over the same pools cannot wait on each
//! other. Reports of one workspace are serialised before that, by an advisory lock: two versions of
//! one day, or one key sent twice at once, decide one after the other.
//!
//! # What is never read
//!
//! Nobody's kind (D50 §1). Which minutes a pool counts comes from the listing's billing mode, or, when
//! it has none, from the first report.

use std::collections::{BTreeMap, BTreeSet};

use ever_now_core::{Currency, EverNowError, JobSpec, Money, MoneyCommand, PendingEvent, Result};
use ever_now_plugin_api::Effects;
use serde_json::{Value, json};
use sqlx::{PgConnection, Row as _};
use time::{Date, Duration, OffsetDateTime};
use ulid::Ulid;

use crate::engine::{self, wire};
use crate::store::upstream;

mod read;
mod refund;

pub use read::{for_buyer, for_workspace, held_by_buyer, reports_since};
pub use refund::{
    Decision, MONEY_BACK_DAYS, MONEY_BACK_JOB, MONEY_BACK_RULE, Request, ask_money_back,
    decide_money_back, minutes_refunded,
};
pub(crate) use refund::{cancel, uphold};

/// The days a pool stays valid: what a seller may choose.
pub const VALIDITY_DAYS: core::ops::RangeInclusive<i32> = 30..=365;
/// What a pool listing gets when the seller names no validity (OP-039-4).
pub const DEFAULT_VALIDITY_DAYS: i32 = 90;

/// Minutes are reported in tenths of an hour (D123); nothing here rounds them.
const STEP_MINUTES: i32 = 6;

/// How long after a part is settled its transfer may run, before the seller's tier guard (OP-039-2).
pub const TRANSFER_AFTER: Duration = Duration::hours(24);

/// The job that pays out one part.
pub const TRANSFER_JOB: &str = "pool.transfer";
/// The job that closes a pool whose validity is over.
pub const EXPIRE_JOB: &str = "pool.expire";
/// The event of an accepted final report.
pub const USAGE_ACCEPTED: &str = "usage.accepted";
/// The version of that fact's body.
pub const USAGE_SCHEMA_VERSION: u32 = 1;

/// Why a listing with no workspace cannot sell pools.
pub const NEEDS_WORKSPACE: &str = "pool settlement needs a workspace that reports usage, and this \
                                   account belongs to none";
/// Why a pool listing is never an escrow listing.
pub const NOT_WITH_ESCROW: &str = "pool sales are already paid after the work is reported, so they \
                                   cannot also be paid after work";
/// Pools are sold at a fixed price for now.
pub const FIXED_PRICE_ONLY: &str = "pool settlement works with a fixed price, and this listing is \
                                    sold by auction";
/// What becomes of the hours nobody used, when the day is not known yet.
pub const UNUSED_HOURS_EXPIRE: &str = "Unused hours of your first block are refundable within 30 \
                                       days. Unused hours expire and are paid to the seller.";

/// The checkout's line on a pool, in place of D89's (FR-027): the same with its last day.
#[must_use]
pub fn unused_hours_line(expires_at: OffsetDateTime) -> String {
    format!(
        "Unused hours of your first block are refundable within {MONEY_BACK_DAYS} days. Unused \
         hours expire on {} and are paid to the seller.",
        expires_at.date()
    )
}

/// How a listing's sales reach its seller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Settlement {
    /// The whole sale at once (D89): every listing until the seller says otherwise.
    #[default]
    Block,
    /// Part by part, as the hours are reported (D123).
    Pool {
        /// How many days from the scheduled start the hours can be used.
        validity_days: i32,
    },
}

impl Settlement {
    /// The wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Pool { .. } => "pool",
        }
    }

    /// The days the hours stay valid; `None` for a block, which has no such term.
    #[must_use]
    pub const fn validity_days(self) -> Option<i32> {
        match self {
            Self::Block => None,
            Self::Pool { validity_days } => Some(validity_days),
        }
    }
}

/// Reads the two settlement terms of a listing write, or says what is wrong with them.
///
/// # Errors
/// The sentence the seller reads.
pub fn parse_settlement(
    token: &str,
    validity_days: Option<i32>,
) -> core::result::Result<Settlement, String> {
    match token {
        "block" if validity_days.is_some() => Err(
            "`pool_validity_days` belongs to `settlement: pool`; a block has no such term"
                .to_owned(),
        ),
        "block" => Ok(Settlement::Block),
        "pool" => {
            let validity_days = validity_days.unwrap_or(DEFAULT_VALIDITY_DAYS);
            if VALIDITY_DAYS.contains(&validity_days) {
                Ok(Settlement::Pool { validity_days })
            } else {
                Err(format!(
                    "the hours stay valid for {} to {} days, and {validity_days} is outside that",
                    VALIDITY_DAYS.start(),
                    VALIDITY_DAYS.end()
                ))
            }
        }
        other => Err(format!("settlement is `block` or `pool`, not `{other}`")),
    }
}

/// What a pool's minutes count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Minutes an agent's instances worked, each counted.
    Instance,
    /// Minutes anybody of a team worked: two at once count once.
    Team,
    /// Each member's own minutes.
    Member,
    /// A person's minutes.
    Human,
}

impl Unit {
    /// The wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Instance => "instance_minutes",
            Self::Team => "team_minutes",
            Self::Member => "member_minutes",
            Self::Human => "human_minutes",
        }
    }

    /// Reads the wire spelling.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::Instance, Self::Team, Self::Member, Self::Human]
            .into_iter()
            .find(|unit| unit.token() == token)
    }

    /// Whether minutes of this unit come in tenths of an hour (FR-008).
    const fn in_steps(self) -> bool {
        !matches!(self, Self::Human)
    }
}

/// Where a pool is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Reports draw it.
    Active,
    /// A dispute stopped it.
    Frozen,
    /// Given back to the buyer, whole or its unused part.
    Refunded,
    /// Its validity ended; what was left is the seller's.
    Expired,
    /// Every minute was drawn.
    Closed,
    /// Its payment was declined, so there was no sale. Read from the sale, never stored here.
    Void,
}

impl Status {
    /// The wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Frozen => "frozen",
            Self::Refunded => "refunded",
            Self::Expired => "expired",
            Self::Closed => "closed",
            Self::Void => "void",
        }
    }

    fn parse(token: &str) -> Option<Self> {
        [
            Self::Active,
            Self::Frozen,
            Self::Refunded,
            Self::Expired,
            Self::Closed,
        ]
        .into_iter()
        .find(|status| status.token() == token)
    }
}

/// What became of the sale a pool is, where that is no longer plainly a sale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaleState {
    /// It stands.
    Stands,
    /// Its buyer has refused it and nobody has answered yet: nothing moves until then.
    Disputed,
    /// Its payment was declined: nobody has bought these hours.
    Unpaid,
}

impl SaleState {
    fn from_release_state(state: &str) -> Self {
        match state {
            "disputed" => Self::Disputed,
            "void" => Self::Unpaid,
            _ => Self::Stands,
        }
    }
}

/// One pool, with the facts of the sale it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pool {
    /// The pool.
    pub id: String,
    /// The sale.
    pub slot_id: String,
    /// Who sold it.
    pub seller: String,
    /// Who bought it.
    pub buyer: String,
    /// The capture that paid for it.
    pub capture_ref: String,
    /// The workspace whose reports draw it.
    pub workspace_id: String,
    /// The price, without the buyer fee.
    pub price: Money,
    /// The buyer fee, as charged at the checkout.
    pub buyer_fee: Money,
    /// What its minutes count, once known.
    pub unit: Option<Unit>,
    /// The minutes bought.
    pub minutes_total: i32,
    /// The minutes drawn.
    pub drawn_minutes: i32,
    /// What the parts paid of the price.
    pub settled_price: Money,
    /// What they paid of the buyer fee.
    pub settled_fee: Money,
    /// The minutes that went back to the buyer.
    pub refunded_minutes: i32,
    /// What went back of the price.
    pub refunded_price: Money,
    /// What went back of the buyer fee.
    pub refunded_fee: Money,
    /// Whether its hours are a trial's (spec 040): the fee was the whole money, so its minutes are
    /// counted and limited as any pool's are, and no part of it is worth anything.
    pub trial: bool,
    /// When it was sold.
    pub sold_at: OffsetDateTime,
    /// Whether it is its buyer's first from this workspace, which is what the money-back covers.
    pub first_purchase: bool,
    /// When its buyer asked for the unused hours back, and when that is decided at the latest.
    pub money_back: Option<(OffsetDateTime, OffsetDateTime)>,
    /// The scheduled start.
    pub starts_at: OffsetDateTime,
    /// The last instant it can be drawn.
    pub expires_at: OffsetDateTime,
    /// Where it is in its life.
    pub status: Status,
    /// Whether the sale itself stands.
    pub sale: SaleState,
    /// When it first closed.
    pub closed_at: Option<OffsetDateTime>,
}

impl Pool {
    /// The minutes still to be used.
    #[must_use]
    pub const fn minutes_left(&self) -> i32 {
        self.minutes_total - self.drawn_minutes - self.refunded_minutes
    }

    /// Whether nobody has paid for it, so its hours are not sold.
    fn is_unpaid(&self) -> bool {
        self.sale == SaleState::Unpaid
    }

    /// Whether its buyer has reported a problem that nobody has answered yet.
    fn is_disputed(&self) -> bool {
        self.sale == SaleState::Disputed
    }

    /// Whether a reported problem has stopped it, whatever else it is: no report, payout or expiry.
    fn is_stopped(&self) -> bool {
        self.is_disputed() || self.status == Status::Frozen
    }

    /// Whether its hours are being used: it has begun and has not ended.
    fn in_use(&self, now: OffsetDateTime) -> bool {
        let has_begun = now >= self.starts_at || self.drawn_minutes > 0;
        self.status == Status::Active && has_begun && now < self.expires_at
    }

    /// The price neither paid out nor returned.
    ///
    /// # Errors
    /// [`EverNowError::Money`], never in practice: the schema keeps both within the price.
    pub fn value_left(&self) -> Result<Money> {
        self.price
            .checked_sub(self.settled_price)?
            .checked_sub(self.refunded_price)
    }

    /// The buyer fee neither paid out nor returned.
    fn fee_left(&self) -> Result<Money> {
        self.buyer_fee
            .checked_sub(self.settled_fee)?
            .checked_sub(self.refunded_fee)
    }

    /// Where it stands, as its parties read it: a reported problem stops it whatever it was.
    #[must_use]
    pub const fn standing(&self) -> Status {
        match (self.sale, self.status) {
            (SaleState::Unpaid, _) => Status::Void,
            (SaleState::Disputed, Status::Active) => Status::Frozen,
            (_, status) => status,
        }
    }

    /// The pool as an acknowledgement states it.
    fn json(&self) -> Result<Value> {
        Ok(json!({
            "slot_id": self.slot_id,
            "minutes_total": self.minutes_total,
            "drawn_minutes": self.drawn_minutes,
            "refunded_minutes": self.refunded_minutes,
            "value_remaining_minor": self.value_left()?.minor(),
            "expires_at": wire(self.expires_at),
            "status": self.standing().token(),
        }))
    }

    /// What the price and the buyer fee are worth at `drawn` used minutes.
    fn worth_at(&self, drawn: i32) -> Result<(Money, Money)> {
        let (drawn, total) = (i64::from(drawn), i64::from(self.minutes_total));
        Ok((
            self.price.share_of(drawn, total)?,
            self.buyer_fee.share_of(drawn, total)?,
        ))
    }

    /// Moves the pool to `drawn` used minutes and answers what that step is worth: what is settled
    /// when it goes up, what comes back when it goes down.
    fn step_to(&mut self, drawn: i32) -> Result<(Money, Money)> {
        let (price, fee) = self.worth_at(drawn)?;
        let step = if drawn >= self.drawn_minutes {
            (
                price.checked_sub(self.settled_price)?,
                fee.checked_sub(self.settled_fee)?,
            )
        } else {
            (
                self.settled_price.checked_sub(price)?,
                self.settled_fee.checked_sub(fee)?,
            )
        };
        self.drawn_minutes = drawn;
        self.settled_price = price;
        self.settled_fee = fee;
        Ok(step)
    }
}

/// What a sale on a pool listing is sold as, beside [`crate::engine::PurchaseTerms`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    /// The pool's id, minted by the service so that the sale's event can name it.
    pub id: String,
    /// How long the hours can be used.
    pub validity_days: i32,
}

/// A pool about to be written with its sale.
#[derive(Debug, Clone)]
pub struct NewPool<'a> {
    /// Its id.
    pub id: &'a str,
    /// The sale.
    pub slot_id: &'a str,
    /// The workspace whose reports draw it.
    pub workspace_id: &'a str,
    /// Who bought.
    pub buyer: &'a str,
    /// The price, without the buyer fee.
    pub price: Money,
    /// The buyer fee.
    pub buyer_fee: Money,
    /// What its minutes count, when the listing says.
    pub unit: Option<Unit>,
    /// How much time was bought.
    pub length: Duration,
    /// The scheduled start.
    pub starts_at: OffsetDateTime,
    /// The last instant it can be drawn.
    pub expires_at: OffsetDateTime,
    /// Whether its hours are a trial's (spec 040): they were not bought, so they are no first purchase.
    pub trial: bool,
}

/// The unit a listing's billing mode implies, if it has one.
#[must_use]
pub const fn unit_of(billing: Option<crate::fixed::BillingMode>) -> Option<Unit> {
    match billing {
        None => None,
        Some(crate::fixed::BillingMode::TeamRate) => Some(Unit::Team),
        Some(crate::fixed::BillingMode::PerMember) => Some(Unit::Member),
    }
}

/// Writes a pool, in the transaction of its sale and after the `slot` row (FR-003).
///
/// # Errors
/// [`EverNowError::Invalid`] for a length that is no whole number of minutes;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn create(conn: &mut PgConnection, pool: &NewPool<'_>) -> Result<()> {
    let minutes = i32::try_from(pool.length.whole_minutes())
        .map_err(|_| EverNowError::invalid("a pool this long does not fit"))?;
    crate::store::lock_first_purchase(conn, pool.workspace_id, pool.buyer).await?;
    sqlx::query(
        "INSERT INTO p_auction.pool
             (id, slot_id, workspace_id, currency, price_minor, buyer_fee_minor, unit, minutes_total,
              starts_at, expires_at, first_purchase)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10,
                 NOT $12 AND NOT EXISTS (SELECT 1 FROM p_auction.pool p
                               JOIN p_auction.slot s ON s.id = p.slot_id
                              WHERE p.workspace_id = $3 AND s.buyer = $11 AND s.id <> $2
                                AND s.trial_application_id IS NULL
                                AND s.release_state <> 'void'))",
    )
    .bind(pool.id)
    .bind(pool.slot_id)
    .bind(pool.workspace_id)
    .bind(pool.price.currency().code())
    .bind(pool.price.minor())
    .bind(pool.buyer_fee.minor())
    .bind(pool.unit.map(Unit::token))
    .bind(minutes)
    .bind(pool.starts_at)
    .bind(pool.expires_at)
    .bind(pool.buyer)
    .bind(pool.trial)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Every pool is read by one of these: its own row and the facts of its sale.
macro_rules! select_pool {
    ($rest:literal) => {
        concat!(
            "SELECT p.id, p.slot_id, s.seller, s.buyer, s.capture_ref, p.workspace_id, p.currency,
                    p.price_minor, p.buyer_fee_minor, p.unit, p.minutes_total, p.drawn_minutes,
                    p.settled_price_minor, p.settled_fee_minor, p.starts_at, p.expires_at, p.status,
                    p.refunded_minutes, p.refunded_price_minor, p.refunded_fee_minor, p.created_at,
                    p.first_purchase, p.money_back_asked_at, p.money_back_due_at,
                    p.closed_at, s.trial_application_id IS NOT NULL AS trial, s.release_state
               FROM p_auction.pool p JOIN p_auction.slot s ON s.id = p.slot_id ",
            $rest
        )
    };
}

fn pool_from(row: &sqlx::postgres::PgRow) -> Result<Pool> {
    let currency = Currency::from_code(&row.try_get::<String, _>("currency").map_err(upstream)?)?;
    let money = |column: &str| -> Result<Money> {
        Ok(Money::from_minor(
            row.try_get(column).map_err(upstream)?,
            currency,
        ))
    };
    let status: String = row.try_get("status").map_err(upstream)?;
    Ok(Pool {
        id: row.try_get("id").map_err(upstream)?,
        slot_id: row.try_get("slot_id").map_err(upstream)?,
        seller: row.try_get("seller").map_err(upstream)?,
        buyer: row.try_get("buyer").map_err(upstream)?,
        capture_ref: row
            .try_get::<Option<String>, _>("capture_ref")
            .map_err(upstream)?
            .ok_or_else(|| EverNowError::internal("a pool's sale has no capture"))?,
        workspace_id: row.try_get("workspace_id").map_err(upstream)?,
        price: money("price_minor")?,
        buyer_fee: money("buyer_fee_minor")?,
        unit: row
            .try_get::<Option<String>, _>("unit")
            .map_err(upstream)?
            .and_then(|token| Unit::parse(&token)),
        minutes_total: row.try_get("minutes_total").map_err(upstream)?,
        drawn_minutes: row.try_get("drawn_minutes").map_err(upstream)?,
        settled_price: money("settled_price_minor")?,
        settled_fee: money("settled_fee_minor")?,
        refunded_minutes: row.try_get("refunded_minutes").map_err(upstream)?,
        refunded_price: money("refunded_price_minor")?,
        refunded_fee: money("refunded_fee_minor")?,
        trial: row.try_get("trial").map_err(upstream)?,
        sold_at: row.try_get("created_at").map_err(upstream)?,
        first_purchase: row.try_get("first_purchase").map_err(upstream)?,
        money_back: row
            .try_get::<Option<OffsetDateTime>, _>("money_back_asked_at")
            .map_err(upstream)?
            .zip(row.try_get("money_back_due_at").map_err(upstream)?),
        starts_at: row.try_get("starts_at").map_err(upstream)?,
        expires_at: row.try_get("expires_at").map_err(upstream)?,
        status: Status::parse(&status)
            .ok_or_else(|| EverNowError::internal(format!("a pool is `{status}`")))?,
        sale: SaleState::from_release_state(
            &row.try_get::<String, _>("release_state")
                .map_err(upstream)?,
        ),
        closed_at: row.try_get("closed_at").map_err(upstream)?,
    })
}

/// The pool of one sale, or `None` for a block.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn of_slot(conn: &mut PgConnection, slot_id: &str) -> Result<Option<Pool>> {
    sqlx::query(select_pool!("WHERE p.slot_id = $1"))
        .bind(slot_id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?
        .as_ref()
        .map(pool_from)
        .transpose()
}

/// Says on the events of a sale how many minutes were bought, when they are used over weeks: the window
/// such an event names is then the time they can be used in. A block's effects come back as they are.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub(crate) async fn named(
    conn: &mut PgConnection,
    slot_id: &str,
    effects: Effects,
) -> Result<Effects> {
    Ok(match of_slot(conn, slot_id).await? {
        Some(hours) => engine::with_pool_minutes(&effects, hours.minutes_total),
        None => effects,
    })
}

/// Whether the hours of this sale are being used: it is a pool that started and has not ended. Its
/// buyer may report a problem then, without waiting for its last day (FR-022).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub(crate) async fn is_running(
    conn: &mut PgConnection,
    slot_id: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let pool = of_slot(conn, slot_id).await?;
    Ok(pool.is_some_and(|pool| pool.in_use(now)))
}

/// Locks the sales and reads their pools, the first to expire first.
async fn lock_pools(conn: &mut PgConnection, slots: &[String]) -> Result<Vec<Pool>> {
    sqlx::query("SELECT id FROM p_auction.slot WHERE id = ANY($1) ORDER BY id FOR UPDATE")
        .bind(slots)
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)?;
    sqlx::query(select_pool!(
        "WHERE p.slot_id = ANY($1) ORDER BY p.expires_at, p.slot_id"
    ))
    .bind(slots)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(pool_from)
    .collect()
}

/// Stores what a pool has become.
async fn save(
    conn: &mut PgConnection,
    pool: &Pool,
    reported: Option<OffsetDateTime>,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.pool
            SET unit = $2, drawn_minutes = $3, settled_price_minor = $4, settled_fee_minor = $5,
                status = $6, closed_at = $7, last_report_at = COALESCE($8, last_report_at),
                refunded_minutes = $9, refunded_price_minor = $10, refunded_fee_minor = $11
          WHERE id = $1",
    )
    .bind(&pool.id)
    .bind(pool.unit.map(Unit::token))
    .bind(pool.drawn_minutes)
    .bind(pool.settled_price.minor())
    .bind(pool.settled_fee.minor())
    .bind(pool.status.token())
    .bind(pool.closed_at)
    .bind(reported)
    .bind(pool.refunded_minutes)
    .bind(pool.refunded_price.minor())
    .bind(pool.refunded_fee.minor())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Marks the pool of a sale that will not happen and has nothing to give back by the minute: it was
/// never paid for, or it is a trial its seller called off. A block has no pool and nothing changes.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub(crate) async fn end_without_use(
    conn: &mut PgConnection,
    slot_id: &str,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.pool SET status = 'refunded', closed_at = $2
          WHERE slot_id = $1 AND status IN ('active', 'frozen')",
    )
    .bind(slot_id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Whether a report says what happened, or only what has happened so far.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finality {
    /// The day so far: kept as evidence, never settled.
    Provisional,
    /// The day's minutes, or a correction of them.
    Final,
}

impl Finality {
    /// The wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Provisional => "provisional",
            Self::Final => "final",
        }
    }
}

/// What some of a report's minutes are attributed to, under the name its JSON gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// `instance_ref`
    Instance,
    /// `member_handle`
    Member,
    /// `position`: a member with no account here.
    Position,
    /// `slot_id`
    Sale,
}

impl By {
    const fn field(self) -> &'static str {
        match self {
            Self::Instance => "instance_ref",
            Self::Member => "member_handle",
            Self::Position => "position",
            Self::Sale => "slot_id",
        }
    }
}

/// Some of a report's minutes, and what they are attributed to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    /// What `name` is.
    pub by: By,
    /// The instance's reference, the member's handle or position, or the sale's id.
    pub name: String,
    /// How many.
    pub minutes: i32,
}

/// One engagement's billable minutes for one billing day (FR-007), as the API read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The caller's key.
    pub idempotency_key: String,
    /// A digest of the body the key was sent with.
    pub fingerprint: String,
    /// The engagement, in the caller's own words.
    pub engagement_ref: String,
    /// The account that worked.
    pub profile_handle: String,
    /// The day.
    pub billing_day: Date,
    /// The time zone that day is counted in.
    pub billing_tz: String,
    /// Final or provisional.
    pub finality: Finality,
    /// This version, from 1.
    pub version: i32,
    /// The minutes of the version before it, 0 for the first.
    pub previous_minutes: i32,
    /// The minutes now.
    pub minutes: i32,
    /// What they count.
    pub unit: Unit,
    /// Which instances worked them.
    pub by_instance: Vec<Share>,
    /// Which members worked them.
    pub by_member: Vec<Share>,
    /// The pools they are drawn from.
    pub drawn_from: Vec<Share>,
    /// Those of them that were a trial's.
    pub trial_minutes: i32,
    /// Those no pool had room for: written down, never paid.
    pub overage_minutes: i32,
    /// A line about the work, for the buyer.
    pub work_summary: Option<String>,
}

/// Why a report was not taken. Nothing was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The stable code.
    pub code: &'static str,
    /// The sentence.
    pub sentence: String,
}

impl Refusal {
    fn new(code: &'static str, sentence: impl Into<String>) -> Self {
        Self {
            code,
            sentence: sentence.into(),
        }
    }
}

/// A report that was taken: what it moves, and what its sender is told, now and on every replay.
#[derive(Debug, Clone)]
pub struct Recorded {
    /// The money, the jobs and the event.
    pub effects: Effects,
    /// The acknowledgement (FR-011).
    pub acknowledgement: Value,
    /// The captures of the sales this report used up: each has ended now rather than on its last day,
    /// and the composition root makes the job that announces it due.
    pub ended: Vec<String>,
    /// Whether this very report was taken before.
    pub replayed: bool,
}

type Answer<T> = Result<core::result::Result<T, Refusal>>;

fn sum(shares: &[Share]) -> i64 {
    shares.iter().map(|share| i64::from(share.minutes)).sum()
}

impl Report {
    /// The rules a report breaks by itself, before anything is read (FR-008).
    ///
    /// # Errors
    /// The first one.
    pub fn check(&self) -> core::result::Result<(), Refusal> {
        let invalid = |sentence: String| Err(Refusal::new("invalid_report", sentence));
        let counts = self
            .by_instance
            .iter()
            .chain(&self.by_member)
            .chain(&self.drawn_from)
            .map(|share| share.minutes)
            .chain([self.minutes, self.trial_minutes, self.overage_minutes]);
        for minutes in counts {
            if minutes < 0 {
                return invalid(format!("{minutes} is no number of minutes"));
            }
            if self.unit.in_steps() && minutes % STEP_MINUTES != 0 {
                return invalid(format!(
                    "`{}` come in steps of {STEP_MINUTES}, and {minutes} is not one: round before \
                     you report",
                    self.unit.token()
                ));
            }
        }
        let accounted = sum(&self.drawn_from) + i64::from(self.overage_minutes);
        if accounted != i64::from(self.minutes) {
            return invalid(format!(
                "`drawn_from` and `overage_minutes` add up to {accounted}, and `minutes` is {}",
                self.minutes
            ));
        }
        if self.trial_minutes > self.minutes {
            return invalid("`trial_minutes` is more than `minutes`".to_owned());
        }
        if self.version < 1 || self.previous_minutes < 0 {
            return invalid("versions count from 1, and minutes from 0".to_owned());
        }
        let pools: BTreeSet<&str> = self.drawn_from.iter().map(|d| d.name.as_str()).collect();
        if pools.len() != self.drawn_from.len() {
            return invalid("`drawn_from` names a sale twice".to_owned());
        }
        self.check_breakdown()
    }

    /// Who the minutes are attributed to must account for all of them. A team's are the exception: two
    /// members at work at once are two people's minutes and one team's, so a team's minutes lie
    /// between the longest member's and everybody's together.
    fn check_breakdown(&self) -> core::result::Result<(), Refusal> {
        let minutes = i64::from(self.minutes);
        let breakdowns = [
            ("by_instance", &self.by_instance, false),
            ("by_member", &self.by_member, self.unit == Unit::Team),
        ];
        for (name, shares, overlapping) in breakdowns {
            if shares.is_empty() {
                continue;
            }
            let together = sum(shares);
            let longest = shares.iter().map(|share| share.minutes).max().unwrap_or(0);
            let adds_up = if overlapping {
                i64::from(longest) <= minutes && minutes <= together
            } else {
                together == minutes
            };
            if !adds_up {
                return Err(Refusal::new(
                    "invalid_report",
                    format!("`{name}` adds up to {together}, and `minutes` is {minutes}"),
                ));
            }
        }
        Ok(())
    }
}

/// The report's place in its day: what the version before it drew.
/// What one version is called: its own row, and the day's id, which its corrections share.
struct Ids {
    version: String,
    report: String,
}

struct Before {
    version: i32,
    minutes: i32,
    /// By pool id.
    draws: BTreeMap<String, i32>,
}

/// Takes one usage report (FR-007 to FR-015): every pool it names is drawn, or given back to, and the
/// difference is settled, all in the caller's transaction with the report itself.
///
/// `handles` are the accounts of `workspace_id`, read by the composition root: this plugin reads no
/// identity table. The caller applies the effects in the same transaction.
///
/// # Errors
/// `Ok(Err(refusal))` with nothing written; [`EverNowError::Upstream`] on storage failure.
pub async fn take_report(
    conn: &mut PgConnection,
    workspace_id: &str,
    handles: &[String],
    report: &Report,
) -> Answer<Recorded> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('ever_now_usage:' || $1, 0))")
        .bind(workspace_id)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    if let Some(answer) = replay(conn, workspace_id, report).await? {
        return Ok(answer);
    }
    if !handles.contains(&report.profile_handle) {
        return Ok(Err(Refusal::new(
            "unknown_profile",
            format!(
                "this workspace has no account called `{}`",
                report.profile_handle
            ),
        )));
    }
    if let Err(refusal) = report.check() {
        return Ok(Err(refusal));
    }
    let before = before(conn, workspace_id, report).await?;
    if report.version != before.version + 1 || report.previous_minutes != before.minutes {
        return Ok(Err(Refusal::new(
            "version_conflict",
            format!(
                "the last accepted version of this day is {} with {} minutes, so the next is {} with \
                 `previous_minutes` {}",
                before.version,
                before.minutes,
                before.version + 1,
                before.minutes
            ),
        )));
    }
    let pools = match pools_of(conn, workspace_id, handles, report, &before).await? {
        Ok(pools) => pools,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let now = crate::store::db_clock(conn).await?;
    match report.finality {
        Finality::Provisional => provisional(conn, workspace_id, report, &pools, now)
            .await
            .map(Ok),
        Finality::Final => settle(conn, workspace_id, report, &before, pools, now).await,
    }
}

/// The stored answer of a key that was used before, or the refusal of one used for something else.
async fn replay(
    conn: &mut PgConnection,
    workspace_id: &str,
    report: &Report,
) -> Result<Option<core::result::Result<Recorded, Refusal>>> {
    let stored: Option<(String, Value)> = sqlx::query_as(
        "SELECT fingerprint, acknowledgement FROM p_auction.usage_report
          WHERE workspace_id = $1 AND idempotency_key = $2",
    )
    .bind(workspace_id)
    .bind(&report.idempotency_key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(stored.map(|(fingerprint, acknowledgement)| {
        if fingerprint == report.fingerprint {
            Ok(Recorded {
                effects: Effects::none(),
                acknowledgement,
                ended: Vec::new(),
                replayed: true,
            })
        } else {
            Err(Refusal::new(
                "idempotency_mismatch",
                "this `idempotency_key` was used for another report; a new report needs its own",
            ))
        }
    }))
}

/// The id every version of the report's day carries: the one its first version was given, a provisional
/// one included.
async fn day_id(conn: &mut PgConnection, workspace_id: &str, report: &Report) -> Result<String> {
    let known: Option<String> = sqlx::query_scalar(
        "SELECT report_id FROM p_auction.usage_report
          WHERE workspace_id = $1 AND engagement_ref = $2 AND profile_handle = $3
            AND billing_day = $4
          LIMIT 1",
    )
    .bind(workspace_id)
    .bind(&report.engagement_ref)
    .bind(&report.profile_handle)
    .bind(report.billing_day)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(known.unwrap_or_else(|| Ulid::new().to_string()))
}

/// The ids a new version of the report's day is written under.
async fn ids_of(conn: &mut PgConnection, workspace_id: &str, report: &Report) -> Result<Ids> {
    Ok(Ids {
        version: Ulid::new().to_string(),
        report: day_id(conn, workspace_id, report).await?,
    })
}

/// The last accepted final version of the report's day, and what it drew.
async fn before(conn: &mut PgConnection, workspace_id: &str, report: &Report) -> Result<Before> {
    let last: Option<(String, i32, i32)> = sqlx::query_as(
        "SELECT id, version, minutes FROM p_auction.usage_report
          WHERE workspace_id = $1 AND engagement_ref = $2 AND profile_handle = $3
            AND billing_day = $4 AND status = 'final'
          ORDER BY version DESC LIMIT 1",
    )
    .bind(workspace_id)
    .bind(&report.engagement_ref)
    .bind(&report.profile_handle)
    .bind(report.billing_day)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some((id, version, minutes)) = last else {
        return Ok(Before {
            version: 0,
            minutes: 0,
            draws: BTreeMap::new(),
        });
    };
    let draws: Vec<(String, i32)> =
        sqlx::query_as("SELECT pool_id, minutes FROM p_auction.pool_draw WHERE version_id = $1")
            .bind(&id)
            .fetch_all(&mut *conn)
            .await
            .map_err(upstream)?;
    Ok(Before {
        version,
        minutes,
        draws: draws.into_iter().collect(),
    })
}

/// Locks every pool this version or the one before it names, and refuses a sale that is none of this
/// workspace's with the sentence an unknown one gets: the answer never says whether it exists.
async fn pools_of(
    conn: &mut PgConnection,
    workspace_id: &str,
    handles: &[String],
    report: &Report,
    before: &Before,
) -> Answer<Vec<Pool>> {
    for draw in &report.drawn_from {
        let sold_by: Option<(String, Option<String>)> = sqlx::query_as(
            "SELECT s.seller, p.workspace_id FROM p_auction.slot s
               LEFT JOIN p_auction.pool p ON p.slot_id = s.id
              WHERE s.id = $1",
        )
        .bind(&draw.name)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
        let Some((seller, pool_workspace)) = sold_by.filter(|(seller, _)| handles.contains(seller))
        else {
            return Ok(Err(Refusal::new(
                "unknown_slot",
                format!("this workspace sold nothing called `{}`", draw.name),
            )));
        };
        if seller != report.profile_handle || pool_workspace.as_deref() != Some(workspace_id) {
            return Ok(Err(Refusal::new(
                "not_a_pool",
                format!(
                    "`{}` is not a pool of hours sold by `{}`: nothing is drawn from it",
                    draw.name, report.profile_handle
                ),
            )));
        }
    }
    let earlier: Vec<String> = before.draws.keys().cloned().collect();
    let named: Vec<String> = report
        .drawn_from
        .iter()
        .map(|draw| draw.name.clone())
        .collect();
    let slots: Vec<String> = sqlx::query_scalar(
        "SELECT slot_id FROM p_auction.pool WHERE slot_id = ANY($1) OR id = ANY($2)",
    )
    .bind(&named)
    .bind(&earlier)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    lock_pools(conn, &slots).await.map(Ok)
}

/// Writes one version down. Earlier provisional versions of the day count no longer. Their keys stay:
/// one sent again late gets its own answer, and does not pass for news.
async fn write_report(
    conn: &mut PgConnection,
    workspace_id: &str,
    ids: &Ids,
    report: &Report,
    acknowledgement: &Value,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "WITH superseded AS (
             UPDATE p_auction.usage_report SET status = 'superseded'
              WHERE workspace_id = $1 AND engagement_ref = $2 AND profile_handle = $3
                AND billing_day = $4 AND status = 'provisional'
             RETURNING id)
         DELETE FROM p_auction.pool_draw WHERE version_id IN (SELECT id FROM superseded)",
    )
    .bind(workspace_id)
    .bind(&report.engagement_ref)
    .bind(&report.profile_handle)
    .bind(report.billing_day)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "INSERT INTO p_auction.usage_report
             (id, workspace_id, engagement_ref, profile_handle, billing_day, billing_tz, status,
              version, previous_minutes, minutes, unit, by_instance, by_member, trial_minutes,
              overage_minutes, work_summary, idempotency_key, fingerprint, acknowledgement,
              accepted_at, report_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18,
                 $19, $20, $21)",
    )
    .bind(&ids.version)
    .bind(workspace_id)
    .bind(&report.engagement_ref)
    .bind(&report.profile_handle)
    .bind(report.billing_day)
    .bind(&report.billing_tz)
    .bind(report.finality.token())
    .bind(report.version)
    .bind(report.previous_minutes)
    .bind(report.minutes)
    .bind(report.unit.token())
    .bind(shares_json(&report.by_instance))
    .bind(shares_json(&report.by_member))
    .bind(report.trial_minutes)
    .bind(report.overage_minutes)
    .bind(&report.work_summary)
    .bind(&report.idempotency_key)
    .bind(&report.fingerprint)
    .bind(acknowledgement)
    .bind(now)
    .bind(&ids.report)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

fn shares_json(shares: &[Share]) -> Value {
    shares
        .iter()
        .map(|share| json!({ share.by.field(): share.name, "minutes": share.minutes }))
        .collect()
}

fn acknowledgement(
    report_id: &str,
    report: &Report,
    pools: &[Pool],
    slices: &[Value],
    now: OffsetDateTime,
) -> Result<Value> {
    let status = match report.finality {
        Finality::Provisional => "provisional_recorded",
        Finality::Final => "accepted",
    };
    Ok(json!({
        "report_id": report_id,
        "version": report.version,
        "status": status,
        "acknowledged_at": wire(now),
        "pools": pools.iter().map(Pool::json).collect::<Result<Vec<_>>>()?,
        "slices": slices,
    }))
}

/// A day that is not over: kept, and nothing moves (FR-009).
async fn provisional(
    conn: &mut PgConnection,
    workspace_id: &str,
    report: &Report,
    pools: &[Pool],
    now: OffsetDateTime,
) -> Result<Recorded> {
    let ids = ids_of(conn, workspace_id, report).await?;
    let answer = acknowledgement(&ids.report, report, pools, &[], now)?;
    write_report(conn, workspace_id, &ids, report, &answer, now).await?;
    // What it names is kept out of a money-back until the day's final version says.
    for pool in pools {
        let named = report
            .drawn_from
            .iter()
            .find(|draw| draw.name == pool.slot_id);
        if let Some(draw) = named.filter(|draw| draw.minutes > 0) {
            write_draw(conn, &ids.version, &pool.id, draw.minutes).await?;
        }
    }
    Ok(Recorded {
        effects: refund::answer_now(Effects::none(), pools),
        acknowledgement: answer,
        ended: Vec::new(),
        replayed: false,
    })
}

/// What a report changes of one pool.
struct Change {
    pool: Pool,
    /// What the version draws from it in all.
    drawn: i32,
    /// Against the version before: up is used, down comes back.
    delta: i32,
}

/// Settles a final version: what each pool is drawn by now, less what the version before drew.
async fn settle(
    conn: &mut PgConnection,
    workspace_id: &str,
    report: &Report,
    before: &Before,
    pools: Vec<Pool>,
    now: OffsetDateTime,
) -> Answer<Recorded> {
    let drawn: BTreeMap<&str, i32> = report
        .drawn_from
        .iter()
        .map(|draw| (draw.name.as_str(), draw.minutes))
        .collect();
    let mut changes: Vec<Change> = pools
        .into_iter()
        .map(|pool| {
            let drawn = drawn.get(pool.slot_id.as_str()).copied().unwrap_or(0);
            let was = before.draws.get(&pool.id).copied().unwrap_or(0);
            Change {
                delta: drawn - was,
                drawn,
                pool,
            }
        })
        .collect();
    for change in changes.iter().filter(|change| change.delta != 0) {
        if let Err(refusal) = admits(conn, &change.pool, change.delta, report.unit, now).await? {
            return Ok(Err(refusal));
        }
    }
    if let Some(refusal) = out_of_order(conn, &changes, report.unit, now).await? {
        return Ok(Err(refusal));
    }

    let ids = ids_of(conn, workspace_id, report).await?;
    // The report first: its slices and draws point at it. Its acknowledgement is not known until they
    // are decided, and is written in the same transaction.
    write_report(conn, workspace_id, &ids, report, &Value::Null, now).await?;
    let mut effects = Effects::none();
    let mut slices = Vec::new();
    for change in &mut changes {
        change.pool.unit = Some(report.unit);
        if change.delta > 0 {
            effects = draw(
                conn,
                &mut change.pool,
                change.delta,
                &ids.version,
                now,
                effects,
                &mut slices,
            )
            .await?;
        } else if change.delta < 0 {
            let minutes = -change.delta;
            effects =
                give_back(conn, &mut change.pool, minutes, &ids.version, now, effects).await?;
        }
        if change.drawn > 0 {
            write_draw(conn, &ids.version, &change.pool.id, change.drawn).await?;
        }
    }
    let pools: Vec<Pool> = changes.into_iter().map(|change| change.pool).collect();
    let ended = changes_that_ended(&pools, now);
    let answer = acknowledgement(&ids.report, report, &pools, &slices, now)?;
    sqlx::query("UPDATE p_auction.usage_report SET acknowledgement = $2 WHERE id = $1")
        .bind(&ids.version)
        .bind(&answer)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(Ok(Recorded {
        effects: refund::answer_now(effects.event(accepted(&ids.report, report)), &pools),
        acknowledgement: answer,
        ended,
        replayed: false,
    }))
}

/// Writes what a version draws from one pool, whole.
async fn write_draw(
    conn: &mut PgConnection,
    version_id: &str,
    pool_id: &str,
    minutes: i32,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO p_auction.pool_draw (version_id, pool_id, minutes) VALUES ($1, $2, $3)",
    )
    .bind(version_id)
    .bind(pool_id)
    .bind(minutes)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// The captures of the pools this report closed.
fn changes_that_ended(pools: &[Pool], now: OffsetDateTime) -> Vec<String> {
    pools
        .iter()
        .filter(|pool| pool.status != Status::Active && pool.closed_at == Some(now))
        .map(|pool| pool.capture_ref.clone())
        .collect()
}

/// Whether a pool can move by `delta` minutes now, and why not (FR-010).
async fn admits(
    conn: &mut PgConnection,
    pool: &Pool,
    delta: i32,
    unit: Unit,
    now: OffsetDateTime,
) -> Answer<()> {
    let slot = &pool.slot_id;
    let refuse = |code, sentence: String| Ok(Err(Refusal::new(code, sentence)));
    if pool.is_stopped() {
        return refuse(
            "pool_frozen",
            format!(
                "the buyer of `{slot}` reported a problem, so it is stopped until that is answered"
            ),
        );
    }
    match pool.status {
        Status::Refunded | Status::Void => {
            return refuse(
                "pool_refunded",
                format!("the unused hours of `{slot}` went back to its buyer, so none can be used"),
            );
        }
        Status::Expired => return Ok(Err(expired(pool))),
        _ if now >= pool.expires_at => return Ok(Err(expired(pool))),
        Status::Active | Status::Closed | Status::Frozen => {}
    }
    if pool.unit.is_some_and(|counted| counted != unit) {
        let counted = pool.unit.map_or("", Unit::token);
        return refuse(
            "unit_mismatch",
            format!("`{slot}` counts `{counted}`, not `{}`", unit.token()),
        );
    }
    if delta > pool.minutes_left() {
        return refuse(
            "pool_exhausted",
            format!(
                "`{slot}` has {} minutes left and this report draws {delta} more. Draw what is left \
                 and send the rest as `overage_minutes`",
                pool.minutes_left()
            ),
        );
    }
    if !crate::service::is_paid(conn, &pool.capture_ref).await? {
        return refuse(
            "pool_unpaid",
            format!(
                "the payment for `{slot}` has not arrived yet. Send the same report again once it has"
            ),
        );
    }
    Ok(Ok(()))
}

fn expired(pool: &Pool) -> Refusal {
    Refusal::new(
        "pool_expired",
        format!(
            "the hours of `{}` could be used until {}",
            pool.slot_id,
            wire(pool.expires_at)
        ),
    )
}

/// The pool that should have been drawn first, if there is one (FR-008): the same seller's, bought by
/// the same buyer, expiring before one this report draws more from, and with minutes left when the
/// report is through. Only one this report could draw counts: paid, not stopped by a reported problem,
/// and counting the same unit.
async fn out_of_order(
    conn: &mut PgConnection,
    changes: &[Change],
    unit: Unit,
    now: OffsetDateTime,
) -> Result<Option<Refusal>> {
    for change in changes.iter().filter(|change| change.delta > 0) {
        let drawn = &change.pool;
        let others: Vec<(String, String, i32)> = sqlx::query_as(
            "SELECT p.slot_id, s.capture_ref, p.minutes_total - p.drawn_minutes - p.refunded_minutes
               FROM p_auction.pool p JOIN p_auction.slot s ON s.id = p.slot_id
              WHERE s.seller = $1 AND s.buyer = $2 AND p.workspace_id = $3 AND p.status = 'active'
                AND p.expires_at < $4 AND p.expires_at > $5 AND p.starts_at <= $5
                AND s.release_state <> 'disputed' AND (p.unit IS NULL OR p.unit = $6)
              ORDER BY p.expires_at",
        )
        .bind(&drawn.seller)
        .bind(&drawn.buyer)
        .bind(&drawn.workspace_id)
        .bind(drawn.expires_at)
        .bind(now)
        .bind(unit.token())
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)?;
        for (slot_id, capture_ref, left) in others {
            let moved = changes
                .iter()
                .find(|other| other.pool.slot_id == slot_id)
                .map_or(0, |other| other.delta);
            if left > moved && crate::service::is_paid(conn, &capture_ref).await? {
                return Ok(Some(Refusal::new(
                    "draw_order",
                    format!(
                        "`{slot_id}` expires before `{}` and has {} minutes left: draw it first",
                        drawn.slot_id,
                        left - moved
                    ),
                )));
            }
        }
    }
    Ok(None)
}

/// One slice on its way to the books.
struct NewSlice<'a> {
    id: String,
    version_id: Option<&'a str>,
    minutes: i32,
    price: Money,
    buyer_fee: Money,
}

/// Writes a slice, and adds the money and the transfer it stands for.
async fn book_slice(
    conn: &mut PgConnection,
    pool: &Pool,
    slice: &NewSlice<'_>,
    now: OffsetDateTime,
    effects: Effects,
) -> Result<Effects> {
    sqlx::query(
        "INSERT INTO p_auction.pool_slice
             (id, pool_id, version_id, minutes, price_minor, buyer_fee_minor, settled_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&slice.id)
    .bind(&pool.id)
    .bind(slice.version_id)
    .bind(slice.minutes)
    .bind(slice.price.minor())
    .bind(slice.buyer_fee.minor())
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    // A few minutes of a cheap block can be worth less than a cent. They are drawn, and the cent is in
    // the part that reaches it.
    if slice.price.is_zero() && slice.buyer_fee.is_zero() {
        return Ok(effects);
    }
    Ok(effects
        .money(MoneyCommand::SettleSlice {
            capture_id: pool.capture_ref.clone(),
            payer: pool.buyer.clone(),
            payee: pool.seller.clone(),
            price: slice.price,
            buyer_fee: slice.buyer_fee,
            idempotency_key: slice_key(&slice.id),
        })
        .job(JobSpec::at(
            TRANSFER_JOB,
            json!({ "slice": slice.id, "seller": pool.seller, "capture_ref": pool.capture_ref }),
            now + TRANSFER_AFTER,
        )))
}

/// The key a slice is settled under.
#[must_use]
pub fn slice_key(slice_id: &str) -> String {
    format!("slice:{slice_id}")
}

/// The key a step of a correction is booked under.
#[must_use]
pub fn reversal_key(reversal_id: &str) -> String {
    format!("slice-back:{reversal_id}")
}

/// Draws `minutes` from a pool and settles what they are worth.
async fn draw(
    conn: &mut PgConnection,
    pool: &mut Pool,
    minutes: i32,
    version_id: &str,
    now: OffsetDateTime,
    effects: Effects,
    slices: &mut Vec<Value>,
) -> Result<Effects> {
    let (price, buyer_fee) = pool.step_to(pool.drawn_minutes + minutes)?;
    let slice = NewSlice {
        id: Ulid::new().to_string(),
        version_id: Some(version_id),
        minutes,
        price,
        buyer_fee,
    };
    let effects = book_slice(conn, pool, &slice, now, effects).await?;
    // A trial's row is there for its minutes, which the boards count by the day they were reported.
    // It settles nothing, so nobody is told of a settled part.
    if !pool.trial {
        slices.push(json!({
            "slot_id": pool.slot_id,
            "minutes": minutes,
            "amount_minor": price.minor(),
            "buyer_fee_minor": buyer_fee.minor(),
            "currency": price.currency().code(),
        }));
    }
    if pool.minutes_left() == 0 {
        // The rest of it may have gone back to the buyer before its last minute was reported.
        let ended = if pool.refunded_minutes > 0 {
            Status::Refunded
        } else {
            Status::Closed
        };
        end(conn, pool, ended, now).await?;
    }
    save(conn, pool, Some(now)).await?;
    counted(conn, &pool.slot_id, now).await?;
    Ok(effects)
}

/// A sale is in the seller's record from its first used minute, as a block is from its settlement.
async fn counted(conn: &mut PgConnection, slot_id: &str, now: OffsetDateTime) -> Result<()> {
    sqlx::query("UPDATE p_auction.slot SET settled_at = $2 WHERE id = $1 AND settled_at IS NULL")
        .bind(slot_id)
        .bind(now)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    Ok(())
}

/// Ends a pool with no minute left: its sale ends now, so its buyer's right to say the time was not
/// given runs from here and not from the last day it could have been used.
async fn end(
    conn: &mut PgConnection,
    pool: &mut Pool,
    status: Status,
    now: OffsetDateTime,
) -> Result<()> {
    pool.status = status;
    pool.closed_at = Some(now);
    sqlx::query(
        "UPDATE p_auction.slot SET end_at = GREATEST($2, start_at + INTERVAL '1 minute')
          WHERE id = $1",
    )
    .bind(&pool.slot_id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// One slice that a correction can take from.
struct Standing {
    id: String,
    minutes: i32,
    price: i64,
    buyer_fee: i64,
    reversed_price: i64,
    transferred: bool,
}

impl Standing {
    fn read(row: &sqlx::postgres::PgRow) -> Result<Self> {
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            minutes: row.try_get("minutes").map_err(upstream)?,
            price: row.try_get("price").map_err(upstream)?,
            buyer_fee: row.try_get("buyer_fee").map_err(upstream)?,
            reversed_price: row.try_get("reversed_price_minor").map_err(upstream)?,
            transferred: row.try_get("transferred").map_err(upstream)?,
        })
    }
}

/// The money of one step back: `price` and `buyer_fee` of `slice` are owed to the buyer again.
fn reversal(
    pool: &Pool,
    slice: &Standing,
    id: &str,
    price: Money,
    buyer_fee: Money,
) -> MoneyCommand {
    MoneyCommand::ReverseSlice {
        capture_id: pool.capture_ref.clone(),
        payer: pool.buyer.clone(),
        payee: pool.seller.clone(),
        price,
        buyer_fee,
        reversed_before: Money::from_minor(slice.reversed_price, price.currency()),
        slice_key: slice_key(&slice.id),
        idempotency_key: reversal_key(id),
    }
}

/// Gives `minutes` back to a pool (FR-015): the value returns from the day's own slices, the newest
/// first, and only then from the pool's others, which covers the cent that rounding may have put in a
/// neighbour.
async fn give_back(
    conn: &mut PgConnection,
    pool: &mut Pool,
    minutes: i32,
    version_id: &str,
    now: OffsetDateTime,
    mut effects: Effects,
) -> Result<Effects> {
    let (price, buyer_fee) = pool.step_to(pool.drawn_minutes - minutes)?;
    let currency = price.currency();
    let (mut left_minutes, mut left_price, mut left_fee) =
        (minutes, price.minor(), buyer_fee.minor());
    for slice in standing(conn, pool, version_id).await? {
        if left_minutes == 0 && left_price == 0 && left_fee == 0 {
            break;
        }
        let back_minutes = left_minutes.min(slice.minutes);
        let back_price = left_price.min(slice.price);
        let back_fee = left_fee.min(slice.buyer_fee);
        if back_minutes == 0 && back_price == 0 && back_fee == 0 {
            continue;
        }
        left_minutes -= back_minutes;
        left_price -= back_price;
        left_fee -= back_fee;
        let id = Ulid::new().to_string();
        take_back(
            conn,
            &slice,
            &id,
            Some(version_id),
            (back_minutes, back_price, back_fee),
            now,
        )
        .await?;
        if back_price == 0 && back_fee == 0 {
            continue;
        }
        effects = effects.money(reversal(
            pool,
            &slice,
            &id,
            Money::from_minor(back_price, currency),
            Money::from_minor(back_fee, currency),
        ));
    }
    if left_minutes != 0 || left_price != 0 || left_fee != 0 {
        return Err(EverNowError::internal(format!(
            "pool `{}` has settled less than a correction takes back",
            pool.id
        )));
    }
    if pool.status == Status::Closed {
        pool.status = Status::Active;
        pool.closed_at = None;
        sqlx::query("UPDATE p_auction.slot SET end_at = $2 WHERE id = $1")
            .bind(&pool.slot_id)
            .bind(pool.expires_at)
            .execute(&mut *conn)
            .await
            .map_err(upstream)?;
    }
    save(conn, pool, Some(now)).await?;
    Ok(effects)
}

/// What is left of a pool's slices, the corrected day's first and the newest first in each group.
async fn standing(conn: &mut PgConnection, pool: &Pool, version_id: &str) -> Result<Vec<Standing>> {
    let rows = sqlx::query(
        "SELECT x.id, x.minutes - x.reversed_minutes AS minutes,
                x.price_minor - x.reversed_price_minor AS price,
                x.buyer_fee_minor - x.reversed_fee_minor AS buyer_fee,
                x.reversed_price_minor, x.transfer_key IS NOT NULL AS transferred
           FROM p_auction.pool_slice x
           LEFT JOIN p_auction.usage_report r ON r.id = x.version_id
           JOIN p_auction.usage_report c ON c.id = $2
          WHERE x.pool_id = $1
          ORDER BY (r.report_id = c.report_id) IS TRUE DESC, x.settled_at DESC, x.id DESC",
    )
    .bind(&pool.id)
    .bind(version_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter().map(Standing::read).collect()
}

/// Writes one step back, on the slice and beside it: a correction's, or staff's when no version says so.
async fn take_back(
    conn: &mut PgConnection,
    slice: &Standing,
    id: &str,
    version_id: Option<&str>,
    (minutes, price, buyer_fee): (i32, i64, i64),
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "UPDATE p_auction.pool_slice
            SET reversed_minutes = reversed_minutes + $2,
                reversed_price_minor = reversed_price_minor + $3,
                reversed_fee_minor = reversed_fee_minor + $4
          WHERE id = $1",
    )
    .bind(&slice.id)
    .bind(minutes)
    .bind(price)
    .bind(buyer_fee)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    sqlx::query(
        "INSERT INTO p_auction.pool_reversal
             (id, slice_id, version_id, minutes, price_minor, buyer_fee_minor, after_transfer,
              reversed_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(&slice.id)
    .bind(version_id)
    .bind(minutes)
    .bind(price)
    .bind(buyer_fee)
    .bind(slice.transferred)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// `usage.accepted` (FR-024a): the accepted version, on the seller's topic. It names no buyer.
fn accepted(report_id: &str, report: &Report) -> PendingEvent {
    PendingEvent::new(
        format!("seller/{}", report.profile_handle),
        USAGE_ACCEPTED,
        json!({
            "schema_version": USAGE_SCHEMA_VERSION,
            "report_id": report_id,
            "seller_handle": report.profile_handle,
            "version": report.version,
            "previous_minutes": report.previous_minutes,
            "minutes": report.minutes,
            "unit": report.unit.token(),
            "billing_day": report.billing_day.to_string(),
            "billing_tz": report.billing_tz,
            "engagement_ref": report.engagement_ref,
            "by_instance": shares_json(&report.by_instance),
            "by_member": shares_json(&report.by_member),
            "drawn_from": shares_json(&report.drawn_from),
            "overage_minutes": report.overage_minutes,
            "work_summary": report.work_summary,
        }),
    )
}

/// The job that ends a pool on its last day, queued with its sale.
#[must_use]
pub fn expire_job(seller: &str, slot_id: &str, expires_at: OffsetDateTime) -> JobSpec {
    JobSpec::at(
        EXPIRE_JOB,
        json!({ "slot": slot_id, "seller": seller }),
        expires_at,
    )
}

/// What the expiry job found.
#[derive(Debug)]
pub enum Expiry {
    /// Its validity is over: apply these effects.
    Due(Effects),
    /// Not yet, or its payment is still unanswered: ask again at this instant.
    Later(OffsetDateTime),
    /// Nothing to do, now or ever.
    Never,
}

/// Ends a pool whose validity is over (FR-019): what is left of its price becomes the seller's in one
/// last slice, as D123 rules for the hours a buyer did not use. A trial's pool has no price, so
/// nothing moves.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn expire(conn: &mut PgConnection, slot_id: &str) -> Result<Expiry> {
    let Some(mut pool) = lock_pools(conn, &[slot_id.to_owned()]).await?.pop() else {
        return Ok(Expiry::Never);
    };
    let now = crate::store::db_clock(conn).await?;
    if matches!(pool.status, Status::Refunded | Status::Expired) {
        return Ok(Expiry::Never);
    }
    // A correction may still open a used-up pool again before its last day.
    if now < pool.expires_at {
        return Ok(Expiry::Later(pool.expires_at));
    }
    if pool.status == Status::Closed {
        return Ok(Expiry::Never);
    }
    // Its buyer's question is answered first.
    if pool.is_stopped() {
        return Ok(Expiry::Later(now + Duration::days(1)));
    }
    if !crate::service::is_paid(conn, &pool.capture_ref).await? {
        return Ok(Expiry::Later(now + Duration::hours(1)));
    }
    // A buyer who asked for these hours in time gets them before they become the seller's.
    if pool.open_request().is_some() {
        return Ok(Expiry::Later(now + Duration::hours(1)));
    }
    let slice = NewSlice {
        id: Ulid::new().to_string(),
        version_id: None,
        minutes: pool.minutes_left(),
        price: pool.value_left()?,
        buyer_fee: pool.fee_left()?,
    };
    // A trial's pool has no price, so its end settles nothing and writes no part.
    let effects = if slice.price.is_zero() && slice.buyer_fee.is_zero() {
        Effects::none()
    } else {
        book_slice(conn, &pool, &slice, now, Effects::none()).await?
    };
    pool.settled_price = pool.settled_price.checked_add(slice.price)?;
    pool.settled_fee = pool.settled_fee.checked_add(slice.buyer_fee)?;
    pool.status = Status::Expired;
    pool.closed_at = Some(now);
    save(conn, &pool, None).await?;
    counted(conn, &pool.slot_id, now).await?;
    Ok(Expiry::Due(effects))
}

/// A slice the transfer job was asked for, with its sale, read under the slot's lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payable {
    /// The slice.
    pub id: String,
    /// The sale.
    pub slot_id: String,
    /// Who is paid.
    pub seller: String,
    /// The capture that pays for it.
    pub capture_ref: String,
    /// When it became the seller's.
    pub settled_at: OffsetDateTime,
    /// The corrections booked against it, none of them after a transfer.
    pub reversals: Vec<String>,
}

/// Whether a slice can be paid out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Payment {
    /// Now: read what it credited, and book it with [`pay`].
    Due(Payable),
    /// Not before this instant.
    Later(OffsetDateTime),
    /// Never, or already.
    Never,
}

/// Judges a slice's transfer (FR-016): [`TRANSFER_AFTER`] and the seller's tier guard after it was
/// settled, never while its pool is disputed, and once.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown slice; [`EverNowError::Upstream`] on storage failure.
pub async fn payment_due(
    conn: &mut PgConnection,
    slice_id: &str,
    guard_hours: i64,
) -> Result<Payment> {
    let slot_id: Option<String> = sqlx::query_scalar(
        "SELECT p.slot_id FROM p_auction.pool_slice x JOIN p_auction.pool p ON p.id = x.pool_id
          WHERE x.id = $1",
    )
    .bind(slice_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let slot_id = slot_id.ok_or_else(|| EverNowError::not_found(format!("slice `{slice_id}`")))?;
    let Some(pool) = lock_pools(conn, core::slice::from_ref(&slot_id))
        .await?
        .pop()
    else {
        return Ok(Payment::Never);
    };
    let (settled_at, transfer_key): (OffsetDateTime, Option<String>) =
        sqlx::query_as("SELECT settled_at, transfer_key FROM p_auction.pool_slice WHERE id = $1")
            .bind(slice_id)
            .fetch_one(&mut *conn)
            .await
            .map_err(upstream)?;
    if transfer_key.is_some() {
        return Ok(Payment::Never);
    }
    let now = crate::store::db_clock(conn).await?;
    if pool.is_stopped() {
        return Ok(Payment::Later(now + Duration::days(1)));
    }
    let due = settled_at + TRANSFER_AFTER + Duration::hours(guard_hours);
    if now < due {
        return Ok(Payment::Later(due));
    }
    let reversals = sqlx::query_scalar(
        "SELECT id FROM p_auction.pool_reversal WHERE slice_id = $1 AND NOT after_transfer",
    )
    .bind(slice_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Payment::Due(Payable {
        id: slice_id.to_owned(),
        slot_id,
        seller: pool.seller,
        capture_ref: pool.capture_ref,
        settled_at,
        reversals,
    }))
}

/// A slice its seller was credited and has not been sent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpaid {
    /// The sale.
    pub slot_id: String,
    /// The capture its entries were booked against.
    pub capture_ref: String,
    /// Whether the sale's buyer has reported a problem, which stops it.
    pub disputed: bool,
    /// When it was credited.
    pub settled_at: OffsetDateTime,
    /// The keys of its entries: the slice's own, then one for each correction of it.
    pub entries: Vec<String>,
}

/// What `seller` has been credited for used hours and not been sent, oldest first.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn unpaid(conn: &mut PgConnection, seller: &str) -> Result<Vec<Unpaid>> {
    let rows: Vec<(String, String, bool, String, OffsetDateTime, Vec<String>)> = sqlx::query_as(
        "SELECT p.slot_id, s.capture_ref, s.release_state = 'disputed' OR p.status = 'frozen',
                x.id, x.settled_at,
                ARRAY(SELECT r.id FROM p_auction.pool_reversal r
                       WHERE r.slice_id = x.id AND NOT r.after_transfer)
           FROM p_auction.pool_slice x
           JOIN p_auction.pool p ON p.id = x.pool_id
           JOIN p_auction.slot s ON s.id = p.slot_id
          WHERE s.seller = $1 AND x.transfer_key IS NULL
            AND (x.price_minor > 0 OR x.buyer_fee_minor > 0)
          ORDER BY x.settled_at, x.id",
    )
    .bind(seller)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(rows
        .into_iter()
        .map(
            |(slot_id, capture_ref, disputed, slice, settled_at, reversals)| Unpaid {
                slot_id,
                capture_ref,
                disputed,
                settled_at,
                entries: core::iter::once(slice_key(&slice))
                    .chain(reversals.iter().map(|id| reversal_key(id)))
                    .collect(),
            },
        )
        .collect())
}

/// A correction of a slice that had already been paid out: the seller owes what is left of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owed {
    /// The correction.
    pub reversal_id: String,
    /// The capture it was booked against.
    pub capture_ref: String,
    /// What earlier transfers already kept back.
    pub netted_minor: i64,
}

/// What `seller` still owes from corrections, in `currency`, oldest first. The rows are locked, after
/// the slot's, so two transfers of one seller cannot keep the same correction back twice.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn owed_by(
    conn: &mut PgConnection,
    seller: &str,
    currency: Currency,
) -> Result<Vec<Owed>> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT r.id, s.capture_ref, r.netted_minor
           FROM p_auction.pool_reversal r
           JOIN p_auction.pool_slice x ON x.id = r.slice_id
           JOIN p_auction.pool p ON p.id = x.pool_id
           JOIN p_auction.slot s ON s.id = p.slot_id
          WHERE r.after_transfer AND NOT r.netted_whole AND s.seller = $1 AND p.currency = $2
          ORDER BY r.reversed_at, r.id
            FOR UPDATE OF r",
    )
    .bind(seller)
    .bind(currency.code())
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(rows
        .into_iter()
        .map(|(reversal_id, capture_ref, netted_minor)| Owed {
            reversal_id,
            capture_ref,
            netted_minor,
        })
        .collect())
}

/// What one transfer keeps back of one correction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Netting {
    /// The correction.
    pub reversal_id: String,
    /// How much of it.
    pub amount: Money,
    /// Whether nothing of it is left to keep back.
    pub whole: bool,
}

/// What the key of a slice's transfer starts with.
const TRANSFER_KEY: &str = "transfer:slice:";

/// The key a slice's transfer is booked under.
fn transfer_key(slice_id: &str) -> String {
    format!("{TRANSFER_KEY}{slice_id}")
}

/// The slice's key a transfer's ledger reference ends with, or `None` for a transfer of anything else.
/// The last one counts: a capture's own reference carries a buyer's free text.
#[must_use]
pub fn transfer_key_in(reference: &str) -> Option<&str> {
    reference
        .rfind(TRANSFER_KEY)
        .map(|start| &reference[start..])
}

/// Pays a slice out: `amount` is its net less `kept_back`. An amount of nothing is a slice that
/// corrections used up, which is settled with the seller without money moving.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn pay(
    conn: &mut PgConnection,
    slice: &Payable,
    amount: Money,
    kept_back: &[Netting],
) -> Result<Effects> {
    let key = transfer_key(&slice.id);
    sqlx::query(
        "UPDATE p_auction.pool_slice SET transfer_key = $2, transferred_at = clock_timestamp()
          WHERE id = $1",
    )
    .bind(&slice.id)
    .bind(&key)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    for netting in kept_back {
        sqlx::query(
            "INSERT INTO p_auction.pool_netting (slice_id, reversal_id, amount_minor)
             VALUES ($1, $2, $3)",
        )
        .bind(&slice.id)
        .bind(&netting.reversal_id)
        .bind(netting.amount.minor())
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
        sqlx::query(
            "UPDATE p_auction.pool_reversal
                SET netted_minor = netted_minor + $2, netted_whole = $3
              WHERE id = $1",
        )
        .bind(&netting.reversal_id)
        .bind(netting.amount.minor())
        .bind(netting.whole)
        .execute(&mut *conn)
        .await
        .map_err(upstream)?;
    }
    if !amount.is_positive() {
        return Ok(Effects::none());
    }
    Ok(Effects::none().money(MoneyCommand::Transfer {
        payee: slice.seller.clone(),
        amount,
        source_capture: slice.capture_ref.clone(),
        idempotency_key: key,
    }))
}

/// What a transfer kept back for minutes a later report corrected.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct KeptBack {
    /// The sale they were drawn from.
    pub slot_id: String,
    /// The capture that paid for it.
    pub capture_ref: String,
    /// The report that corrected them.
    pub report_id: String,
    /// How much.
    pub amount_minor: i64,
}

/// What a transfer paid for, as `payout.paid` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaidSlice {
    /// The sale.
    pub slot_id: String,
    /// The capture that paid for it.
    pub capture_ref: String,
    /// The report that used the minutes; `None` for those that expired unused.
    pub report_id: Option<String>,
    /// How many.
    pub minutes: i32,
    /// Their part of the sale's price, before the seller's fee.
    pub price_minor: i64,
    /// What was kept back of earlier payouts.
    pub kept_back: Vec<KeptBack>,
}

/// The slice a transfer's key paid, or `None` when the key is no slice's.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn paid_by(conn: &mut PgConnection, transfer_key: &str) -> Result<Option<PaidSlice>> {
    let slice: Option<(String, String, String, Option<String>, i32, i64)> = sqlx::query_as(
        "SELECT x.id, p.slot_id, s.capture_ref, u.report_id, x.minutes - back.minutes,
                x.price_minor - back.price
           FROM p_auction.pool_slice x
           JOIN p_auction.pool p ON p.id = x.pool_id
           JOIN p_auction.slot s ON s.id = p.slot_id
           LEFT JOIN p_auction.usage_report u ON u.id = x.version_id
          CROSS JOIN LATERAL (
                SELECT COALESCE(sum(r.minutes), 0)::INT AS minutes,
                       COALESCE(sum(r.price_minor), 0)::BIGINT AS price
                  FROM p_auction.pool_reversal r
                 WHERE r.slice_id = x.id AND NOT r.after_transfer) back
          WHERE x.transfer_key = $1",
    )
    .bind(transfer_key)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some((id, slot_id, capture_ref, report_id, minutes, price_minor)) = slice else {
        return Ok(None);
    };
    let kept_back = sqlx::query_as(
        "SELECT p.slot_id, s.capture_ref, u.report_id, n.amount_minor
           FROM p_auction.pool_netting n
           JOIN p_auction.pool_reversal r ON r.id = n.reversal_id
           JOIN p_auction.usage_report u ON u.id = r.version_id
           JOIN p_auction.pool_slice x ON x.id = r.slice_id
           JOIN p_auction.pool p ON p.id = x.pool_id
           JOIN p_auction.slot s ON s.id = p.slot_id
          WHERE n.slice_id = $1
          ORDER BY r.reversed_at, r.id",
    )
    .bind(&id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Some(PaidSlice {
        slot_id,
        capture_ref,
        report_id,
        minutes,
        price_minor,
        kept_back,
    }))
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money};
    use time::macros::{date, datetime};

    use super::{
        By, Finality, Pool, Report, SaleState, Settlement, Share, Status, Unit, parse_settlement,
    };

    fn pool() -> Pool {
        let usd = |minor| Money::from_minor(minor, Currency::Usd);
        Pool {
            id: "p".into(),
            slot_id: "s".into(),
            seller: "northwind".into(),
            buyer: "b".into(),
            capture_ref: "c".into(),
            workspace_id: "w".into(),
            price: usd(29_000),
            buyer_fee: usd(1_450),
            unit: None,
            minutes_total: 600,
            drawn_minutes: 0,
            settled_price: usd(0),
            settled_fee: usd(0),
            refunded_minutes: 0,
            refunded_price: usd(0),
            refunded_fee: usd(0),
            trial: false,
            sold_at: datetime!(2027-01-02 15:00 UTC),
            first_purchase: true,
            money_back: None,
            starts_at: datetime!(2027-01-04 09:00 UTC),
            expires_at: datetime!(2027-04-04 09:00 UTC),
            status: Status::Active,
            sale: SaleState::Stands,
            closed_at: None,
        }
    }

    fn report(unit: Unit, minutes: i32) -> Report {
        Report {
            idempotency_key: "k".into(),
            fingerprint: "f".into(),
            engagement_ref: "e".into(),
            profile_handle: "northwind".into(),
            billing_day: date!(2027 - 01 - 04),
            billing_tz: "Europe/Paris".into(),
            finality: Finality::Final,
            version: 1,
            previous_minutes: 0,
            minutes,
            unit,
            by_instance: Vec::new(),
            by_member: Vec::new(),
            drawn_from: vec![share("s", minutes)],
            trial_minutes: 0,
            overage_minutes: 0,
            work_summary: None,
        }
    }

    fn share(name: &str, minutes: i32) -> Share {
        Share {
            by: By::Sale,
            name: name.into(),
            minutes,
        }
    }

    /// Ten hours at $29 in five days of two hours: $58.00 and $2.90 each (SC-001).
    #[test]
    fn five_equal_days_settle_five_equal_parts() {
        let mut pool = pool();
        for day in 1..=5 {
            let (price, fee) = pool.step_to(day * 120).unwrap();
            assert_eq!((price.minor(), fee.minor()), (5_800, 290), "day {day}");
        }
        assert_eq!(pool.minutes_left(), 0);
        assert!(pool.value_left().unwrap().is_zero());
    }

    /// Any walk, back and forth, leaves the pool settled at exactly what its used minutes are worth.
    #[test]
    fn a_walk_back_and_forth_ends_on_the_price() {
        let mut pool = pool();
        let (mut price, mut fee) = (0, 0);
        for drawn in [6, 138, 126, 300, 294, 0, 7, 599, 600] {
            let up = drawn >= pool.drawn_minutes;
            let step = pool.step_to(drawn).unwrap();
            let sign = if up { 1 } else { -1 };
            price += sign * step.0.minor();
            fee += sign * step.1.minor();
            assert_eq!(price, 29_000 * i64::from(drawn) / 600, "at {drawn}");
        }
        assert_eq!((price, fee), (29_000, 1_450));
    }

    #[test]
    fn a_report_has_to_add_up() {
        assert!(report(Unit::Instance, 120).check().is_ok());
        assert!(report(Unit::Human, 7).check().is_ok());
        let wrong = |change: fn(&mut Report)| {
            let mut report = report(Unit::Instance, 120);
            change(&mut report);
            report.check().expect_err("refused").sentence
        };
        assert!(wrong(|r| r.minutes = 126).contains("126"));
        assert!(wrong(|r| r.drawn_from[0].minutes = 121).contains("steps of 6"));
        assert!(wrong(|r| r.overage_minutes = -6).contains("-6"));
        assert!(wrong(|r| r.version = 0).contains("count from 1"));
        assert!(wrong(|r| r.previous_minutes = -6).contains("count from 1"));
        assert!(wrong(|r| r.trial_minutes = 126).contains("trial_minutes"));
        assert!(wrong(|r| r.by_instance = vec![share("a", 60)]).contains("by_instance"));
        assert!(wrong(|r| r.drawn_from = vec![share("s", 60), share("s", 60)]).contains("twice"));
    }

    /// Two members at work at once are one team's time, so the members may add up to more.
    #[test]
    fn a_teams_minutes_may_overlap_and_members_minutes_may_not() {
        let members = vec![share("anna", 120), share("ben", 60)];
        let mut team = report(Unit::Team, 120);
        team.by_member = members.clone();
        assert!(team.check().is_ok());
        team.by_member = vec![share("anna", 126), share("ben", 60)];
        assert!(team.check().is_err(), "a member outworked the team");
        team.by_member = vec![share("anna", 54), share("ben", 60)];
        assert!(team.check().is_err(), "nobody worked the last minutes");

        let mut each = report(Unit::Member, 120);
        each.by_member = members;
        assert!(each.check().is_err());
        each.minutes = 180;
        each.drawn_from = vec![share("s", 180)];
        assert!(each.check().is_ok());
    }

    #[test]
    fn a_listing_says_how_it_pays_and_for_how_long() {
        assert_eq!(parse_settlement("block", None), Ok(Settlement::Block));
        assert_eq!(
            parse_settlement("pool", None),
            Ok(Settlement::Pool { validity_days: 90 })
        );
        assert_eq!(
            parse_settlement("pool", Some(365)),
            Ok(Settlement::Pool { validity_days: 365 })
        );
        for (token, days) in [
            ("pool", Some(29)),
            ("pool", Some(366)),
            ("block", Some(90)),
            ("slice", None),
        ] {
            assert!(parse_settlement(token, days).is_err(), "{token} {days:?}");
        }
    }
}
