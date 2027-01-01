// SPDX-License-Identifier: Apache-2.0
//! Hours that go back to a pool's buyer (spec 039 FR-020 to FR-023; ruling D123).
//!
//! # Three ways back
//!
//! - **The 30-day money-back.** The unused hours of a buyer's first purchase from a workspace, asked
//!   for within thirty days. The seller's reports get a little time to arrive first, and the minutes
//!   counted are the ones acknowledged when the request is decided.
//! - **A cancellation** before the start, of a pool nobody has used: the whole payment.
//! - **An upheld refusal**: what nobody used, and what was paid for used hours and has not been sent to
//!   the seller yet. What was sent stays sent.
//!
//! # To the cent
//!
//! What goes back is a difference of the same running totals the parts are cut from, so at the close
//! the parts less their reversals plus what went back are the payment itself (FR-023).

use ever_now_core::{EverNowError, JobSpec, Money, MoneyCommand, Result};
use ever_now_plugin_api::Effects;
use serde_json::{Value, json};
use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use super::{Answer, Pool, Refusal, Standing, Status, end, lock_pools, reversal, save, take_back};
use crate::engine::{self, SaleRefund, wire};
use crate::store::upstream;

/// The job that answers a buyer who asked for their unused hours back.
pub const MONEY_BACK_JOB: &str = "pool.money_back";
/// How long after the sale a buyer may ask.
pub const MONEY_BACK_DAYS: i64 = 30;
/// What the money-back covers, in the words every refusal of one uses.
pub const MONEY_BACK_RULE: &str =
    "the 30-day money-back covers unused hours of your first block only";

/// How long a decision that cannot be taken yet waits before it is tried again.
const TRY_AGAIN: Duration = Duration::hours(1);
/// How long the minutes of a day the seller has not closed yet are kept, after the rest went back: the
/// day itself, in any time zone, and the time its final report takes.
const OPEN_DAY: Duration = Duration::days(2);

/// What one return gives back.
#[derive(Debug, Clone, Copy)]
struct Back {
    minutes: i32,
    price: Money,
    buyer_fee: Money,
}

/// A request that was taken: the job that decides it, and what the buyer is told.
#[derive(Debug, Clone)]
pub struct Request {
    /// The job. Nothing for a request that was made before.
    pub effects: Effects,
    /// The answer.
    pub answer: Value,
}

impl Pool {
    /// A request for the unused hours that is not answered whole: when it was made, and when it is
    /// decided at the latest.
    pub(super) fn open_request(&self) -> Option<(OffsetDateTime, OffsetDateTime)> {
        self.money_back.filter(|_| self.status == Status::Active)
    }

    /// Until when the minutes of a day the seller has not closed are kept, once the rest went back.
    pub(super) fn held_until(&self) -> Option<OffsetDateTime> {
        self.open_request()
            .filter(|_| self.refunded_minutes > 0)
            .map(|(_, due)| due + OPEN_DAY)
    }

    /// Why this pool's unused hours cannot go back at `now`, if they cannot.
    pub(super) fn keeps_its_hours(&self, now: OffsetDateTime) -> Option<Refusal> {
        let because = |code, sentence: &str| Some(Refusal::new(code, sentence));
        if self.trial {
            return because("not_covered", crate::trial::NOT_REFUNDABLE);
        }
        if self.status == Status::Refunded || self.refunded_minutes > 0 {
            return because(
                "pool_refunded",
                "the unused hours of this purchase have gone back to you already",
            );
        }
        if self.status == Status::Expired {
            return because("pool_expired", "the hours of this purchase have expired");
        }
        if self.minutes_left() == 0 {
            return because(
                "nothing_unused",
                "every hour of this purchase has been used",
            );
        }
        if self.is_disputed() {
            return because(
                "pool_frozen",
                "you reported a problem with this purchase, and that is answered first",
            );
        }
        let is_late = now > self.sold_at + Duration::days(MONEY_BACK_DAYS);
        if !self.first_purchase || is_late {
            return because("not_covered", MONEY_BACK_RULE);
        }
        if self.drawn_minutes == 0 && now < self.starts_at {
            return because(
                "cancel_instead",
                "nothing of this purchase has been used and it has not started: cancel it, and the \
                 whole payment comes back",
            );
        }
        None
    }
}

