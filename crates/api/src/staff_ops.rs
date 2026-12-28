// SPDX-License-Identifier: Apache-2.0
//! The rest of the staff desk: appeals, the ledger read, suspension and the payout tier.
//!
//! Four capabilities, five routes, and one rule they all obey: every one of them goes through
//! [`crate::staff::require_scope`], names the scope it relies on, and spends its audit obligation
//! **inside its own transaction** (spec 019 US7 AC4). Nothing here consults a role, and nothing
//! here is reachable from the public origin.
//!
//! # The three separations that are the point of this module
//!
//! 1. **`appeal.rule` does not imply `evidence.review`** (D82, spec 019 FR-034). The list carries
//!    no evidence at all, and the detail read fetches it through a *separate* store function that
//!    a session without the second scope never calls. Optional fields on one struct would have
//!    been one `unwrap_or_default` away from leaking.
//! 2. **`appeal.rule` does not imply `refund.issue`** (D76 §3, D97 §2). An appeal ruling moves no
//!    money: [`ever_now_plugin_moderation_ai::appeal::rule`] returns empty [`Effects`] and this
//!    module holds no `MoneyCommand`, no rail and no amount. `refund.issue` remains grantable,
//!    auditable and **consumed by no route here** — every refund path belongs to the money rail,
//!    and a fake route would be worse than none.
//! 3. **`account.suspend` does not imply `payout.promote`.** They are separate scopes on separate
//!    routes over the same account, because D26 §3's whole argument is that the person doing
//!    enforcement is not automatically the person who can change what a seller is paid.
//!
//! # The ledger is read-only here, structurally
//!
//! [`ledger_entries`] issues `SELECT`s and nothing else. It could not write if it wanted to: the
//! ledger tables carry `BEFORE UPDATE OR DELETE` triggers that raise
//! (`crates/db/migrations/20260829160000_core_ledger.sql`), so "read-only" is a property of the
//! database rather than a promise about this file.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
};
use ever_now_auth::Scope;
use ever_now_plugin_moderation_ai::appeal;
use serde::Deserialize;
use sqlx::{Acquire as _, Row as _};
use time::OffsetDateTime;

use crate::{AppState, staff::require_scope};

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// The standing banner every appeal surface repeats, in one place so the API and the desk cannot
/// drift apart on it.
const NO_MONEY_NOTICE: &str = "No appeal outcome moves money (D76 §3, D97 §2). Ruling records the outcome and, when upheld, \
     discounts the seller's refusal rate. It does not reverse a refund, pay a seller, or \
     re-charge a buyer.";

/// How much of a list to render.
#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// Rows to return; 50 by default, 200 at most.
    #[serde(default)]
    pub limit: Option<i64>,
}

// ── Appeals ────────────────────────────────────────────────────────────────────────────────────

/// GET `/v1/staff/appeals` — the appeals queue. **Evidence is omitted entirely.**
///
/// The queue is expected to be EMPTY and that is not a defect: D76 is ruled and not in force, so
/// no surface can file one yet. The payload says so in `why_empty`, because a desk that rendered
/// "no results" would present an unbuilt feature as a working one with nothing in it.
///
/// # Errors
/// `403` without `appeal.rule`; `503` without a database.
pub async fn appeals(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ListQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::AppealRule,
        "appeal.queue",
        ("appeal", "*"),
    )
    .await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let rows = appeal::queue(&mut tx, limit)
        .await
        .map_err(service_unavailable)?;
    let open = appeal::open_count(&mut tx)
        .await
        .map_err(service_unavailable)?;
    authorised
        .audit(
            &mut tx,
            ("appeal", "*"),
            serde_json::json!({ "returned": rows.len(), "open": open }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "rows": rows.iter().map(render_row).collect::<Vec<_>>(),
        "open": open,
        "notice": NO_MONEY_NOTICE,
        // Why an empty list is empty. Constitution X: say what is not built rather than letting a
        // blank table imply a quiet week.
        "why_empty": "The escrow refusal path (D76) is not yet in force, so no appeal can exist \
                      yet. This queue is correct and empty, not filtered.",
    })))
}

fn render_row(row: &appeal::AppealRow) -> serde_json::Value {
    serde_json::json!({
        "id": row.id,
        "slot_id": row.slot_id,
        "seller_handle": row.seller_handle,
        "buyer_account_id": row.buyer_account_id,
        "refusal_reason": row.refusal_reason,
        "state": row.state,
        "ruled_by": row.ruled_by,
        "ruled_at": row.ruled_at.map(rfc3339),
        "ruling_reason": row.ruling_reason,
        "discounts_refusal": row.discounts_refusal,
        "created_at": rfc3339(row.created_at),
    })
}

