// SPDX-License-Identifier: Apache-2.0
//! The sales and payouts read-back of a seller workspace (spec 034 FR-044, FR-045, US6).
//!
//! An Ever Ops instance that missed a webhook pages these to recover: every sale of the workspace's
//! accounts in commit order, and every transfer to its payees with the ledger's own amounts.
//!
//! # The buyer's contact is the one gated field
//!
//! `GET /slots/{id}` carries `buyer_contact` only once `contact_exchanged_at` is set — the single
//! stored fact every D86 disclosure reads, here exactly as on the seller's own dashboard
//! (`crate::my`). Before that it is `null`, and the list never carries it at all.
//!
//! # Who may read
//!
//! A credential needs `payouts.read` — sales and money are not "the workspace's accounts and
//! listings", which every scope implies. A signed-in member reads the list; the buyer's contact is
//! for owners and admins, the people the seller mail goes to (FR-046).

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::workspace::Scope;
use serde::Deserialize;
use sqlx::Row as _;
use time::OffsetDateTime;

use super::{Caller, Refusal, Who, refuse, resolve, rfc3339, service_unavailable};
use crate::AppState;

/// The largest page either read-back returns.
pub const READBACK_MAX: i64 = 200;

/// Paging for `GET /slots`, `GET /payouts` and `GET /usage-reports`.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SinceQuery {
    /// The `next_since` of the previous page; absent starts at the beginning.
    #[serde(default)]
    pub since: Option<String>,
    /// Page size, 1–200 (default 100).
    #[serde(default)]
    pub limit: Option<i64>,
}

/// Admits a read of sales or money: a credential holding `payouts.read`, or any member.
fn require_money_read(caller: &Caller) -> Result<(), Refusal> {
    match &caller.who {
        Who::Credential { name, scopes, .. } if !scopes.contains(&Scope::PayoutsRead) => {
            Err(refuse(
                StatusCode::FORBIDDEN,
                "missing_scope",
                &format!(
                    "the credential `{name}` does not hold the `{}` scope. The workspace owner \
                     mints a credential with it in the console.",
                    Scope::PayoutsRead.token()
                ),
            ))
        }
        _ => Ok(()),
    }
}

/// Whether this caller may see a buyer's contact once it is exchanged.
pub(super) fn sees_contact(caller: &Caller) -> bool {
    match &caller.who {
        Who::Credential { scopes, .. } => scopes.contains(&Scope::PayoutsRead),
        Who::Person { role, .. } => role.can_write(),
    }
}

/// The `seller/{handle}` topics of the workspace's accounts — where their sales are published.
async fn seller_topics(
    conn: &mut sqlx::PgConnection,
    workspace_id: &str,
) -> Result<Vec<String>, Refusal> {
    let handles = ever_now_auth::workspace::account_handles(conn, workspace_id)
        .await
        .map_err(service_unavailable)?;
    Ok(handles
        .into_iter()
        .map(|handle| format!("seller/{handle}"))
        .collect())
}

const SALE_COLUMNS: &str =
    "o.id AS cursor, o.data, s.id, s.seller, s.buyer, b.handle AS buyer_handle,
        s.amount_minor, s.charged_minor, s.currency, s.start_at, s.end_at, s.status,
        s.release_state, s.contact_exchanged_at, s.capture_ref";