/// Takes a buyer's request for the unused hours of their purchase (FR-020). It is decided by a job:
/// `wait` after the request, or as soon as a report that names the purchase arrives. Asking twice is
/// asking once.
///
/// # Errors
/// [`EverNowError::NotFound`] for a purchase that is not `buyer`'s, in the words an unknown one gets;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn ask_money_back(
    conn: &mut PgConnection,
    slot_id: &str,
    buyer: &str,
    wait: Duration,
) -> Answer<Request> {
    let sale = crate::store::lock_slot(conn, slot_id)
        .await?
        .filter(|sale| sale.pending.buyer == buyer)
        .ok_or_else(|| EverNowError::not_found(format!("purchase `{slot_id}`")))?;
    if sale.trial.is_some() {
        return Ok(Err(Refusal::new(
            "not_covered",
            crate::trial::NOT_REFUNDABLE,
        )));
    }
    let Some(pool) = super::of_slot(conn, slot_id).await? else {
        return Ok(Err(Refusal::new(
            "not_a_pool",
            "this purchase is one block of time, so it has no unused hours to give back",
        )));
    };
    if let Some((asked, due)) = pool.open_request()
        && pool.refunded_minutes == 0
    {
        return Ok(Ok(Request {
            effects: Effects::none(),
            answer: taken(&pool, asked, due),
        }));
    }
    let now = crate::store::db_clock(conn).await?;
    if let Some(refusal) = pool.keeps_its_hours(now) {
        return Ok(Err(refusal));
    }
    if !crate::service::is_paid(conn, &pool.capture_ref).await? {
        return Ok(Err(Refusal::new(
            "pool_unpaid",
            "the payment for this purchase has not arrived yet, so there is nothing to give back",
        )));
    }
    let due = now + wait;
    sqlx::query(
        "UPDATE p_auction.pool SET money_back_asked_at = $2, money_back_due_at = $3 WHERE id = $1",
    )
    .bind(&pool.id)
    .bind(now)
    .bind(due)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(Ok(Request {
        effects: Effects::none().job(JobSpec::at(MONEY_BACK_JOB, payload(&pool), due)),
        answer: taken(&pool, now, due),
    }))
}

fn payload(pool: &Pool) -> Value {
    json!({ "slot": pool.slot_id, "seller": pool.seller })
}

/// What a buyer whose request was taken is told.
fn taken(pool: &Pool, asked: OffsetDateTime, due: OffsetDateTime) -> Value {
    json!({
        "slot_id": pool.slot_id,
        "outcome": "asked",
        "asked_at": wire(asked),
        "decided_by": wire(due),
        "unused_minutes": pool.minutes_left(),
    })
}

/// Adds the decision of every open request on `pools`, due now: a report that names the purchase has
/// just arrived, and that is what the decision was waiting for.
pub(super) fn answer_now(effects: Effects, pools: &[Pool]) -> Effects {
    pools
        .iter()
        .filter(|pool| pool.open_request().is_some())
        .fold(effects, |effects, pool| {
            effects.job(JobSpec::now(MONEY_BACK_JOB, payload(pool)))
        })
}

/// What the money-back job found.
#[derive(Debug)]
pub enum Decision {
    /// The hours go back: apply these effects.
    Returned {
        /// The refund.
        effects: Effects,
        /// The capture of a sale this ended, whose end is to be announced now.
        ended: Option<String>,
    },
    /// Not yet: ask again at this instant.
    Later(OffsetDateTime),
    /// Nothing to do: it was decided, or there is nothing left to give back.
    Never,
}