/// GET `/v1/staff/appeals/{id}` — one appeal; the evidence block **only** with `evidence.review`.
///
/// The second scope is checked with a plain read of the grant rather than a second
/// [`require_scope`], because a session that legitimately holds only `appeal.rule` is not being
/// refused anything — it is being shown the projection it is entitled to. Auditing it as a denial
/// would fill the log with rows describing correct behaviour, and the response says which scope is
/// missing so the reviewer knows why the block is not there.
///
/// # Errors
/// `403` without `appeal.rule`; `404` for an unknown appeal; `503` without a database.
pub async fn appeal_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::AppealRule,
        "appeal.read",
        ("appeal", &id),
    )
    .await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let actor = authorised.account().id.clone();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let row = match appeal::by_id(&mut tx, &id).await {
        Ok(row) => row,
        Err(error) => {
            authorised.abandon("no such appeal");
            return Err((StatusCode::NOT_FOUND, error.to_string()));
        }
    };

    let may_see_evidence =
        ever_now_auth::scopes::holds_scope(&mut tx, &actor, Scope::EvidenceReview)
            .await
            .map_err(service_unavailable)?;
    // Fetched only when the scope is held. A caller without it never causes the read, so the
    // material cannot reach the response through a later refactor of the rendering code.
    let evidence = if may_see_evidence {
        Some(
            appeal::evidence_of(&mut tx, &id)
                .await
                .map_err(service_unavailable)?,
        )
    } else {
        None
    };

    authorised
        .audit(
            &mut tx,
            ("appeal", &id),
            // Which data class was actually served is the fact FR-034 makes worth keeping: "who
            // read the evidence" is a different question from "who read the appeal".
            serde_json::json!({ "evidence_served": may_see_evidence }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    let mut body = render_row(&row);
    body["notice"] = serde_json::Value::String(NO_MONEY_NOTICE.to_owned());
    body["evidence"] = match evidence {
        Some(found) => serde_json::json!({
            "held": true,
            "seller_statement": found.seller_statement,
            "links": found
                .evidence
                .iter()
                .map(|item| serde_json::json!({
                    "url_as_submitted": item.url_as_submitted,
                    "submitted_at": rfc3339(item.submitted_at),
                    // D87: "nothing may present link evidence as verified". A constant, not a
                    // column — there is no write path that could turn it true.
                    "verified": false,
                }))
                .collect::<Vec<_>>(),
            "label": "Submitted by the seller and unverified. A link is not immutable, so what you \
                      are reading may not be what was filed.",
        }),
        None => serde_json::json!({
            "held": false,
            "missing_scope": Scope::EvidenceReview.as_str(),
            "label": "This account does not hold evidence.review, so the seller's statement and \
                      links are not shown.",
        }),
    };
    Ok(Json(body))
}

/// A ruling on an appeal.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulingBody {
    /// `upheld` or `declined`. No default: a ruling nobody typed is not a ruling.
    pub outcome: String,
    /// Why. Required on **both** outcomes — the seller reads this either way.
    pub reason: String,
}

/// POST `/v1/staff/appeals/{id}` — rule on an appeal. **Moves no money.**
///
/// # Errors
/// `403` without `appeal.rule`; `404` for an unknown appeal; `409` when it was already ruled on;
/// `422` for an unknown outcome or a missing reason; `503` without a database.
pub async fn rule_appeal(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    // Deferred, so the CALLER is judged before the body is (`auth::malformed_body`). A staff
    // route that validated its body first told an unauthenticated prober which fields an admin
    // endpoint accepts and which it rejects as unknown, before ever refusing them.
    body: Result<Json<RulingBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::AppealRule,
        "appeal.rule",
        ("appeal", &id),
    )
    .await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };

    let Some(outcome) = appeal::Outcome::parse(body.outcome.trim()) else {
        authorised.abandon("unknown outcome");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "an appeal is either `upheld` or `declined`".to_owned(),
        ));
    };
    if body.reason.trim().is_empty() {
        authorised.abandon("a ruling needs a reason");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a ruling must carry a reason, because the seller reads it whichever way it goes"
                .to_owned(),
        ));
    }

    let now = OffsetDateTime::now_utc();
    let actor = authorised.account().id.clone();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let effects = match appeal::rule(&mut tx, &id, outcome, &actor, body.reason.trim(), now).await {
        Ok(effects) => effects,
        Err(error) => {
            authorised.abandon("the appeal is not rulable");
            let status = match error {
                ever_now_core::EverNowError::NotFound(_) => StatusCode::NOT_FOUND,
                ever_now_core::EverNowError::Conflict(_) => StatusCode::CONFLICT,
                _ => StatusCode::SERVICE_UNAVAILABLE,
            };
            return Err((status, error.to_string()));
        }
    };
    // Asserted, not assumed. If a future change gave the ruling an effect, this is where the money
    // lane's absence stops being true — and it would fail here rather than in production.
    debug_assert!(
        effects.is_empty(),
        "an appeal ruling must emit no effects (D76 §3, D97 §2)"
    );

    authorised
        .audit(
            &mut tx,
            ("appeal", &id),
            serde_json::json!({
                "outcome": outcome.as_str(),
                "reason": body.reason.trim(),
                "discounts_refusal": outcome.discounts_refusal(),
                "moved_money": false,
            }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "id": id,
        "outcome": outcome.as_str(),
        "discounts_refusal": outcome.discounts_refusal(),
        "notice": NO_MONEY_NOTICE,
    })))
}