/// One sale as the read-back states it (FR-044).
///
/// `names_buyer` is whether this caller may be told who bought — [`sees_contact`] — and the
/// handle is shown only to such a caller, and only once the contact is exchanged (D86; spec 033),
/// exactly as `buyer_contact` is.
async fn sale_json(
    conn: &mut sqlx::PgConnection,
    row: &sqlx::postgres::PgRow,
    names_buyer: bool,
) -> Result<serde_json::Value, Refusal> {
    let data: serde_json::Value = row.try_get("data").map_err(service_unavailable)?;
    let amount: i64 = row.try_get("amount_minor").map_err(service_unavailable)?;
    let charged: Option<i64> = row.try_get("charged_minor").map_err(service_unavailable)?;
    let start: OffsetDateTime = row.try_get("start_at").map_err(service_unavailable)?;
    let end: OffsetDateTime = row.try_get("end_at").map_err(service_unavailable)?;
    let capture: Option<String> = row.try_get("capture_ref").map_err(service_unavailable)?;
    let exchanged: Option<OffsetDateTime> = row
        .try_get("contact_exchanged_at")
        .map_err(service_unavailable)?;
    let refunds = match capture.as_deref() {
        Some(capture) => refunds_of(conn, capture).await?,
        None => Vec::new(),
    };
    Ok(serde_json::json!({
        "slot_id": row.try_get::<String, _>("id").map_err(service_unavailable)?,
        "sale": data.get("sale").cloned().unwrap_or(serde_json::Value::Null),
        // The close of an auction round publishes the round; a buy-now publishes none.
        "sale_type": if data.get("auction").is_some_and(|round| !round.is_null()) {
            "auction"
        } else {
            "buy_now"
        },
        "seller_handle": row.try_get::<String, _>("seller").map_err(service_unavailable)?,
        "buyer": row.try_get::<String, _>("buyer").map_err(service_unavailable)?,
        // Named once the contact is exchanged and not before, as the seller's own console does,
        // and only to a caller who may see the contact (D86): the
        // handle is part of who the buyer is.
        "buyer_handle": if exchanged.is_some() && names_buyer {
            row.try_get::<Option<String>, _>("buyer_handle").map_err(service_unavailable)?
        } else {
            None
        },
        "slot": { "start": rfc3339(start), "end": rfc3339(end) },
        // The serial queue's start until operator slots ship (phase 4): the slot as sold.
        "scheduled_start": rfc3339(start),
        "amount_minor": amount,
        "buyer_fee_minor": charged.map(|charged| charged - amount),
        "charged_minor": charged,
        "currency": row.try_get::<String, _>("currency").map_err(service_unavailable)?,
        "escrow": data.get("escrow").cloned().unwrap_or(serde_json::Value::Bool(false)),
        "status": row.try_get::<String, _>("status").map_err(service_unavailable)?,
        "release_state": row.try_get::<String, _>("release_state").map_err(service_unavailable)?,
        "refunds": refunds,
        "contact_exchanged_at": exchanged.map(rfc3339),
    }))
}

/// The refunds committed against a sale's capture, from the ledger — never recomputed.
async fn refunds_of(
    conn: &mut sqlx::PgConnection,
    capture: &str,
) -> Result<Vec<serde_json::Value>, Refusal> {
    // Every money reference is `{plugin}:{caller's reference}` (plugin-host's `apply`), and the
    // auction books a refund as `{capture}:{key}`. A prefix compare, not LIKE: a capture derives
    // from a bidder's free-text key, which may itself carry LIKE's wildcards.
    let prefix = format!(
        "{}:{capture}:",
        ever_now_plugin_auction::MANIFEST.id.as_str()
    );
    let rows = sqlx::query(
        "SELECT e.occurred_at, p.amount_minor, p.currency
           FROM ledger_entry e
           JOIN ledger_posting p ON p.entry_id = e.id
          WHERE e.kind = 'money.refund_committed'
            AND left(e.reference, length($1)) = $1
            AND p.amount_minor < 0
          ORDER BY e.id",
    )
    .bind(&prefix)
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?;
    rows.iter()
        .map(|row| {
            let amount: i64 = row.try_get("amount_minor").map_err(service_unavailable)?;
            Ok(serde_json::json!({
                "amount_minor": -amount,
                "currency": row.try_get::<String, _>("currency").map_err(service_unavailable)?,
                "committed_at": rfc3339(row.try_get("occurred_at").map_err(service_unavailable)?),
            }))
        })
        .collect()
}

