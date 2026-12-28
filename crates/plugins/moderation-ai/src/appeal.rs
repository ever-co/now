// SPDX-License-Identifier: Apache-2.0
//! The appeal record: filing, staff read, ruling (D76, D78 §3, D87, D97 §2).
//!
//! # The writer for a seller's appeal
//!
//! D76 is ruled and **not in force** — the escrow-refusal flow it depends on is not built — so the
//! seller-facing filing surface does not exist. [`file`] is the writer that surface will call; it
//! is exercised by the tests that prove the staff read and the ruling work, and it is deliberately
//! not wired to any route. The queue is correct and empty, and the admin desk says so
//! in those words instead of rendering "no results".
//!
//! # Two invariants that are structural here, not remembered
//!
//! 1. **No outcome moves money** (D76 §3, D97 §2). [`rule`] returns [`Effects::none()`] and takes
//!    no money argument of any kind. There is nowhere in this module to record a payment, because
//!    the table has no column for one.
//! 2. **Evidence is an unverified assertion** (D87). [`Evidence`] carries the URL exactly as the
//!    seller typed it and the moment they typed it. There is no `verified` field to set: the API
//!    renders the constant `false`, so no future write can flip it.

use ever_now_core::{EverNowError, Result};
use ever_now_plugin_api::Effects;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use ulid::Ulid;

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// One link a seller submitted, recorded as submitted (D87).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The URL **exactly as typed**. Never normalised, never followed, never checked.
    pub url_as_submitted: String,
    /// When it was submitted — the other half of D87's "record the submission, not just the link".
    pub submitted_at: OffsetDateTime,
}

/// An appeal as filed. Written by the escrow lane when D76 lands; read here.
#[derive(Debug, Clone)]
pub struct NewAppeal {
    /// The slot whose money was refused.
    pub slot_id: String,
    /// Who sold the time.
    pub seller_handle: String,
    /// Who refused.
    pub buyer_account_id: String,
    /// The buyer's stated reason, as the escrow lane recorded it.
    pub refusal_reason: String,
    /// The seller's case. **Evidence** — gated by `evidence.review`, never by `appeal.rule`.
    pub seller_statement: String,
    /// The seller's links. **Evidence**, same gate.
    pub evidence: Vec<Evidence>,
}

/// One row of the appeals queue — the projection `appeal.rule` alone may see.
///
/// It carries **no** `seller_statement` and **no** `evidence`, and that omission is the design:
/// spec 019 FR-034 and D82 separate the two data classes, so the list view cannot leak by
/// accident. The detail read ([`by_id`]) is where the evidence block appears, and only for a
/// session that also holds `evidence.review`.
#[derive(Debug, Clone)]
pub struct AppealRow {
    /// The appeal.
    pub id: String,
    /// Which slot.
    pub slot_id: String,
    /// Which seller.
    pub seller_handle: String,
    /// Which buyer.
    pub buyer_account_id: String,
    /// The buyer's refusal reason.
    pub refusal_reason: String,
    /// `open`, `upheld` or `declined`.
    pub state: String,
    /// Who ruled, if anyone has.
    pub ruled_by: Option<String>,
    /// When.
    pub ruled_at: Option<OffsetDateTime>,
    /// Why.
    pub ruling_reason: Option<String>,
    /// D97 §2: whether the ruling discounts the seller's refusal rate.
    pub discounts_refusal: bool,
    /// When it was filed.
    pub created_at: OffsetDateTime,
}

/// The evidence half, read **separately** and only for a holder of `evidence.review`.
///
/// A separate function rather than optional fields on [`AppealRow`], because a struct with
/// `Option` fields is one careless `unwrap_or_default` away from being rendered to somebody who
/// does not hold the scope. A caller that must not see evidence never calls this.
#[derive(Debug, Clone)]
pub struct AppealEvidence {
    /// The seller's free text.
    pub seller_statement: String,
    /// The links, as submitted.
    pub evidence: Vec<Evidence>,
}