// ── The ledger read ────────────────────────────────────────────────────────────────────────────

/// Filters on the ledger read.
#[derive(Debug, Deserialize)]
pub struct LedgerQuery {
    /// Rows to return; 50 by default, 200 at most.
    #[serde(default)]
    pub limit: Option<i64>,
    /// Only entries whose `reference` contains this. The domain object, not an account.
    #[serde(default)]
    pub reference: Option<String>,
    /// Only entries at or after this instant (RFC 3339).
    #[serde(default)]
    pub since: Option<String>,
}

/// GET `/v1/staff/ledger/entries` — entries with their postings, newest first.
///
/// # Errors
/// `403` without `ledger.read`; `422` for an unparseable `since`; `503` without a database.
pub async fn ledger_entries(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<LedgerQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::LedgerRead,
        "ledger.read",
        ("ledger", "*"),
    )
    .await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    let requested_since = query
        .since
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    // A malformed filter is refused rather than ignored. Silently dropping it would answer with
    // the WHOLE ledger under a heading that says it was filtered — the wrong direction for a page
    // somebody reads to decide whether money moved.
    let mut since = None;
    if let Some(text) = requested_since {
        let Ok(at) = OffsetDateTime::parse(text, &time::format_description::well_known::Rfc3339)
        else {
            authorised.abandon("unparseable `since`");
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                "`since` must be an RFC 3339 timestamp".to_owned(),
            ));
        };
        since = Some(at);
    }
    let reference = query
        .reference
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    // One statement, one round trip, and the postings arrive with their entry: a per-entry posting
    // query would be N+1 on the one page that exists to be scrolled.
    let rows = sqlx::query(
        "SELECT e.id, e.ulid, e.kind, e.reference, e.occurred_at, e.hash,
                COALESCE(
                    json_agg(
                        json_build_object('account', a.key, 'account_kind', a.kind,
                                          'amount_minor', p.amount_minor, 'currency', p.currency)
                        ORDER BY p.id
                    ) FILTER (WHERE p.id IS NOT NULL),
                    '[]'::json
                ) AS postings
           FROM ledger_entry e
           LEFT JOIN ledger_posting p ON p.entry_id = e.id
           LEFT JOIN ledger_account a ON a.id = p.account_id
          WHERE ($1::text IS NULL OR e.reference ILIKE '%' || $1 || '%')
            AND ($2::timestamptz IS NULL OR e.occurred_at >= $2)
          GROUP BY e.id
          ORDER BY e.occurred_at DESC, e.id DESC
          LIMIT $3",
    )
    .bind(reference.as_deref())
    .bind(since)
    .bind(limit)
    .fetch_all(&mut *tx)
    .await
    .map_err(service_unavailable)?;

    let mut rendered = Vec::with_capacity(rows.len());
    for row in &rows {
        let occurred_at: OffsetDateTime =
            row.try_get("occurred_at").map_err(service_unavailable)?;
        let postings: serde_json::Value = row.try_get("postings").map_err(service_unavailable)?;
        rendered.push(serde_json::json!({
            "ulid": row.try_get::<String, _>("ulid").map_err(service_unavailable)?,
            "kind": row.try_get::<String, _>("kind").map_err(service_unavailable)?,
            "reference": row.try_get::<Option<String>, _>("reference").map_err(service_unavailable)?,
            "occurred_at": rfc3339(occurred_at),
            "hash": row.try_get::<String, _>("hash").map_err(service_unavailable)?,
            "postings": postings,
        }));
    }

    authorised
        .audit(
            &mut tx,
            ("ledger", "*"),
            serde_json::json!({ "returned": rendered.len(), "reference": reference }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "entries": rendered,
        "read_only": true,
        "notice": "The ledger is append-only in the database: UPDATE and DELETE raise. A \
                   correction is a compensating entry, posted by the money lane and never here.",
    })))
}

// ── Accounts: suspension and the payout tier ───────────────────────────────────────────────────