/// GET `/v1/seller-workspace/slots?since=` — the workspace's sales in commit order, a page at a
/// time (FR-044). The cursor is the sale's outbox id: the sale and its event commit together, so
/// a page boundary can never fall between a sale and the fact that announced it.
///
/// # Errors
/// As [`resolve`]; `403 missing_scope` for a credential without `payouts.read`.
pub async fn slots(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SinceQuery>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    require_money_read(&caller)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let limit = query.limit.unwrap_or(100).clamp(1, READBACK_MAX);
    // Scoped in the statement: a page that fetched every sale and filtered afterwards would move
    // its cursor over sales this workspace may not see.
    let topics = seller_topics(&mut conn, &caller.workspace.id).await?;
    let sql = format!(
        "SELECT {SALE_COLUMNS}
           FROM ever_now_outbox o
           JOIN p_auction.slot s
             ON s.capture_ref = o.data->>'sale' AND o.topic = 'seller/' || s.seller
           LEFT JOIN account b ON b.id = s.buyer
          WHERE o.event_type = $1 AND o.topic = ANY($2) AND o.id > $3
          ORDER BY o.id
          LIMIT $4"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(ever_now_plugin_auction::engine::SLOT_WON)
        .bind(&topics)
        .bind(query.since.unwrap_or_default())
        .bind(limit)
        .fetch_all(&mut *conn)
        .await
        .map_err(service_unavailable)?;
    let mut sales = Vec::with_capacity(rows.len());
    for row in &rows {
        sales.push(sale_json(&mut conn, row, sees_contact(&caller)).await?);
    }
    let next = match rows.last() {
        Some(row) => Some(
            row.try_get::<String, _>("cursor")
                .map_err(service_unavailable)?,
        ),
        None => None,
    };
    Ok(Json(serde_json::json!({
        "slots": sales,
        "next_since": next,
        "limit": limit,
    })))
}

/// GET `/v1/seller-workspace/slots/{id}` — one sale, with the buyer's contact once it is
/// exchanged (FR-044, D86).
///
/// # Errors
/// As [`slots`]; `404` for a sale that is not one of the workspace's accounts' — whether it exists
/// elsewhere or nowhere.
pub async fn slot(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(slot_id): Path<String>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    require_money_read(&caller)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let topics = seller_topics(&mut conn, &caller.workspace.id).await?;
    let sql = format!(
        "SELECT {SALE_COLUMNS}
           FROM p_auction.slot s
           JOIN ever_now_outbox o
             ON o.event_type = $1 AND o.data->>'sale' = s.capture_ref
            AND o.topic = 'seller/' || s.seller
           LEFT JOIN account b ON b.id = s.buyer
          WHERE s.id = $2 AND o.topic = ANY($3)
          LIMIT 1"
    );
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(ever_now_plugin_auction::engine::SLOT_WON)
        .bind(&slot_id)
        .bind(&topics)
        .fetch_optional(&mut *conn)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            refuse(
                StatusCode::NOT_FOUND,
                "slot_not_found",
                "no sale with that id among this workspace's accounts",
            )
        })?;
    let mut sale = sale_json(&mut conn, &row, sees_contact(&caller)).await?;
    let exchanged = sale["contact_exchanged_at"].is_string();
    let contact = if exchanged && sees_contact(&caller) {
        let buyer: String = row.try_get("buyer").map_err(service_unavailable)?;
        ever_now_auth::account_by_id(&mut conn, &buyer)
            .await
            .map_err(service_unavailable)?
            .map(|buyer| serde_json::json!({ "email": buyer.email, "handle": buyer.handle }))
    } else {
        None
    };
    sale["buyer_contact"] = contact.unwrap_or(serde_json::Value::Null);
    sale["pool"] = ever_now_plugin_auction::pool::for_workspace(&mut conn, &slot_id)
        .await
        .map_err(service_unavailable)?
        .unwrap_or(serde_json::Value::Null);
    Ok(Json(sale))
}

