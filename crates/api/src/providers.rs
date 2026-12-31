// SPDX-License-Identifier: Apache-2.0
//! A provider's public page (spec 046): `GET /v1/providers/{handle}`.
//!
//! A provider is a seller workspace that chose to be public: it holds a page handle in the one
//! handle space and a screened name (`ever_now_auth::workspace::ProviderPage`). Its page lists the
//! sellers it owns, each as its own profile already states it — the name, the tagline, the badges,
//! the picture and what an hour costs — with the address of that profile.
//!
//! # Composed, never restated
//!
//! Like a board row, a seller's entry is composed here from its owners' reads: the card from the
//! profiles plugin's published bulk read (so a held name, tagline or link is on this page exactly
//! when it is on the profile: never), the badges through [`crate::operated::badges`], Pro through
//! [`crate::fees::pro_sellers`], the listing from the auction plugin. Nothing on this page can say
//! something about a seller that the seller's own profile does not.
//!
//! # What is public about a workspace, and what stays private
//!
//! The handle, the name, and which public sellers it owns. Not its id, its owner, its members, its
//! credentials or its payees — none is selected here. A seller its workspace deactivated or staff
//! suspended is not listed, and a suspended workspace has no page at all: both answer as absence.

use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use ever_now_auth::workspace::{self, ProviderPage};
use ever_now_core::{Currency, Money};
use ever_now_plugin_auction::fixed::ListingMode;
use ever_now_plugin_auction::store::ListedTerms;
use ever_now_plugin_profiles::store::ProfileRow;
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;

use crate::AppState;

/// The `subject_kind` a provider page's NAME is screened under: the display-name surface, with the
/// page's handle as its subject. Written by the roster import, read by the staff approval, which
/// routes it to the workspace instead of to a card.
pub const PAGE_NAME_SUBJECT: &str = "provider.page_name";

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

fn not_found() -> (StatusCode, String) {
    (StatusCode::NOT_FOUND, "no provider".to_owned())
}

/// A provider as another projection names it: the seller's profile says who lists it, and links
/// the page. The same three keys wherever a provider is named.
fn named(page: &ProviderPage) -> Option<Value> {
    page.name.as_ref().map(|name| {
        json!({
            "handle": page.handle,
            "name": name,
            "href": ever_now_core::profile_path(&page.handle),
        })
    })
}

/// Adds `provider` to a seller's public projection: the public page of the workspace that owns
/// the seller, or `null` — for a personal seller, and for a workspace with no published page. The
/// key is always present, so a reader can tell "no provider" from "a field this build does not
/// send".
///
/// # Errors
/// [`ever_now_core::EverNowError`] on storage failure.
pub(crate) async fn attach(
    conn: &mut sqlx::PgConnection,
    value: &mut Value,
    seller: &str,
) -> ever_now_core::Result<()> {
    let page = workspace::provider_of_seller(conn, seller).await?;
    value["provider"] = json!(page.as_ref().and_then(named));
    Ok(())
}

/// What a seller sells, as the page states it beside the name: the listing's mode and price, and
/// whether it is paused. `null` for a seller that lists nothing.
///
/// Imported from the listing row, never recomputed (spec 018 FR-043), and the key names are the
/// profile's own `offer` keys with the two a fixed price adds.
fn offer(terms: Option<&ListedTerms>) -> Value {
    let Some(terms) = terms else {
        return Value::Null;
    };
    let mut offer = json!({
        "mode": terms.mode,
        // The hourly list price of a fixed-price listing. For an auction, whose price is the floor
        // of one block, it is the standard price the seller states beside it, or `null` (spec 049).
        "list_price_minor": terms.list_price_minor,
        "floor_minor": terms.floor_minor,
        "block_nanos": terms.block_nanos.to_string(),
        "currency": terms.currency,
        "paused": terms.paused,
    });
    if let Some(standard) = standard_price_minor(terms) {
        offer["standard_price_minor"] = json!(standard);
    }
    offer
}

/// An auction's standard price for the listing's own block, which is what its floor is for (spec
/// 049). `None` for a fixed price, for an auction that states none, and for a currency or a sum this
/// build cannot price.
fn standard_price_minor(terms: &ListedTerms) -> Option<i64> {
    if terms.mode != ListingMode::Auction.token() {
        return None;
    }
    let currency = Currency::from_code(&terms.currency).ok()?;
    let hourly = Money::from_minor(terms.list_price_minor?, currency);
    let block = time::Duration::nanoseconds(terms.block_nanos);
    let price = ever_now_plugin_auction::fixed::offer_price(hourly, block, 0).ok()?;
    Some(price.minor())
}

fn seller_entry(card: &ProfileRow, pro: bool, offer: &Value) -> Value {
    json!({
        "handle": card.handle,
        "display_name": card.display_name,
        "tagline": card.tagline,
        "kind": card.kind,
        "badges": crate::operated::badges(&card.kind, card.badges, pro),
        "avatar_url": card.avatar_key.as_ref().map(|_| {
            format!("/v1/avatars/{}?v={}", card.handle, card.version)
        }),
        "offer": offer,
        "href": ever_now_core::profile_path(&card.handle),
    })
}

/// A list's entry for each of `handles` that has a published card, by handle. Three reads however
/// many there are: the cards, their Pro standing and their listed terms.
///
/// # Errors
/// [`ever_now_core::EverNowError`] on storage failure.
pub(crate) async fn seller_entries(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    handles: &[String],
) -> ever_now_core::Result<HashMap<String, Value>> {
    // The published bulk read: a held field is not on a card it returns.
    let cards = ever_now_plugin_profiles::store::profiles(&mut *conn, handles).await?;
    let pro: HashSet<String> =
        crate::fees::pro_sellers(&mut *conn, state, handles, OffsetDateTime::now_utc()).await?;
    let terms: HashMap<String, ListedTerms> =
        ever_now_plugin_auction::store::listed_terms(&mut *conn, handles)
            .await?
            .into_iter()
            .map(|terms| (terms.seller.clone(), terms))
            .collect();
    Ok(cards
        .into_iter()
        .map(|(card, _)| {
            let offer = offer(terms.get(&card.handle));
            let entry = seller_entry(&card, pro.contains(&card.handle), &offer);
            (card.handle, entry)
        })
        .collect())
}