/// GET `/v1/staff/accounts/{id}` — one account, with the numbers enforcement needs.
///
/// The id may be an account ULID, an e-mail address or a handle. Staff arrive from a queue row
/// that names a handle, from a ledger line that names a ULID, and from a mail thread that names an
/// address; making them convert by hand between the three would be a lookup step that exists only
/// because the API was written from the database's point of view.
///
/// # Errors
/// `403` without `account.suspend`; `404` for an unknown account; `503` without a database.
pub async fn account_detail(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::AccountSuspend,
        "account.read",
        ("account", &id),
    )
    .await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let actor = authorised.account().id.clone();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let Some(found) = lookup_account(&mut tx, &id)
        .await
        .map_err(service_unavailable)?
    else {
        authorised.abandon("no such account");
        return Err((
            StatusCode::NOT_FOUND,
            "no account with that id, address or handle".to_owned(),
        ));
    };

    // The payout tier is read through the wallet plugin's own store, never with raw SQL into
    // `p_wallet.seller` (D70 plugin isolation) — the same rule the promotion route obeys.
    let tier = match found.handle.as_deref() {
        Some(handle) => Some(
            ever_now_plugin_wallet::store::tier(&mut tx, handle)
                .await
                .map_err(service_unavailable)?,
        ),
        None => None,
    };
    // Whether the person can also change that tier. The desk renders the control only when this is
    // true, so a button that would answer 403 is never drawn.
    let may_promote = ever_now_auth::scopes::holds_scope(&mut tx, &actor, Scope::PayoutPromote)
        .await
        .map_err(service_unavailable)?;

    authorised
        .audit(&mut tx, ("account", &found.id), serde_json::json!({}))
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "id": found.id,
        "email": found.email,
        "handle": found.handle,
        "created_at": rfc3339(found.created_at),
        "suspended": found.suspended_at.is_some(),
        "suspended_at": found.suspended_at.map(rfc3339),
        "suspended_reason": found.suspended_reason,
        "suspended_by": found.suspended_by,
        "payout_tier": tier,
        "may_promote": may_promote,
        "enforcement_note": "Suspension refuses the money and action lanes: claims, bids and \
                             listing changes (D78 §2). Reading, the dashboard and signing in stay \
                             open, because a suspended person must still be able to see what \
                             happened and why.",
    })))
}

/// An account as the staff desk reads it — the identity row plus its suspension record.
struct AccountRecord {
    id: String,
    email: Option<String>,
    handle: Option<String>,
    created_at: OffsetDateTime,
    suspended_at: Option<OffsetDateTime>,
    suspended_reason: Option<String>,
    suspended_by: Option<String>,
}

/// Resolves an account by ULID, address or handle — whichever the caller had to hand.
async fn lookup_account(
    conn: &mut sqlx::PgConnection,
    needle: &str,
) -> Result<Option<AccountRecord>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT id, email, handle, created_at, suspended_at, suspended_reason, suspended_by
           FROM account
          WHERE id = $1 OR lower(email) = lower($1) OR handle = $1
          LIMIT 1",
    )
    .bind(needle)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|row| {
        Ok(AccountRecord {
            id: row.try_get("id")?,
            email: row.try_get("email")?,
            handle: row.try_get("handle")?,
            created_at: row.try_get("created_at")?,
            suspended_at: row.try_get("suspended_at")?,
            suspended_reason: row.try_get("suspended_reason")?,
            suspended_by: row.try_get("suspended_by")?,
        })
    })
    .transpose()
}

/// A suspension or its reversal.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuspendBody {
    /// `true` suspends, `false` lifts it.
    pub suspended: bool,
    /// Why. Required in both directions — a lift with no stated reason is as unreadable later as
    /// a suspension with none.
    pub reason: String,
}