/// Decides an open request (FR-020): what no accepted report has used goes back, price and buyer fee
/// together, and the pool ends.
///
/// Minutes that only a provisional report names are of a day that is not closed. They are neither used
/// nor unused yet, so they stay while the rest goes back: that day's final version uses them, and what
/// it leaves, or all of them after [`OPEN_DAY`], goes back too.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn decide_money_back(conn: &mut PgConnection, slot_id: &str) -> Result<Decision> {
    let Some(mut pool) = lock_pools(conn, &[slot_id.to_owned()]).await?.pop() else {
        return Ok(Decision::Never);
    };
    let Some((asked, due)) = pool.open_request() else {
        return Ok(Decision::Never);
    };
    let now = crate::store::db_clock(conn).await?;
    if pool.is_disputed() {
        return Ok(Decision::Later(now + TRY_AGAIN));
    }
    let is_first = pool.refunded_minutes == 0;
    if is_first && now < due && !reported_since(conn, &pool, asked).await? {
        return Ok(Decision::Later(due));
    }
    let kept_until = due + OPEN_DAY;
    let kept = if now < kept_until {
        claimed(conn, &pool).await?
    } else {
        0
    };
    let is_partial = kept > 0;
    let minutes = pool.minutes_left() - kept;
    if is_partial && (minutes == 0 || !is_first) {
        return Ok(Decision::Later(kept_until));
    }
    let used = pool.drawn_minutes + kept;
    let (price, buyer_fee) = pool.worth_at(used)?;
    let back = Back {
        minutes,
        price: pool
            .price
            .checked_sub(price)?
            .checked_sub(pool.refunded_price)?,
        buyer_fee: pool
            .buyer_fee
            .checked_sub(buyer_fee)?
            .checked_sub(pool.refunded_fee)?,
    };
    let refund = give_to_buyer(conn, &mut pool, SaleRefund::MoneyBack, back, now).await?;
    let mut effects = Effects::none();
    // The last minutes of a cheap purchase can be worth less than a cent, and no payment is that small.
    let is_worthless = back.price.is_zero() && back.buyer_fee.is_zero();
    if !is_worthless {
        effects = effects.money(refund);
    }
    if is_partial {
        effects = effects.job(JobSpec::at(MONEY_BACK_JOB, payload(&pool), kept_until));
    } else {
        end(conn, &mut pool, Status::Refunded, now).await?;
    }
    save(conn, &pool, None).await?;
    if used == 0 {
        // Nothing of it ever happened, so there is no end to announce and nothing to answer for.
        let why = Some("the buyer took the money back with no hour used");
        crate::store::set_release_state(conn, slot_id, "refunded", why, now).await?;
    }
    Ok(Decision::Returned {
        effects,
        ended: (!is_partial).then(|| pool.capture_ref.clone()),
    })
}

/// Whether a report that names this pool was taken after `asked`.
async fn reported_since(
    conn: &mut PgConnection,
    pool: &Pool,
    asked: OffsetDateTime,
) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM p_auction.pool_draw d
                          JOIN p_auction.usage_report u ON u.id = d.version_id
                         WHERE d.pool_id = $1 AND u.accepted_at > $2)",
    )
    .bind(&pool.id)
    .bind(asked)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// The minutes provisional reports name beyond what each day's final version drew: a day that is not
/// over is the freshest thing known about it (FR-009).
async fn claimed(conn: &mut PgConnection, pool: &Pool) -> Result<i32> {
    let claimed: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(GREATEST(d.minutes - COALESCE(last.minutes, 0), 0)), 0)
           FROM p_auction.pool_draw d
           JOIN p_auction.usage_report u ON u.id = d.version_id AND u.status = 'provisional'
           LEFT JOIN LATERAL (
                SELECT (SELECT f.minutes FROM p_auction.pool_draw f
                         WHERE f.version_id = v.id AND f.pool_id = d.pool_id) AS minutes
                  FROM p_auction.usage_report v
                 WHERE v.report_id = u.report_id AND v.status = 'final'
                 ORDER BY v.version DESC LIMIT 1) last ON true
          WHERE d.pool_id = $1",
    )
    .bind(&pool.id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(
        i32::try_from(claimed).map_or(pool.minutes_left(), |minutes| {
            minutes.min(pool.minutes_left())
        }),
    )
}

/// Writes a return down on the pool and beside it, and answers the refund it is.
async fn give_to_buyer(
    conn: &mut PgConnection,
    pool: &mut Pool,
    reason: SaleRefund,
    back: Back,
    now: OffsetDateTime,
) -> Result<MoneyCommand> {
    let earlier: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_auction.pool_refund WHERE pool_id = $1 AND reason = $2",
    )
    .bind(&pool.id)
    .bind(reason.token())
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    let key = engine::refund_key(&pool.slot_id, reason, earlier);
    sqlx::query(
        "INSERT INTO p_auction.pool_refund
             (refund_key, pool_id, reason, minutes, price_minor, buyer_fee_minor, refunded_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&key)
    .bind(&pool.id)
    .bind(reason.token())
    .bind(back.minutes)
    .bind(back.price.minor())
    .bind(back.buyer_fee.minor())
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    pool.refunded_minutes += back.minutes;
    pool.refunded_price = pool.refunded_price.checked_add(back.price)?;
    pool.refunded_fee = pool.refunded_fee.checked_add(back.buyer_fee)?;
    Ok(MoneyCommand::Refund {
        capture_id: pool.capture_ref.clone(),
        payer: pool.buyer.clone(),
        amount: back.price.checked_add(back.buyer_fee)?,
        idempotency_key: key,
    })
}

