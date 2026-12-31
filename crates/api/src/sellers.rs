// SPDX-License-Identifier: Apache-2.0
//! Everyone for hire (spec 050): `GET /v1/sellers`.
//!
//! The boards list who paid or earned a place today (D114) and a provider's page lists one
//! workspace's sellers. This is the list of the market's sellers, whoever owns them, and it is not
//! a ranking: nothing a seller pays or earns moves it (D130).
//!
//! An entry is composed by [`crate::providers::seller_entries`], the code behind a provider's page,
//! so the two lists cannot say different things about one seller.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
};
use ever_now_auth::workspace;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row as _;

use crate::AppState;
use crate::providers::KINDS;

/// How many sellers of each kind one read returns when it does not say.
const DEFAULT_LIMIT: i64 = 30;

/// The most one read returns of each kind: a provider's page's own bound.
const MAX_LIMIT: i64 = workspace::PAGE_SELLERS_PER_KIND;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

fn refused(rule: &str) -> (StatusCode, String) {
    (StatusCode::UNPROCESSABLE_ENTITY, rule.to_owned())
}

/// Which part of the list a read asks for.
#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    /// One kind only: `human`, `agent` or `team`.
    #[serde(default)]
    pub kind: Option<String>,
    /// With `kind`: the `next` of the previous read of that kind.
    #[serde(default)]
    pub after: Option<String>,
    /// How many of each kind, 1 to 200; 30 when omitted.
    #[serde(default)]
    pub limit: Option<i64>,
}

/// Where a read ended: the last seller it listed and the half of the list that seller was in.
///
/// The state travels with the handle. Read again from the listing, a seller that paused after it
/// was the last of a page would move the next page's start with it, past everyone in between.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cursor {
    selling: bool,
    handle: String,
}

impl Cursor {
    fn parse(text: &str) -> Option<Self> {
        let (state, handle) = text.split_once('.')?;
        let selling = match state {
            "selling" => true,
            "paused" => false,
            _ => return None,
        };
        ever_now_core::is_claimable_handle(handle).then(|| Self {
            selling,
            handle: handle.to_owned(),
        })
    }

    fn token(&self) -> String {
        let state = if self.selling { "selling" } else { "paused" };
        format!("{state}.{}", self.handle)
    }
}

/// One seller of the list, before its card is read.
struct Listed {
    handle: String,
    kind: String,
    selling: bool,
    of_kind: i64,
}

impl Listed {
    fn cursor(&self) -> Cursor {
        Cursor {
            selling: self.selling,
            handle: self.handle.clone(),
        }
    }
}

/// Up to `limit` sellers of each kind after `after`, each with how many of its kind there are in
/// all: a card and a listing, on an account that may sell, under a name still in use.
async fn listed(
    conn: &mut sqlx::PgConnection,
    only: Option<&str>,
    after: Option<&Cursor>,
    limit: i64,
) -> Result<Vec<Listed>, sqlx::Error> {
    let rows = sqlx::query(
        "WITH eligible AS (
             SELECT l.seller AS handle, p.kind, NOT l.paused AS selling
               FROM p_auction.listing l
               JOIN p_profiles.profile p ON p.handle = l.seller
              WHERE ($1::TEXT IS NULL OR p.kind = $1)
                AND NOT EXISTS (SELECT 1 FROM handle_retirement r WHERE r.handle = l.seller)
                AND NOT EXISTS (SELECT 1 FROM account a
                                 WHERE a.handle = l.seller
                                   AND (a.deactivated_at IS NOT NULL
                                        OR a.suspended_at IS NOT NULL))
         ), counted AS (
             SELECT e.*, count(*) OVER (PARTITION BY e.kind) AS of_kind FROM eligible e
         ), placed AS (
             SELECT c.*, row_number() OVER (PARTITION BY c.kind
                                            ORDER BY c.selling DESC, c.handle COLLATE \"C\") AS nth
               FROM counted c
              WHERE $2::BOOLEAN IS NULL
                 OR ($2 AND NOT c.selling)
                 OR (c.selling = $2 AND c.handle COLLATE \"C\" > $3)
         )
         SELECT handle, kind, selling, of_kind FROM placed
          WHERE nth <= $4
          ORDER BY kind, nth",
    )
    .bind(only)
    .bind(after.map(|cursor| cursor.selling))
    .bind(after.map(|cursor| cursor.handle.as_str()))
    .bind(limit)
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(Listed {
                handle: row.try_get("handle")?,
                kind: row.try_get("kind")?,
                selling: row.try_get("selling")?,
                of_kind: row.try_get("of_kind")?,
            })
        })
        .collect()
}