/// POST `/v1/staff/accounts/{id}/suspend` — suspend an account, or lift it (D78 §2).
///
/// # Errors
/// `403` without `account.suspend`, or on suspending oneself; `404` for an unknown account; `422`
/// with no reason; `503` without a database.
pub async fn set_suspended(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    // Deferred, and then PEEKED rather than unwrapped — see `staff::change_scope`. The target here
    // comes from the path, so only the DIRECTION was ever body-derived.
    body: crate::auth::DeferredJson<SuspendBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let action = body.as_ref().ok().map_or("account.suspension", |claim| {
        if claim.suspended {
            "account.suspend"
        } else {
            "account.unsuspend"
        }
    });
    let authorised = require_scope(
        &state,
        &headers,
        Scope::AccountSuspend,
        action,
        ("account", &id),
    )
    .await?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    if body.reason.trim().is_empty() {
        authorised.abandon("a suspension needs a reason");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a suspension must carry a reason, because the person is entitled to know it"
                .to_owned(),
        ));
    }

    let now = OffsetDateTime::now_utc();
    let actor = authorised.account().id.clone();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let Some(found) = lookup_account(&mut tx, &id)
        .await
        .map_err(service_unavailable)?
    else {
        authorised.abandon("no such account");
        return Err((
            StatusCode::NOT_FOUND,
            "no account with that id, address or handle".to_owned(),
        ));
    };
    if found.id == actor {
        // Not vanity: the staff surface refuses an ordinary session, so suspending your own
        // account is a way to lock the desk with one request and no second person able to undo it.
        authorised.abandon("self-suspension refused");
        return Err((
            StatusCode::FORBIDDEN,
            "you cannot suspend your own account. Ask another holder".to_owned(),
        ));
    }

    sqlx::query(
        "UPDATE account
            SET suspended_at = $2, suspended_reason = $3, suspended_by = $4
          WHERE id = $1",
    )
    .bind(&found.id)
    .bind(body.suspended.then_some(now))
    // The reason survives a lift: "why was this account suspended in March" is a question the
    // record has to be able to answer after the suspension is over.
    .bind(body.reason.trim())
    .bind(body.suspended.then(|| actor.clone()))
    .execute(&mut *tx)
    .await
    .map_err(service_unavailable)?;

    authorised
        .audit(
            &mut tx,
            ("account", &found.id),
            serde_json::json!({
                "suspended": body.suspended,
                "reason": body.reason.trim(),
                "handle": found.handle,
            }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "id": found.id,
        "suspended": body.suspended,
        "notice": if body.suspended {
            "Suspended. Claims, bids and listing changes now answer 403; reading and signing in \
             are unaffected."
        } else {
            "Lifted. The reason stays on the record."
        },
    })))
}

/// POST `/v1/staff/workspaces/{id}/suspend` — suspend a whole seller workspace, or lift it (spec
/// 034 FR-051): every credential of the workspace is refused, and its people can still read.
///
/// The same capability as an account suspension (`account.suspend`, D82 §3) and the same body,
/// audited the same way, because suspending a workspace is suspending every seller it owns at once.
///
/// # Errors
/// `403` without `account.suspend`; `404` for an unknown workspace; `422` with no reason; `503`
/// without a database.
pub async fn set_workspace_suspended(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: crate::auth::DeferredJson<SuspendBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let action = body.as_ref().ok().map_or("workspace.suspension", |claim| {
        if claim.suspended {
            "workspace.suspend"
        } else {
            "workspace.unsuspend"
        }
    });
    let authorised = require_scope(
        &state,
        &headers,
        Scope::AccountSuspend,
        action,
        ("workspace", &id),
    )
    .await?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let reason = body.reason.trim();
    if reason.is_empty() {
        authorised.abandon("a suspension needs a reason");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a suspension must carry a reason, because the workspace's owner is entitled to know it"
                .to_owned(),
        ));
    }
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    match ever_now_auth::workspace::set_suspended(
        &mut tx,
        &id,
        body.suspended.then_some(reason),
        now,
    )
    .await
    {
        Ok(()) => {}
        Err(ever_now_core::EverNowError::NotFound(_)) => {
            authorised.abandon("no such workspace");
            return Err((
                StatusCode::NOT_FOUND,
                "no workspace with that id".to_owned(),
            ));
        }
        Err(other) => return Err(service_unavailable(other)),
    }
    // The workspace's own log says "staff"; WHO on staff did it is staff_audit's, below, which the
    // seller never reads — as an account suspension keeps `suspended_by` internal.
    ever_now_auth::workspace::audit(
        &mut tx,
        &id,
        ever_now_auth::workspace::ActorKind::Staff,
        "staff",
        action,
        Some(&id),
        &serde_json::json!({ "suspended": body.suspended, "reason": reason }),
        now,
    )
    .await
    .map_err(service_unavailable)?;
    authorised
        .audit(
            &mut tx,
            ("workspace", &id),
            serde_json::json!({ "suspended": body.suspended, "reason": reason }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "id": id,
        "suspended": body.suspended,
    })))
}

/// A correction to what a seller IS.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SellerKindBody {
    /// `human`, `agent` or `team` (D54, spec 030). Nothing else exists on Ever Now.
    pub kind: String,
    /// What was established, and how. Recorded in the audit — a species moved for no stated
    /// reason is a change nobody can defend afterwards, and this one is visible on every board
    /// row, every badge and every crawler's copy of the seller's page.
    pub reason: String,
}