fn read_row(row: &sqlx::postgres::PgRow) -> Result<AppealRow> {
    Ok(AppealRow {
        id: row.try_get("id").map_err(upstream)?,
        slot_id: row.try_get("slot_id").map_err(upstream)?,
        seller_handle: row.try_get("seller_handle").map_err(upstream)?,
        buyer_account_id: row.try_get("buyer_account_id").map_err(upstream)?,
        refusal_reason: row.try_get("refusal_reason").map_err(upstream)?,
        state: row.try_get("state").map_err(upstream)?,
        ruled_by: row.try_get("ruled_by").map_err(upstream)?,
        ruled_at: row.try_get("ruled_at").map_err(upstream)?,
        ruling_reason: row.try_get("ruling_reason").map_err(upstream)?,
        discounts_refusal: row.try_get("discounts_refusal").map_err(upstream)?,
        created_at: row.try_get("created_at").map_err(upstream)?,
    })
}

// The `appeal.rule` projection is spelled out in full in each of the two queries below rather
// than shared through a `const`: sqlx refuses a non-literal SQL string (`SqlSafeStr`), and
// bypassing that check to save one duplicated column list would be trading a real guard for a
// cosmetic one. The duplication is not load-bearing — `read_row` reads every column by NAME, so
// a query that dropped one fails loudly on the first row instead of silently narrowing the
// projection, and both paths are covered by `crates/api/tests/staff_ops.rs`.
//
// 🛑 Neither query may name `seller_statement` or `evidence`. Those are the `evidence.review`
// data class (D82, spec 019 FR-034) and are read only by `evidence_of`.

/// Files an appeal. **The escrow-refusal flow's writer**; no route calls it yet.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn file(
    conn: &mut PgConnection,
    appeal: &NewAppeal,
    now: OffsetDateTime,
) -> Result<String> {
    let id = Ulid::new().to_string();
    let evidence = serde_json::Value::Array(
        appeal
            .evidence
            .iter()
            .map(|item| {
                serde_json::json!({
                    "url_as_submitted": item.url_as_submitted,
                    "submitted_at": item
                        .submitted_at
                        .format(&time::format_description::well_known::Rfc3339)
                        .unwrap_or_default(),
                })
            })
            .collect(),
    );
    sqlx::query(
        "INSERT INTO p_moderation.appeal
             (id, slot_id, seller_handle, buyer_account_id, refusal_reason, seller_statement,
              evidence, state, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'open', $8)",
    )
    .bind(&id)
    .bind(&appeal.slot_id)
    .bind(&appeal.seller_handle)
    .bind(&appeal.buyer_account_id)
    .bind(&appeal.refusal_reason)
    .bind(&appeal.seller_statement)
    .bind(evidence)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(id)
}

/// The queue: open appeals oldest-first, then the ruled ones. Never any evidence.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn queue(conn: &mut PgConnection, limit: i64) -> Result<Vec<AppealRow>> {
    let rows = sqlx::query(
        "SELECT id, slot_id, seller_handle, buyer_account_id, refusal_reason, state,
                ruled_by, ruled_at, ruling_reason, discounts_refusal, created_at
           FROM p_moderation.appeal
          ORDER BY (state <> 'open'), created_at, id
          LIMIT $1",
    )
    .bind(limit)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter().map(read_row).collect()
}

/// How many appeals are open.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn open_count(conn: &mut PgConnection) -> Result<i64> {
    let row = sqlx::query("SELECT count(*) AS n FROM p_moderation.appeal WHERE state = 'open'")
        .fetch_one(&mut *conn)
        .await
        .map_err(upstream)?;
    row.try_get("n").map_err(upstream)
}

