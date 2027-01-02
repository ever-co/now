// SPDX-License-Identifier: Apache-2.0
//! A pool as its two parties read it (spec 039 FR-024, FR-025). Both are private: who used how much of
//! what they bought is on no public answer.

use ever_now_core::Result;
use serde_json::{Value, json};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row as _};
use time::{Date, Duration, OffsetDateTime};

use super::{MONEY_BACK_DAYS, Pool, Status, of_slot};
use crate::engine::wire;
use crate::store::upstream;

fn get<'r, T>(row: &'r PgRow, column: &str) -> Result<T>
where
    T: sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres>,
{
    row.try_get(column).map_err(upstream)
}

fn when(row: &PgRow, column: &str) -> Result<Option<String>> {
    Ok(get::<Option<OffsetDateTime>>(row, column)?.map(wire))
}

fn day(row: &PgRow) -> Result<String> {
    Ok(get::<Date>(row, "billing_day")?.to_string())
}

/// What both parties read of a pool: its minutes, its money and its days.
fn summary(pool: &Pool) -> Value {
    let was_called_off = pool.trial && pool.status == Status::Refunded;
    let minutes_left = if pool.is_unpaid() || was_called_off {
        0
    } else {
        pool.minutes_left()
    };
    json!({
        "status": pool.standing().token(),
        "trial": pool.trial,
        "unit": pool.unit.map(super::Unit::token),
        "minutes_total": pool.minutes_total,
        "used_minutes": pool.drawn_minutes,
        "refunded_minutes": pool.refunded_minutes,
        "remaining_minutes": minutes_left,
        "currency": pool.price.currency().code(),
        "price_minor": pool.price.minor(),
        "buyer_fee_minor": pool.buyer_fee.minor(),
        "starts_at": wire(pool.starts_at),
        "expires_at": wire(pool.expires_at),
        "closed_at": pool.closed_at.map(wire),
    })
}

/// The pool of a sale as the workspace that sold it reads it: every accepted version, every part paid,
/// what came back of them, and what went back to the buyer. `None` for a block.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn for_workspace(conn: &mut PgConnection, slot_id: &str) -> Result<Option<Value>> {
    let Some(pool) = of_slot(conn, slot_id).await? else {
        return Ok(None);
    };
    let mut view = summary(&pool);
    view["first_purchase"] = pool.first_purchase.into();
    view["settled_minor"] = pool.settled_price.minor().into();
    view["value_remaining_minor"] = if pool.is_unpaid() {
        0.into()
    } else {
        pool.value_left()?.minor().into()
    };
    view["money_back"] = pool.money_back.map_or(
        Value::Null,
        |(asked, due)| json!({ "asked_at": wire(asked), "decided_by": wire(due) }),
    );
    view["reports"] = reports(conn, &pool).await?;
    // A trial pays its seller nothing for a used minute, so it has no parts to list.
    let has_parts = !pool.trial;
    view["slices"] = if has_parts {
        slices(conn, &pool).await?
    } else {
        json!([])
    };
    view["reversals"] = if has_parts {
        reversals(conn, &pool).await?
    } else {
        json!([])
    };
    view["refunds"] = refunds(conn, &pool).await?;
    Ok(Some(view))
}

async fn rows_of(conn: &mut PgConnection, sql: &'static str, pool: &Pool) -> Result<Vec<PgRow>> {
    sqlx::query(sql)
        .bind(&pool.id)
        .fetch_all(&mut *conn)
        .await
        .map_err(upstream)
}

async fn reports(conn: &mut PgConnection, pool: &Pool) -> Result<Value> {
    rows_of(
        conn,
        "SELECT u.report_id, u.version, u.status, u.engagement_ref, u.billing_day, u.billing_tz,
                u.minutes, d.minutes AS drawn_minutes, u.work_summary, u.accepted_at
           FROM p_auction.pool_draw d JOIN p_auction.usage_report u ON u.id = d.version_id
          WHERE d.pool_id = $1
          ORDER BY u.accepted_at, u.id",
        pool,
    )
    .await?
    .iter()
    .map(|row| {
        Ok(json!({
            "report_id": get::<String>(row, "report_id")?,
            "version": get::<i32>(row, "version")?,
            "status": get::<String>(row, "status")?,
            "engagement_ref": get::<String>(row, "engagement_ref")?,
            "billing_day": day(row)?,
            "billing_tz": get::<String>(row, "billing_tz")?,
            "minutes": get::<i32>(row, "minutes")?,
            "drawn_minutes": get::<i32>(row, "drawn_minutes")?,
            "work_summary": get::<Option<String>>(row, "work_summary")?,
            "accepted_at": when(row, "accepted_at")?,
        }))
    })
    .collect()
}