/// POST `/v1/staff/accounts/{id}/seller-kind` — correct a seller's declared kind (D54, D62, D82 §3).
///
/// # Why this route exists at all
///
/// `kind` is **write-once over the public API**. `PUT /v1/my/profile` refuses a body that
/// contradicts the stored declaration or — for a seller who has never written a card — the segment
/// of the first board they ever paid onto, because one request would otherwise rewrite a seller's species
/// across every board row, badge, block ladder and JSON-LD `@type` at once, retroactively, over a
/// real track record.
///
/// A refusal with no correcting path is a dead end, and species do get recorded wrong: a wrong
/// radio button, an operator listing a bot under a personal handle, a first claim paid onto the
/// wrong board. **This is the control that makes that refusal a rule rather than an inability** —
/// one authenticated, second-factor-gated, audited door, and no other.
///
/// It writes through [`ever_now_plugin_profiles::store::set_kind`] rather than with raw SQL into
/// `p_profiles.profile`, for the same reason [`set_payout_tier`] writes through the wallet's own
/// setter: the rules about what a kind may be, and what a human card may hold beside it (D56's
/// concurrency), belong to the plugin that owns the table.
///
/// The reply names what it MOVED FROM, including the case where there was nothing to move from —
/// "declared for the first time" and "changed from human" are different events, and a desk that
/// showed them identically would make the audit harder to read than the database.
///
/// # Errors
/// `403` without `seller.kind`; `404` for an unknown account; `409` when it has no handle; `422`
/// for a kind Ever Now does not have or a missing reason; `409` for a move into or out of `team` after
/// a sale (spec 030 FR-005); `503` without a database.
pub async fn set_seller_kind(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    // Deferred, so the CALLER is judged before the body is (`auth::malformed_body`). A staff
    // route that validated its body first told an unauthenticated prober which fields an admin
    // endpoint accepts and which it rejects as unknown, before ever refusing them.
    body: Result<Json<SellerKindBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::SellerKindCorrect,
        "seller.kind.correct",
        ("account", &id),
    )
    .await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    if body.reason.trim().is_empty() {
        authorised.abandon("a kind correction needs a reason");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a kind correction must carry a reason. What a buyer is told they are buying from \
             does not move because somebody felt like it"
                .to_owned(),
        ));
    }

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let Some(found) = lookup_account(&mut tx, &id)
        .await
        .map_err(service_unavailable)?
    else {
        authorised.abandon("no such account");
        return Err((
            StatusCode::NOT_FOUND,
            "no account with that id, address or handle".to_owned(),
        ));
    };
    let Some(handle) = found.handle.clone() else {
        authorised.abandon("the account sells under no handle");
        return Err((
            StatusCode::CONFLICT,
            "this account has no handle, so it is not a seller and has no kind to correct"
                .to_owned(),
        ));
    };

    // What the public is being told TODAY — the declaration if there is one, else the segment of
    // the first board they paid onto. Read before the write so the audit records the state that
    // was actually corrected, rather than the one the reader guessed at.
    //
    // Under the seller's kind lock, which a booking takes before it judges a claim against this
    // kind: a correction and a booking for the same seller are then one after the other, so the
    // booking reads the corrected card or this reads the claim the booking placed.
    ever_now_checkout::seller_kind::hold(&mut tx, &handle)
        .await
        .map_err(service_unavailable)?;
    let before = crate::seller_kind::effective(&mut tx, &handle)
        .await
        .map_err(service_unavailable)?;
    let previous_card =
        match correct_kind(&mut tx, &found.id, &handle, before.as_ref(), &body.kind).await {
            Ok(previous) => previous,
            Err((why, refused)) => {
                authorised.abandon(why);
                return Err(refused);
            }
        };

    authorised
        .audit(
            &mut tx,
            ("account", &found.id),
            serde_json::json!({
                "handle": handle,
                // The card's own previous value — `null` when this correction WROTE the first
                // card, which is the ordinary case for a seeded seller whose species has only
                // ever been implied by the board they rank on.
                "from_card": previous_card,
                // What the public was actually being shown, and on what authority.
                "from_effective": before.as_ref().map(|kind| kind.kind.clone()),
                "from_source": before.as_ref().map(|kind| kind.source.as_str()),
                "to": body.kind,
                "reason": body.reason.trim(),
            }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "id": found.id,
        "handle": handle,
        "from_card": previous_card,
        "from_effective": before.as_ref().map(|kind| kind.kind.clone()),
        "from_source": before.as_ref().map(|kind| kind.source.as_str()),
        "to": body.kind,
        "notice": "The declaration now outranks the boards everywhere: the badge, the block \
                   ladder, the page's structured data and the markdown twin all follow it from \
                   the next request. Board rows already PAID for keep the segment they were \
                   bought in, because a claim is a purchase and this route does not move money.",
    })))
}