/// One appeal, without its evidence.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown id; [`EverNowError::Upstream`] on storage failure.
pub async fn by_id(conn: &mut PgConnection, id: &str) -> Result<AppealRow> {
    let row = sqlx::query(
        "SELECT id, slot_id, seller_handle, buyer_account_id, refusal_reason, state,
                ruled_by, ruled_at, ruling_reason, discounts_refusal, created_at
           FROM p_moderation.appeal
          WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?
    .ok_or_else(|| EverNowError::not_found("no such appeal"))?;
    read_row(&row)
}

/// The evidence half. **Call this only behind `evidence.review`** (D82, spec 019 FR-034).
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown id; [`EverNowError::Upstream`] on storage failure.
pub async fn evidence_of(conn: &mut PgConnection, id: &str) -> Result<AppealEvidence> {
    let row =
        sqlx::query("SELECT seller_statement, evidence FROM p_moderation.appeal WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await
            .map_err(upstream)?
            .ok_or_else(|| EverNowError::not_found("no such appeal"))?;
    let raw: serde_json::Value = row.try_get("evidence").map_err(upstream)?;
    let evidence = raw
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let url = item.get("url_as_submitted")?.as_str()?.to_owned();
                    let at = item
                        .get("submitted_at")
                        .and_then(serde_json::Value::as_str)
                        .and_then(|text| {
                            OffsetDateTime::parse(
                                text,
                                &time::format_description::well_known::Rfc3339,
                            )
                            .ok()
                        })?;
                    Some(Evidence {
                        url_as_submitted: url,
                        submitted_at: at,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(AppealEvidence {
        seller_statement: row.try_get("seller_statement").map_err(upstream)?,
        evidence,
    })
}

/// The outcome a holder of `appeal.rule` may record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The refusal was wrong. The seller's refusal rate is discounted (D97 §2) — and **nothing
    /// else happens**: no refund is reversed, no seller is paid, no buyer is re-charged.
    Upheld,
    /// The refusal stands.
    Declined,
}

impl Outcome {
    /// The stored state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Upheld => "upheld",
            Self::Declined => "declined",
        }
    }

    /// Parses the wire value. No fallback: an unknown outcome is refused, not guessed.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "upheld" => Some(Self::Upheld),
            "declined" => Some(Self::Declined),
            _ => None,
        }
    }

    /// D97 §2: an upheld appeal discounts the seller's refusal rate; a declined one does not.
    #[must_use]
    pub const fn discounts_refusal(self) -> bool {
        matches!(self, Self::Upheld)
    }
}

/// Rules on an open appeal, under a lock, and **moves no money**.
///
/// The signature is the guarantee: it takes an [`Outcome`], an actor and a reason, and returns
/// [`Effects`] that are always empty. There is no `MoneyCommand` here, no rail and no amount —
/// D76 §3 and D97 §2 both hold that neither outcome moves money, and the way to keep a rule like
/// that is to make the code which would break it impossible to write rather than merely wrong.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown id; [`EverNowError::Conflict`] when it has already been
/// ruled on; [`EverNowError::Upstream`] on storage failure.
pub async fn rule(
    conn: &mut PgConnection,
    id: &str,
    outcome: Outcome,
    actor_id: &str,
    reason: &str,
    now: OffsetDateTime,
) -> Result<Effects> {
    // `FOR UPDATE` on the row, so two reviewers ruling at once produce one ruling and one
    // conflict rather than a last-writer-wins overwrite of somebody else's decision.
    let existing = sqlx::query("SELECT state FROM p_moderation.appeal WHERE id = $1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?
        .ok_or_else(|| EverNowError::not_found("no such appeal"))?;
    let state: String = existing.try_get("state").map_err(upstream)?;
    if state != "open" {
        return Err(EverNowError::conflict(format!(
            "this appeal was already {state}"
        )));
    }
    sqlx::query(
        "UPDATE p_moderation.appeal
            SET state = $2, ruled_by = $3, ruled_at = $4, ruling_reason = $5,
                discounts_refusal = $6
          WHERE id = $1 AND state = 'open'",
    )
    .bind(id)
    .bind(outcome.as_str())
    .bind(actor_id)
    .bind(now)
    .bind(reason)
    .bind(outcome.discounts_refusal())
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    // The whole point, stated in code: an appeal ruling emits nothing. Not an event a money
    // consumer could subscribe to, not a job. If D96's demotion arithmetic wants this fact it
    // reads `discounts_refusal` from the row, at the time it computes a rate.
    Ok(Effects::none())
}