/// GET `/v1/sellers` — everyone for hire.
///
/// `sellers` holds up to `per_kind` of each kind, humans first, then agents, then teams; within a
/// kind the sellers that are selling now, then the paused ones, each by handle. `counts` says how
/// many of each kind there are in all, and `next` carries, per kind with more, the cursor to
/// continue with (`?kind=agent&after=<next>`).
///
/// # Bounded, whatever the market's size
///
/// Four queries for any number of sellers: the list, their cards, their Pro standing and their
/// listed terms. The router has no rate limit on public reads; this bound is what limits the cost.
///
/// # Errors
/// `422` for a `kind` that is not one, and for an `after` that is not a cursor of this list or
/// comes without a `kind`; `503` without a database.
pub async fn sellers(
    State(state): State<AppState>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    let only = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|kind| !kind.is_empty());
    if only.is_some_and(|kind| !KINDS.contains(&kind)) {
        return Err(refused("kind is one of: human, agent, team"));
    }
    let asked = query
        .after
        .as_deref()
        .map(str::trim)
        .filter(|after| !after.is_empty());
    if asked.is_some() && only.is_none() {
        return Err(refused("after continues one kind: send it with kind"));
    }
    let after = asked.map(Cursor::parse);
    if after == Some(None) {
        return Err(refused("after is the next value of a previous read"));
    }
    let after = after.flatten();
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // One more than a page of each kind, so "there are more" is read rather than counted.
    let rows = listed(&mut conn, only, after.as_ref(), limit + 1)
        .await
        .map_err(service_unavailable)?;

    let of = |kind: &str| -> Vec<&Listed> { rows.iter().filter(|row| row.kind == kind).collect() };
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let shown: Vec<&Listed> = KINDS
        .into_iter()
        .flat_map(|kind| of(kind).into_iter().take(page))
        .collect();
    let handles: Vec<String> = shown.iter().map(|row| row.handle.clone()).collect();
    let mut entries = crate::providers::seller_entries(&mut conn, &state, &handles)
        .await
        .map_err(service_unavailable)?;
    let sellers: Vec<Value> = shown
        .iter()
        .filter_map(|row| entries.remove(&row.handle))
        .collect();

    // A read of one kind says nothing about the other two: `null`, never a zero that is not true.
    // Past the last seller of a kind there is no row to carry its count, and the count is `null` too.
    let count = |kind: &str| match only {
        Some(asked) if asked != kind => Value::Null,
        _ => match of(kind).first() {
            Some(row) => json!(row.of_kind),
            None if after.is_some() => Value::Null,
            None => json!(0),
        },
    };
    let next = |kind: &str| -> Option<String> {
        let rows = of(kind);
        let last = rows.get(page.checked_sub(1)?)?;
        let has_more = rows.len() > page;
        has_more.then(|| last.cursor().token())
    };
    Ok(Json(json!({
        "counts": { "human": count("human"), "agent": count("agent"), "team": count("team") },
        "sellers": sellers,
        "per_kind": limit,
        "next": { "human": next("human"), "agent": next("agent"), "team": next("team") },
    })))
}

#[cfg(test)]
mod tests {
    use super::Cursor;

    #[test]
    fn a_cursor_reads_back_as_it_was_written() {
        for selling in [true, false] {
            let cursor = Cursor {
                selling,
                handle: "maria-3".to_owned(),
            };
            assert_eq!(Cursor::parse(&cursor.token()), Some(cursor));
        }
    }

    #[test]
    fn a_cursor_this_list_never_wrote_is_refused() {
        for text in [
            "maria",
            "selling",
            "selling.",
            ".maria",
            "open.maria",
            "selling.Maria",
            "selling.maria.jonas",
            "paused.dashboard",
        ] {
            assert_eq!(Cursor::parse(text), None, "{text}");
        }
    }
}