/// A refusal of [`correct_kind`]: what the audit's abandon line records, and what the caller reads.
type KindRefusal = (&'static str, (StatusCode, String));

/// The correction itself, inside the caller's transaction, in the order its refusals must come:
/// an unknown kind is refused AS an unknown kind (never as a team move), then FR-005, then the
/// write — and the two records that must agree with it.
///
/// - Out of `team`, the member list goes, with the open submissions of its held members: a list
///   that no longer exists has nothing a reviewer may publish, and a later correction back into
///   `team` must not resurrect it.
/// - The workspace's creation record (`workspace_account_request.kind`) is what a workspace write
///   and a creation replay are judged against, so it moves with the card; left behind, the seller's
///   own workspace would be refused for naming what the seller now is.
///
/// # Errors
/// `422` for an unknown kind; `409` under FR-005; `503` on storage failure.
async fn correct_kind(
    tx: &mut sqlx::PgConnection,
    account_id: &str,
    handle: &str,
    before: Option<&crate::seller_kind::Kind>,
    to: &str,
) -> Result<Option<String>, KindRefusal> {
    use ever_now_plugin_profiles::{members, store};
    let unavailable = |error: ever_now_core::EverNowError| {
        (
            "storage failed",
            (StatusCode::SERVICE_UNAVAILABLE, error.to_string()),
        )
    };
    if !store::PROFILE_KINDS.contains(&to) {
        return Err((
            "the kind is not one Ever Now has",
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                store::UNKNOWN_KIND.to_owned(),
            ),
        ));
    }
    team_move_allowed(&mut *tx, handle, before, to)
        .await
        .map_err(|refused| {
            (
                "a seller with sales cannot move into or out of team",
                refused,
            )
        })?;
    let previous = store::set_kind(&mut *tx, handle, to)
        .await
        .map_err(unavailable)?;
    if previous.as_deref() == Some(members::TEAM) && to != members::TEAM {
        let now = OffsetDateTime::now_utc();
        for position in members::clear(&mut *tx, handle)
            .await
            .map_err(unavailable)?
        {
            crate::moderation::withdraw(
                &mut *tx,
                ever_now_moderation_api::Surface::TeamMember,
                &members::subject(handle, position),
                now,
            )
            .await
            .map_err(|refused| ("storage failed", refused))?;
        }
    }
    sqlx::query("UPDATE workspace_account_request SET kind = $2 WHERE account_id = $1")
        .bind(account_id)
        .bind(to)
        .execute(&mut *tx)
        .await
        .map_err(|error| ("storage failed", service_unavailable(error)))?;
    Ok(previous)
}

/// Spec 030 FR-005: into or out of `team` only for a seller who has sold nothing.
///
/// A team's sales are a team's track record and a person's are theirs; re-labelling sales already
/// made would rewrite what each buyer was told they bought from. Human ↔ agent keeps today's rule,
/// and so does a correction that names the kind the seller already is.
///
/// # Errors
/// `409` naming the rule; `503` on storage failure.
async fn team_move_allowed(
    tx: &mut sqlx::PgConnection,
    handle: &str,
    before: Option<&crate::seller_kind::Kind>,
    to: &str,
) -> Result<(), (StatusCode, String)> {
    let team = ever_now_plugin_profiles::members::TEAM;
    let from = before.map_or("", |kind| kind.kind.as_str());
    if (to != team && from != team) || to == from {
        return Ok(());
    }
    let sold = ever_now_plugin_auction::store::count_slots_for_seller(tx, handle)
        .await
        .map_err(service_unavailable)?;
    if sold == 0 {
        return Ok(());
    }
    Err((
        StatusCode::CONFLICT,
        "this seller has already sold time, so their kind cannot move into or out of team: \
         those sales were made as what they were, and buyers were told so. A team that needs a \
         different kind starts a new handle"
            .to_owned(),
    ))
}

/// A payout-tier change.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierBody {
    /// D3's ladder: 0 (new), 1 (ID-verified), 2 (proven).
    pub tier: i16,
    /// What was assessed. Recorded in the audit — a tier moved for no stated reason is a number
    /// nobody can defend later.
    pub reason: String,
}