async fn slices(conn: &mut PgConnection, pool: &Pool) -> Result<Value> {
    rows_of(
        conn,
        "SELECT u.report_id, u.version, x.minutes, x.price_minor, x.buyer_fee_minor, x.settled_at,
                x.transferred_at
           FROM p_auction.pool_slice x LEFT JOIN p_auction.usage_report u ON u.id = x.version_id
          WHERE x.pool_id = $1
          ORDER BY x.settled_at, x.id",
        pool,
    )
    .await?
    .iter()
    .map(|row| {
        Ok(json!({
            "report_id": get::<Option<String>>(row, "report_id")?,
            "version": get::<Option<i32>>(row, "version")?,
            "minutes": get::<i32>(row, "minutes")?,
            "price_minor": get::<i64>(row, "price_minor")?,
            "buyer_fee_minor": get::<i64>(row, "buyer_fee_minor")?,
            "settled_at": when(row, "settled_at")?,
            "transferred_at": when(row, "transferred_at")?,
        }))
    })
    .collect()
}

async fn reversals(conn: &mut PgConnection, pool: &Pool) -> Result<Value> {
    rows_of(
        conn,
        "SELECT u.report_id, u.version, r.minutes, r.price_minor, r.buyer_fee_minor,
                r.after_transfer, r.reversed_at
           FROM p_auction.pool_reversal r
           JOIN p_auction.pool_slice x ON x.id = r.slice_id
           LEFT JOIN p_auction.usage_report u ON u.id = r.version_id
          WHERE x.pool_id = $1
          ORDER BY r.reversed_at, r.id",
        pool,
    )
    .await?
    .iter()
    .map(|row| {
        Ok(json!({
            "report_id": get::<Option<String>>(row, "report_id")?,
            "version": get::<Option<i32>>(row, "version")?,
            "minutes": get::<i32>(row, "minutes")?,
            "price_minor": get::<i64>(row, "price_minor")?,
            "buyer_fee_minor": get::<i64>(row, "buyer_fee_minor")?,
            "after_transfer": get::<bool>(row, "after_transfer")?,
            "reversed_at": when(row, "reversed_at")?,
        }))
    })
    .collect()
}

async fn refunds(conn: &mut PgConnection, pool: &Pool) -> Result<Value> {
    rows_of(
        conn,
        "SELECT reason, minutes, price_minor, buyer_fee_minor, refunded_at
           FROM p_auction.pool_refund WHERE pool_id = $1 ORDER BY refunded_at, refund_key",
        pool,
    )
    .await?
    .iter()
    .map(|row| {
        Ok(json!({
            "reason": get::<String>(row, "reason")?,
            "minutes": get::<i32>(row, "minutes")?,
            "price_minor": get::<i64>(row, "price_minor")?,
            "buyer_fee_minor": get::<i64>(row, "buyer_fee_minor")?,
            "refunded_at": when(row, "refunded_at")?,
        }))
    })
    .collect()
}

/// The pool of a purchase as its buyer reads it: hours bought, used, returned and left, what was done
/// each day, whether the unused ones can go back, and whether a problem can be reported while they are
/// used. `None` for a block.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn for_buyer(
    conn: &mut PgConnection,
    slot_id: &str,
    now: OffsetDateTime,
) -> Result<Option<Value>> {
    let Some(pool) = of_slot(conn, slot_id).await? else {
        return Ok(None);
    };
    let mut view = held(&pool, now)?;
    view["slot_id"] = pool.slot_id.clone().into();
    view["seller"] = pool.seller.clone().into();
    view["days"] = days(conn, &pool).await?;
    // A trial's buyer has no refusal to give: its fee is not returned.
    let can_report = !pool.trial && pool.in_use(now) && is_unanswered(conn, &pool).await?;
    view["can_report"] = can_report.into();
    Ok(Some(view))
}

/// Whether the buyer has said nothing yet on whether the time was given, which they can say once.
async fn is_unanswered(conn: &mut PgConnection, pool: &Pool) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT release_state IN ('none', 'pending') FROM p_auction.slot WHERE id = $1",
    )
    .bind(&pool.slot_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// [`for_buyer`] without the days, for a list of purchases.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn held_by_buyer(
    conn: &mut PgConnection,
    slot_id: &str,
    now: OffsetDateTime,
) -> Result<Option<Value>> {
    let Some(pool) = of_slot(conn, slot_id).await? else {
        return Ok(None);
    };
    held(&pool, now).map(Some)
}

fn held(pool: &Pool, now: OffsetDateTime) -> Result<Value> {
    let refunded = pool.refunded_price.checked_add(pool.refunded_fee)?;
    let mut view = summary(pool);
    view["refunded_minor"] = refunded.minor().into();
    view["money_back"] = money_back(pool, now);
    Ok(view)
}