/// GET `/v1/seller-workspace/payouts?since=` — every transfer to the workspace's accounts' payees,
/// with its lines, in ledger order (FR-045). The amounts are the ledger's: the net is what the
/// `money.transferred` entry discharged from `seller:{handle}`, so the list reconciles to the
/// ledger to the cent by construction.
///
/// # Errors
/// As [`slots`]; `422` for a cursor that is not a number.
pub async fn payouts(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SinceQuery>,
) -> Result<Json<serde_json::Value>, Refusal> {
    let caller = resolve(&state, &headers).await?;
    require_money_read(&caller)?;
    let since = match query.since.as_deref().map(str::trim) {
        None | Some("") => 0,
        Some(raw) => raw.parse::<i64>().map_err(|_| {
            refuse(
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid_cursor",
                "since must be the next_since of a previous page",
            )
        })?,
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let limit = query.limit.unwrap_or(100).clamp(1, READBACK_MAX);
    let rows = sqlx::query(
        "SELECT e.id AS entry_id, e.occurred_at, e.reference, acc.id AS account_id, acc.handle,
                p.amount_minor AS net_minor, p.currency,
                s.id AS slot_id, s.capture_ref, s.amount_minor AS gross_minor,
                rc.state AS rail_state
           FROM account acc
           JOIN ledger_account la ON la.key = 'seller:' || acc.handle
           JOIN ledger_posting p ON p.account_id = la.id
           JOIN ledger_entry e ON e.id = p.entry_id
           LEFT JOIN p_auction.slot s
             ON s.seller = acc.handle AND s.transfer_key IS NOT NULL
            AND e.reference = $4 || ':' || s.capture_ref || ':' || s.transfer_key
           LEFT JOIN ever_now_rail_call rc ON rc.entry_id = e.id
          WHERE acc.workspace_id = $1 AND acc.handle IS NOT NULL
            AND e.kind = 'money.transferred' AND p.amount_minor > 0 AND e.id > $2
          ORDER BY e.id
          LIMIT $3",
    )
    .bind(&caller.workspace.id)
    .bind(since)
    .bind(limit)
    .bind(ever_now_plugin_auction::MANIFEST.id.as_str())
    .fetch_all(&mut *conn)
    .await
    .map_err(service_unavailable)?;
    let mut transfers = Vec::with_capacity(rows.len());
    for row in &rows {
        let account_id: String = row.try_get("account_id").map_err(service_unavailable)?;
        let net: i64 = row.try_get("net_minor").map_err(service_unavailable)?;
        let gross: Option<i64> = row.try_get("gross_minor").map_err(service_unavailable)?;
        let whole_sale: Option<String> = row.try_get("slot_id").map_err(service_unavailable)?;
        let lines = if let Some(slot_id) = whole_sale {
            vec![serde_json::json!({
                "slot_id": slot_id,
                "sale": row.try_get::<Option<String>, _>("capture_ref").map_err(service_unavailable)?,
                "gross_minor": gross,
                "seller_fee_minor": gross.map(|gross| gross - net),
                "net_minor": net,
            })]
        } else {
            let reference: String = row.try_get("reference").map_err(service_unavailable)?;
            used_hours_lines(&mut conn, &reference, net).await?
        };
        transfers.push(serde_json::json!({
            "id": row.try_get::<i64, _>("entry_id").map_err(service_unavailable)?.to_string(),
            "account_id": account_id,
            "seller_handle": row.try_get::<String, _>("handle").map_err(service_unavailable)?,
            // Where the account is routed NOW; the route at the time of an older transfer is the
            // rail's record, not this one.
            "payee_id": super::payees::account_payee_id(
                &mut conn,
                &state,
                &caller.workspace.platform_entity,
                &account_id,
            )
            .await?,
            "amount_minor": net,
            "currency": row.try_get::<String, _>("currency").map_err(service_unavailable)?,
            "booked_at": rfc3339(row.try_get("occurred_at").map_err(service_unavailable)?),
            // `pending` until the worker reached the rail; `succeeded` once the rail took it.
            "rail_state": row
                .try_get::<Option<String>, _>("rail_state")
                .map_err(service_unavailable)?
                .unwrap_or_else(|| "pending".to_owned()),
            "lines": lines,
        }));
    }
    let next = transfers
        .last()
        .and_then(|transfer| transfer["id"].as_str().map(str::to_owned));
    Ok(Json(serde_json::json!({
        "payouts": transfers,
        "next_since": next,
        "limit": limit,
    })))
}

/// The lines of a transfer no whole sale explains: the used hours it pays for, less what it kept back
/// for minutes a later report corrected (spec 039 FR-017). One line with no sale when it is neither.
async fn used_hours_lines(
    conn: &mut sqlx::PgConnection,
    reference: &str,
    net: i64,
) -> Result<Vec<serde_json::Value>, Refusal> {
    let unexplained = vec![serde_json::json!({ "slot_id": null, "net_minor": net })];
    let Some(key) = ever_now_plugin_auction::pool::transfer_key_in(reference) else {
        return Ok(unexplained);
    };
    let paid = ever_now_plugin_auction::pool::paid_by(conn, key)
        .await
        .map_err(service_unavailable)?;
    let Some(paid) = paid else {
        return Ok(unexplained);
    };
    let kept_back: i64 = paid.kept_back.iter().map(|kept| kept.amount_minor).sum();
    let used = net + kept_back;
    let mut lines = vec![serde_json::json!({
        "slot_id": paid.slot_id,
        "sale": paid.capture_ref,
        "report_id": paid.report_id,
        "minutes": paid.minutes,
        "gross_minor": paid.price_minor,
        "seller_fee_minor": paid.price_minor - used,
        "net_minor": used,
    })];
    lines.extend(paid.kept_back.iter().map(|kept| {
        serde_json::json!({
            "slot_id": kept.slot_id,
            "sale": kept.capture_ref,
            "report_id": kept.report_id,
            "net_minor": -kept.amount_minor,
        })
    }));
    Ok(lines)
}