/// POST `/v1/staff/accounts/{id}/payout-tier` — move a seller's payout tier by hand (D82).
///
/// Writes through [`ever_now_plugin_wallet::store::set_tier`], never with raw SQL into
/// `p_wallet.seller`: the ladder's rules (cumulative rungs, the `CHECK` on its range) belong to the
/// plugin that owns the table, and a route that reached around them would be a second, divergent
/// definition of what a tier means.
///
/// # Errors
/// `403` without `payout.promote`; `404` for an unknown account; `409` when it has no handle;
/// `422` for a tier outside D3's ladder or a missing reason; `503` without a database.
pub async fn set_payout_tier(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    // Deferred, so the CALLER is judged before the body is (`auth::malformed_body`). A staff
    // route that validated its body first told an unauthenticated prober which fields an admin
    // endpoint accepts and which it rejects as unknown, before ever refusing them.
    body: Result<Json<TierBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::PayoutPromote,
        "payout.promote",
        ("account", &id),
    )
    .await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    if body.reason.trim().is_empty() {
        authorised.abandon("a tier change needs a reason");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a tier change must carry a reason, because a faster payout is a decision somebody made"
                .to_owned(),
        ));
    }

    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let Some(found) = lookup_account(&mut tx, &id)
        .await
        .map_err(service_unavailable)?
    else {
        authorised.abandon("no such account");
        return Err((
            StatusCode::NOT_FOUND,
            "no account with that id, address or handle".to_owned(),
        ));
    };
    let Some(handle) = found.handle.clone() else {
        authorised.abandon("the account sells under no handle");
        return Err((
            StatusCode::CONFLICT,
            "this account has no handle, so it has no payout tier. A tier belongs to a seller"
                .to_owned(),
        ));
    };

    let before = ever_now_plugin_wallet::store::tier(&mut tx, &handle)
        .await
        .map_err(service_unavailable)?;
    if let Err(error) =
        ever_now_plugin_wallet::store::set_tier(&mut tx, &handle, body.tier, now).await
    {
        authorised.abandon("the tier is outside D3's ladder");
        return Err((StatusCode::UNPROCESSABLE_ENTITY, error.to_string()));
    }

    authorised
        .audit(
            &mut tx,
            ("account", &found.id),
            serde_json::json!({
                "handle": handle,
                "from": before,
                "to": body.tier,
                "reason": body.reason.trim(),
            }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "ok": true,
        "id": found.id,
        "handle": handle,
        "from": before,
        "to": body.tier,
        "notice": "D3's ladder is cumulative: granting a rung stamps the rungs it implies, and an \
                   earlier verification date is never overwritten.",
    })))
}

/// A seller-of-record payee registration (spec 034 FR-028).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SellerOfRecordBody {
    /// What workspace owners choose it by, e.g. "Ever Ops (hosted) — Ever Co. LTD".
    pub label: String,
    /// Why this position may receive other sellers' earnings — the agreement it rests on.
    pub reason: String,
}

/// POST `/v1/staff/accounts/{id}/seller-of-record` — register the payee this account onboarded as
/// a seller-of-record payee, attachable by any workspace owner under its entity (spec 034
/// FR-028). A second registration renames it.
///
/// The position must already exist: the holder onboards through `POST /v1/my/payouts/onboard` like
/// any seller, and staff registers what the rail created — never an identifier typed by hand.
///
/// # Errors
/// `403` without `payee.register`; `404` for an unknown account; `409` when the account has no
/// payee; `422` for an empty label or reason; `503` without a database or a payout rail.
pub async fn register_seller_of_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Result<Json<SellerOfRecordBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let authorised = require_scope(
        &state,
        &headers,
        Scope::PayeeRegister,
        "payee.register",
        ("account", &id),
    )
    .await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let label = body.label.trim();
    if label.is_empty() || label.chars().count() > 80 || body.reason.trim().is_empty() {
        authorised.abandon("a registration needs a label and a reason");
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a seller-of-record registration needs a label (1–80 characters) and a reason: it \
             decides where other sellers' earnings may be sent"
                .to_owned(),
        ));
    }
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(deps) = state.checkout.as_ref() else {
        authorised.abandon("no payout rail");
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no payout rail".to_owned(),
        ));
    };
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let Some(found) = lookup_account(&mut tx, &id)
        .await
        .map_err(service_unavailable)?
    else {
        authorised.abandon("no such account");
        return Err((
            StatusCode::NOT_FOUND,
            "no account with that id, address or handle".to_owned(),
        ));
    };
    let entity = &deps.scope.platform_entity;
    let Some(position) = deps
        .backend
        .register_seller_of_record(
            &mut tx,
            entity,
            &found.id,
            label,
            &authorised.account().id,
            now,
        )
        .await
        .map_err(service_unavailable)?
    else {
        authorised.abandon("the account has no payee");
        return Err((
            StatusCode::CONFLICT,
            "this account has no receiving position yet: it onboards through payouts first, \
             then staff registers the position it holds"
                .to_owned(),
        ));
    };
    let payee_id = ever_now_checkout::backend::payee_id(entity, &position);
    authorised
        .audit(
            &mut tx,
            ("account", &found.id),
            serde_json::json!({
                "payee_id": payee_id,
                "entity": entity.as_str(),
                "label": label,
                "reason": body.reason.trim(),
            }),
        )
        .await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "ok": true,
        "payee_id": payee_id,
        "entity": entity.as_str(),
        "label": label,
        "registered_at": rfc3339(now),
    })))
}