/// Closes a pool nobody used, whose sale its buyer cancelled before the start (FR-021). The sale's own
/// decision books the refund of the whole charge, under the same key.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub(crate) async fn cancel(
    conn: &mut PgConnection,
    mut pool: Pool,
    now: OffsetDateTime,
) -> Result<()> {
    let whole = Back {
        minutes: pool.minutes_total,
        price: pool.price,
        buyer_fee: pool.buyer_fee,
    };
    give_to_buyer(conn, &mut pool, SaleRefund::Cancellation, whole, now).await?;
    pool.status = Status::Refunded;
    pool.closed_at = Some(now);
    save(conn, &pool, None).await
}

/// Returns what an upheld refusal gives back (FR-022): the parts that were not sent to the seller are
/// reversed, and with what nobody used they are the refund. Answers its amount beside the effects.
///
/// # Errors
/// [`EverNowError::Invalid`] when all of it was sent already, so there is nothing to return;
/// [`EverNowError::Upstream`] on storage failure.
pub(crate) async fn uphold(
    conn: &mut PgConnection,
    mut pool: Pool,
    now: OffsetDateTime,
) -> Result<(Effects, Money)> {
    let was_open = pool.status == Status::Active;
    let mut back = Back {
        minutes: if was_open { pool.minutes_left() } else { 0 },
        price: pool.value_left()?,
        buyer_fee: pool.fee_left()?,
    };
    let mut effects = Effects::none();
    for (slice, was_used) in not_sent(conn, &pool).await? {
        let id = Ulid::new().to_string();
        let whole = (slice.minutes, slice.price, slice.buyer_fee);
        take_back(conn, &slice, &id, None, whole, now).await?;
        let price = Money::from_minor(slice.price, pool.price.currency());
        let buyer_fee = Money::from_minor(slice.buyer_fee, pool.price.currency());
        back.minutes += slice.minutes;
        back.price = back.price.checked_add(price)?;
        back.buyer_fee = back.buyer_fee.checked_add(buyer_fee)?;
        pool.settled_price = pool.settled_price.checked_sub(price)?;
        pool.settled_fee = pool.settled_fee.checked_sub(buyer_fee)?;
        if was_used {
            pool.drawn_minutes -= slice.minutes;
        }
        if !price.is_zero() || !buyer_fee.is_zero() {
            effects = effects.money(reversal(&pool, &slice, &id, price, buyer_fee));
        }
    }
    let amount = back.price.checked_add(back.buyer_fee)?;
    if amount.is_zero() {
        return Err(EverNowError::invalid(
            "all of this sale has been sent to the seller already, so there is nothing left of it \
             to return to the buyer",
        ));
    }
    let refund = give_to_buyer(conn, &mut pool, SaleRefund::DisputeUpheld, back, now).await?;
    if was_open {
        end(conn, &mut pool, Status::Refunded, now).await?;
    } else {
        pool.status = Status::Refunded;
    }
    save(conn, &pool, None).await?;
    Ok((effects.money(refund), amount))
}

/// What stands of the parts that have not been sent to the seller, each with whether its minutes were
/// used: those of a pool that expired were not.
async fn not_sent(conn: &mut PgConnection, pool: &Pool) -> Result<Vec<(Standing, bool)>> {
    sqlx::query(
        "SELECT id, minutes - reversed_minutes AS minutes,
                price_minor - reversed_price_minor AS price,
                buyer_fee_minor - reversed_fee_minor AS buyer_fee, reversed_price_minor,
                false AS transferred, version_id IS NOT NULL AS was_used
           FROM p_auction.pool_slice
          WHERE pool_id = $1 AND transfer_key IS NULL
            AND (minutes > reversed_minutes OR price_minor > reversed_price_minor
                 OR buyer_fee_minor > reversed_fee_minor)
          ORDER BY settled_at, id",
    )
    .bind(&pool.id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(|row| {
        Ok((
            Standing::read(row)?,
            row.try_get("was_used").map_err(upstream)?,
        ))
    })
    .collect()
}

/// The minutes the refund booked under `refund_key` returned, or `None` when it is no pool's.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn minutes_refunded(conn: &mut PgConnection, refund_key: &str) -> Result<Option<i32>> {
    sqlx::query_scalar("SELECT minutes FROM p_auction.pool_refund WHERE refund_key = $1")
        .bind(refund_key)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)
}