/// Whether the unused hours can go back, in one of four states, with the sentence of a refusal.
fn money_back(pool: &Pool, now: OffsetDateTime) -> Value {
    if pool.money_back.is_some() && pool.refunded_minutes > 0 {
        return json!({ "state": "returned", "kept_until": pool.held_until().map(wire) });
    }
    if let Some((asked, due)) = pool.open_request() {
        return json!({
            "state": "asked", "asked_at": wire(asked), "decided_by": wire(due),
        });
    }
    match pool.keeps_its_hours(now) {
        None => json!({
            "state": "available",
            "until": wire(pool.sold_at + Duration::days(MONEY_BACK_DAYS)),
        }),
        Some(refusal) => json!({
            "state": "unavailable", "code": refusal.code, "why": refusal.sentence,
        }),
    }
}

/// The last accepted version of each day, newest day first. A day that is not over is not in it: its
/// minutes are not counted yet.
async fn days(conn: &mut PgConnection, pool: &Pool) -> Result<Value> {
    rows_of(
        conn,
        "SELECT last.billing_day, last.billing_tz, last.work_summary, d.minutes
           FROM (SELECT DISTINCT ON (u.report_id) u.id, u.billing_day, u.billing_tz, u.work_summary
                   FROM p_auction.usage_report u
                  WHERE u.status = 'final'
                    AND u.report_id IN (SELECT v.report_id FROM p_auction.pool_draw x
                                          JOIN p_auction.usage_report v ON v.id = x.version_id
                                         WHERE x.pool_id = $1)
                  ORDER BY u.report_id, u.version DESC) last
           JOIN p_auction.pool_draw d ON d.version_id = last.id AND d.pool_id = $1
          ORDER BY last.billing_day DESC, last.id DESC",
        pool,
    )
    .await?
    .iter()
    .map(|row| {
        Ok(json!({
            "billing_day": day(row)?,
            "billing_tz": get::<String>(row, "billing_tz")?,
            "minutes": get::<i32>(row, "minutes")?,
            "work_summary": get::<Option<String>>(row, "work_summary")?,
        }))
    })
    .collect()
}

/// A page of the versions a workspace's reports were accepted as, oldest first, each with its cursor:
/// the version's own id, minted under the lock that serialises the workspace's reports. A provisional
/// version another one came after is not among them.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn reports_since(
    conn: &mut PgConnection,
    workspace_id: &str,
    since: &str,
    limit: i64,
) -> Result<Vec<(String, Value)>> {
    sqlx::query(
        "SELECT u.id, u.report_id, u.version, u.status, u.engagement_ref, u.profile_handle,
                u.billing_day, u.billing_tz, u.previous_minutes, u.minutes, u.unit, u.by_instance,
                u.by_member, u.trial_minutes, u.overage_minutes, u.work_summary, u.accepted_at,
                (SELECT COALESCE(jsonb_agg(jsonb_build_object('slot_id', p.slot_id,
                                                              'minutes', d.minutes)
                                           ORDER BY p.expires_at, p.slot_id), '[]')
                   FROM p_auction.pool_draw d JOIN p_auction.pool p ON p.id = d.pool_id
                  WHERE d.version_id = u.id) AS drawn_from
           FROM p_auction.usage_report u
          WHERE u.workspace_id = $1 AND u.id > $2 AND u.status <> 'superseded'
          ORDER BY u.id
          LIMIT $3",
    )
    .bind(workspace_id)
    .bind(since)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?
    .iter()
    .map(|row| Ok((get(row, "id")?, version(row)?)))
    .collect()
}

fn version(row: &PgRow) -> Result<Value> {
    Ok(json!({
        "report_id": get::<String>(row, "report_id")?,
        "version": get::<i32>(row, "version")?,
        "status": get::<String>(row, "status")?,
        "engagement_ref": get::<String>(row, "engagement_ref")?,
        "profile_handle": get::<String>(row, "profile_handle")?,
        "billing_day": day(row)?,
        "billing_tz": get::<String>(row, "billing_tz")?,
        "previous_minutes": get::<i32>(row, "previous_minutes")?,
        "minutes": get::<i32>(row, "minutes")?,
        "unit": get::<String>(row, "unit")?,
        "by_instance": get::<Value>(row, "by_instance")?,
        "by_member": get::<Value>(row, "by_member")?,
        "drawn_from": get::<Value>(row, "drawn_from")?,
        "trial_minutes": get::<i32>(row, "trial_minutes")?,
        "overage_minutes": get::<i32>(row, "overage_minutes")?,
        "work_summary": get::<Option<String>>(row, "work_summary")?,
        "accepted_at": when(row, "accepted_at")?,
    }))
}