/// The three kinds a page groups its sellers by, in the order every surface names them.
pub(crate) const KINDS: [&str; 3] = ["human", "agent", "team"];

/// Which part of a provider's page a read asks for.
#[derive(Debug, Default, Deserialize)]
pub struct PageQuery {
    /// One kind only: `human`, `agent` or `team`. With `after`, the next sellers of that kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// The handle the previous read of that kind ended on (its `next`).
    #[serde(default)]
    pub after: Option<String>,
}

/// GET `/v1/providers/{handle}` — a provider's page: its name and the sellers it lists.
///
/// `sellers` are in the order the provider created them, each with its `kind`; a page groups them
/// (people, agents, teams) and `counts` says how many of each there are in all. A seller with no
/// published card is not listed: there is nothing to say about it yet.
///
/// # Bounded, whatever the provider's size
///
/// A workspace holds up to a thousand accounts and this is a public, credential-free read, so it
/// returns at most [`workspace::PAGE_SELLERS_PER_KIND`] sellers of each kind and never more
/// queries than a page of one seller does: the sellers, their cards, their Pro standing and their
/// listed terms are four reads, not one per row. `next` carries, per kind, the handle to continue
/// after (`?kind=agent&after=<handle>`) when that kind has more, and `null` when it does not. A
/// read of one kind carries that kind's sellers and count only; the other two counts are `null`.
///
/// A count is of the provider's seller accounts of that kind, less those in this read that have no
/// published card: past one read of a kind it can count a seller that has no card yet.
///
/// # Cached like a profile
///
/// The same as `GET /v1/profiles/{handle}`: no `Cache-Control` of its own, and the site-wide
/// conditional layer (`etag.rs`) answers `If-None-Match` with `304`.
///
/// # Errors
/// `404` for a handle that is not a provider's page — never claimed, a seller's, a provider whose
/// name is still held for review, or a suspended one, all alike; `422` for a `kind` that is not
/// one; `503` without a database.
pub async fn provider(
    State(state): State<AppState>,
    Path(handle): Path<String>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Value>, (StatusCode, String)> {
    // The shape first, as the avatar route does: a string that cannot be a handle is not a lookup.
    let wanted = handle.trim().to_lowercase();
    if !ever_now_core::is_claimable_handle(&wanted) {
        return Err(not_found());
    }
    let only = query
        .kind
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty());
    if only.is_some_and(|kind| !KINDS.contains(&kind)) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "kind is one of: human, agent, team".to_owned(),
        ));
    }
    // A cursor continues one kind; without a kind there is nothing for it to continue.
    let after = query
        .after
        .as_deref()
        .map(str::trim)
        .filter(|cursor| only.is_some() && ever_now_core::is_claimable_handle(cursor));
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let Some(page) = workspace::provider_by_handle(&mut conn, &wanted)
        .await
        .map_err(service_unavailable)?
    else {
        return Err(not_found());
    };
    let limit = workspace::PAGE_SELLERS_PER_KIND;
    // One more than a page of each kind, so "there are more" is read rather than counted.
    let rows = workspace::page_sellers(&mut conn, &page.workspace_id, only, after, limit + 1)
        .await
        .map_err(service_unavailable)?;
    let mut totals: HashMap<&str, i64> = HashMap::new();
    let mut taken: HashMap<&str, i64> = HashMap::new();
    let mut next: HashMap<&str, &str> = HashMap::new();
    let mut listed = Vec::with_capacity(rows.len());
    for row in &rows {
        totals.insert(row.kind.as_str(), row.of_kind);
        let nth = taken.entry(row.kind.as_str()).or_default();
        *nth += 1;
        if *nth > limit {
            continue;
        }
        if *nth == limit {
            next.insert(row.kind.as_str(), row.handle.as_str());
        }
        listed.push(row);
    }
    // A kind that fitted in one read has no "next": the candidate above was its last seller.
    next.retain(|kind, _| taken.get(kind).copied().unwrap_or(0) > limit);

    let handles: Vec<String> = listed.iter().map(|row| row.handle.clone()).collect();
    let mut entries = seller_entries(&mut conn, &state, &handles)
        .await
        .map_err(service_unavailable)?;
    let mut sellers = Vec::with_capacity(listed.len());
    for row in listed {
        let Some(entry) = entries.remove(&row.handle) else {
            // An account with no published card yet is not listed, and not counted.
            if let Some(total) = totals.get_mut(row.kind.as_str()) {
                *total -= 1;
            }
            continue;
        };
        sellers.push(entry);
    }
    // A read of one kind says nothing about the other two: `null`, never a zero that is not true.
    let count = |kind: &str| match only {
        Some(asked) if asked != kind => Value::Null,
        _ => json!(totals.get(kind).copied().unwrap_or(0)),
    };
    let cursor = |kind: &str| next.get(kind).copied();
    Ok(Json(json!({
        "handle": page.handle,
        "name": page.name,
        "href": ever_now_core::profile_path(&page.handle),
        "counts": { "human": count("human"), "agent": count("agent"), "team": count("team") },
        "sellers": sellers,
        "per_kind": limit,
        "next": { "human": cursor("human"), "agent": cursor("agent"), "team": cursor("team") },
    })))
}
