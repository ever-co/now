// SPDX-License-Identifier: Apache-2.0
//! **The bounded lookup finds what is public, refuses what is not, and cannot be made unbounded.**
//!
//! Spec 022 US1, under OG022-01's disabled state: *"bounded public exact/prefix fallback; no
//! raw-query retention."* Widened since to contains-matching, tags that bring
//! their sellers, and a `limit` the header's autocomplete asks for.
//!
//! # Every absence here carries its control
//!
//! The dangerous assertions in a search test are the ones about what does NOT come back, and every
//! one of them passes perfectly against a route that returns nothing at all. So each is paired with
//! a row that MUST be returned, written in the same test, from the same query:
//!
//! - "a retired handle is not in the results" is worth nothing without "and the live seller whose
//!   name shares its prefix is";
//! - "a wildcard query does not return the corpus" is worth nothing without "and the same query
//!   with a real prefix returns the seller it names";
//! - "no private column is in the payload" is worth nothing without the public ones being there.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, plugins, router};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_realtime::Hub;
use serde_json::Value;
use tower::ServiceExt as _;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what a public lookup \
             will and will not surface is a privacy property and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

async fn app_state() -> Option<AppState> {
    let mut state = AppState::new(Hub::new()).with_pool(pool().await?);
    state.require_auth = true;
    Some(state)
}

/// A prefix nothing else in the database shares, so every assertion is about this test's own rows.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn seller(state: &AppState, handle: &str, display: &str, kind: &str) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, display_name, tagline, kind)
         VALUES ($1, $2, 'sells time', $3)
         ON CONFLICT (handle) DO UPDATE SET display_name = EXCLUDED.display_name",
    )
    .bind(handle)
    .bind(display)
    .bind(kind)
    .execute(pool)
    .await
    .expect("a profile");
}

async fn retire(state: &AppState, handle: &str) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query("INSERT INTO handle_retirement (handle) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(handle)
        .execute(pool)
        .await
        .expect("a retirement");
}

/// A seller who is ON the market and has never written a profile card.
///
/// This is not a contrived state — it is what every seller looks like between claiming a handle and
/// filling anything in, and the auction, the boards and the market page all work for them. So does
/// taking their money.
async fn listing_only(state: &AppState, handle: &str) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 6000, 'USD')
         ON CONFLICT (seller) DO NOTHING",
    )
    .bind(handle)
    .execute(pool)
    .await
    .expect("a listing");
}

async fn look(state: &AppState, query: &str) -> (StatusCode, Value) {
    look_at(state, &format!("/v1/search?q={}", urlencoding(query))).await
}

async fn look_at(state: &AppState, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .expect("a well-formed request");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 256 * 1024)
        .await
        .expect("a response body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, value)
}

/// Percent-encoding for the few characters these tests actually send.
fn urlencoding(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '%' => "%25".to_owned(),
            ' ' => "%20".to_owned(),
            '&' => "%26".to_owned(),
            '\\' => "%5C".to_owned(),
            other => other.to_string(),
        })
        .collect()
}

fn handles(value: &Value) -> Vec<String> {
    value["sellers"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row["handle"].as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn it_finds_a_seller_by_exact_handle_and_by_prefix() {
    let Some(state) = app_state().await else {
        return;
    };
    let stem = unique("srch-a");
    let exact = stem.clone();
    let longer = format!("{stem}-extra");
    seller(&state, &exact, "Maria Example", "human").await;
    seller(&state, &longer, "Maria's Agent", "agent").await;

    let (status, body) = look(&state, &exact).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let got = handles(&body);
    assert!(
        got.contains(&exact),
        "the exact handle was not found: {body}"
    );
    assert!(
        got.contains(&longer),
        "the prefix match was not found: {body}"
    );
    // Exact before prefix, deterministically. Not "somewhere in the list": the order is the one
    // property this shape promises, and a test that only checked membership would pass on an
    // ordering that changed between two identical requests.
    assert_eq!(
        got.first(),
        Some(&exact),
        "an exact match did not come first: {body}"
    );

    // The disclosure travels. A result list is the one seller surface where a buyer has not yet
    // opened a page, so leaving `kind` out here is leaving it out where it matters most.
    let kinds: Vec<&str> = body["sellers"]
        .as_array()
        .expect("sellers")
        .iter()
        .filter_map(|row| row["kind"].as_str())
        .collect();
    assert!(
        kinds.contains(&"human") && kinds.contains(&"agent"),
        "the human/agent disclosure is missing from the results: {body}"
    );
}

#[tokio::test]
async fn a_retired_handle_is_not_offered_and_the_live_one_beside_it_is() {
    let Some(state) = app_state().await else {
        return;
    };
    let stem = unique("srch-r");
    let gone = format!("{stem}-gone");
    let live = format!("{stem}-live");
    seller(&state, &gone, "Was Here", "human").await;
    seller(&state, &live, "Still Here", "human").await;
    retire(&state, &gone).await;

    let (status, body) = look(&state, &stem).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let got = handles(&body);

    // THE CONTROL FIRST, and it is the whole reason this is one test: the absence below is
    // satisfied perfectly by a lookup that found nothing at all.
    assert!(
        got.contains(&live),
        "the live seller sharing the prefix was not found, so the absence below proves nothing: \
         {body}"
    );
    assert!(
        !got.contains(&gone),
        "a retired handle was offered as a result — the name answers 410, so this is a search \
         advertising a page it knows is gone: {body}"
    );
}

#[tokio::test]
async fn a_wildcard_query_is_searched_for_rather_than_obeyed() {
    let Some(state) = app_state().await else {
        return;
    };
    let stem = unique("srch-w");
    seller(&state, &stem, "Wildcard Neighbour", "human").await;

    // `%` unescaped is LIKE's "match everything": an unauthenticated scan of every profile in the
    // market, which is exactly the unbounded query this route is the bounded alternative to.
    let (status, body) = look(&state, "%").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        !handles(&body).contains(&stem),
        "a bare % matched a seller whose name does not contain one — the wildcard was obeyed \
         instead of searched for: {body}"
    );

    // THE CONTROL: the same seller IS found by their real prefix, so the absence above is about
    // the escaping and not about the seller never having been inserted.
    let (_, found) = look(&state, &stem).await;
    assert!(
        handles(&found).contains(&stem),
        "the seller cannot be found at all, so the wildcard assertion is vacuous: {found}"
    );

    // And a percent sign is findable when it is really in the name, which is the other half of
    // "escaped" and the half a blanket strip would break.
    let percent = format!("{stem}-100%off");
    seller(&state, &percent, "Discount Agent", "agent").await;
    let (_, literal) = look(&state, &format!("{stem}-100%")).await;
    assert!(
        handles(&literal).contains(&percent),
        "a literal percent sign in a name could not be searched for: {literal}"
    );
}

#[tokio::test]
async fn an_empty_or_oversized_query_is_refused_without_quoting_it_back() {
    let Some(state) = app_state().await else {
        return;
    };

    let (status, body) = look(&state, "   ").await;
    assert_eq!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "an empty query was answered rather than refused: {body}"
    );

    // 65 characters — one over the cap.
    let long = "z".repeat(65);
    let (status, body) = look(&state, &long).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");

    // The refusal names the RULE and never repeats the query. An error body is the easiest place
    // for a visitor's text to end up in somebody's log, and "we keep no record of what you
    // searched for" has to survive that.
    //
    // Read from the WHOLE document rather than from `detail` alone: refusals are RFC 9457 problem
    // documents now, and a query could leak through any member of one — a `title`, an extension a
    // future layer adds. Serialising the lot and looking for the query is the assertion that stays
    // true as the envelope grows, which an assertion pinned to one field would not.
    let text = body.to_string();
    assert!(
        !text.contains(&long),
        "the refusal quoted the query back, which is the retention this route promises it has not: \
         {text}"
    );
    assert!(
        text.contains("64"),
        "the refusal does not name the limit it applied: {text}"
    );
    // And it really is a problem document, so a generated client parses this refusal rather than
    // special-casing it.
    assert_eq!(body["status"], 422, "{text}");

    // THE CONTROL: a query one character shorter is accepted, so the cap is a cap and not a route
    // that refuses everything.
    let (status, body) = look(&state, &"z".repeat(64)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn the_answer_says_what_it_matched_on_and_carries_no_private_column() {
    let Some(state) = app_state().await else {
        return;
    };
    let stem = unique("srch-p");
    seller(&state, &stem, "Private Columns", "human").await;

    let (status, body) = look(&state, &stem).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // An integrator has to be able to tell a name lookup from a search engine, or "rust
    // developer" returning nothing reads as an empty market rather than as this route working.
    assert!(
        body["matching"]
            .as_str()
            .is_some_and(|text| text.contains("prefix") && text.contains("contains")),
        "the answer does not say how it matched: {body}"
    );
    // The sentence is shown to readers on /search, so it carries no em dash.
    assert!(
        body["matching"]
            .as_str()
            .is_some_and(|text| !text.contains('\u{2014}')),
        "{body}"
    );
    assert_eq!(body["bounded"], true);

    // Nothing private. `bio` and `intake` are public but long, `avatar_key` is an object-store
    // path, and `access_endpoint` is an agent's handover — it may carry a key and is never
    // published anywhere. Asserted on the whole serialised payload, because a column added to the
    // SELECT later would appear here without anybody rewriting this test.
    let text = body.to_string();
    for private in [
        "access_endpoint",
        "access_notes",
        "avatar_key",
        "account_id",
    ] {
        assert!(
            !text.contains(private),
            "the search payload carries {private}: {text}"
        );
    }
    // THE CONTROL: the public fields ARE there, so the absences above are about what was left out
    // rather than about an empty result.
    assert!(text.contains(&stem), "the seller is missing: {text}");
    assert!(
        text.contains("Private Columns"),
        "the display name is missing: {text}"
    );
}

#[tokio::test]
async fn a_seller_with_a_listing_and_no_profile_card_is_still_findable() {
    let Some(state) = app_state().await else {
        return;
    };
    let stem = unique("srch-l");
    let bare = format!("{stem}-bare");
    let carded = format!("{stem}-card");
    listing_only(&state, &bare).await;
    seller(&state, &carded, "Has A Card", "human").await;

    let (status, body) = look(&state, &stem).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let got = handles(&body);

    // The case the e2e found first, and the reason the candidate set is a UNION of two tables. A
    // seller between claiming a handle and writing a bio has a market page, appears on the boards
    // and can be paid — and under a read that looked only at profile cards they would be the one
    // person on Ever Now nobody could find by name.
    assert!(
        got.contains(&bare),
        "a seller with a live listing and no profile card was not findable: {body}"
    );
    // THE CONTROL: the seller WITH a card is found by the same query, so the assertion above is
    // about the union rather than about a lookup that returns everything.
    assert!(
        got.contains(&carded),
        "the seller with a card was not found either: {body}"
    );

    // And the one without a card still carries a kind. `p_profiles.profile.kind` defaults to
    // 'human'; its ABSENCE must not read as an agent on the one surface a buyer scans before they
    // have opened anything.
    let bare_row = body["sellers"]
        .as_array()
        .expect("sellers")
        .iter()
        .find(|row| row["handle"].as_str() == Some(bare.as_str()))
        .expect("the bare seller's row");
    assert_eq!(
        bare_row["kind"], "human",
        "a seller with no card was disclosed as something other than a person: {bare_row}"
    );
}

/// A rank today on `tag`'s unscoped human board, written as the claim lane writes the row.
async fn ranked(state: &AppState, seller: &str, tag: &str, minor: i64) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency)
         VALUES ($1, $2, '', 'human', (now() AT TIME ZONE 'UTC')::date, $3, 'USD')",
    )
    .bind(seller)
    .bind(tag)
    .bind(minor)
    .execute(pool)
    .await
    .expect("a claim");
}

/// A name matches anywhere in it, in any case, and the order stays one a reader
/// can predict: exact, then prefix, then contains, alphabetical within each.
#[tokio::test]
async fn a_name_is_found_by_any_part_of_it_in_any_case_after_the_prefix_matches() {
    let Some(state) = app_state().await else {
        return;
    };
    let mid = unique("srchmid");
    let starts = format!("{mid}-alpha");
    let inside = format!("zz-{mid}-omega");
    let named = unique("srchnamed");
    seller(&state, &starts, "Starts With It", "human").await;
    seller(&state, &inside, "Has It Inside", "agent").await;
    seller(
        &state,
        &named,
        &format!("Ms {}", mid.to_uppercase()),
        "human",
    )
    .await;
    // THE CONTROL: a seller the text is in nowhere, created beside the others.
    let unrelated = unique("srchnone");
    seller(&state, &unrelated, "Somebody Else", "human").await;

    let (status, body) = look(&state, &mid.to_uppercase()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let got = handles(&body);
    assert_eq!(
        got,
        vec![starts.clone(), named.clone(), inside.clone()],
        "the prefix match first, then the two contains matches alphabetically (a display name \
         counts, in any case), and nothing else: {body}"
    );
    assert!(!got.contains(&unrelated));

    // Two letters are inside most names: they match by prefix only, so the inside match is not
    // offered for them.
    let two = &mid[..2];
    let (_, short) = look_at(&state, &format!("/v1/search?q={two}&limit=25")).await;
    assert!(
        !handles(&short).contains(&inside),
        "a two-letter query matched inside a handle: {short}"
    );
}

/// A tag matches by any part of its name too, and brings the sellers ranked on it today, with the
/// tag they hold, after every name match. A seller reached through a tag passes the same public
/// filter as one found by name: retired, or neither a card nor a listing, and they are not offered.
#[tokio::test]
async fn a_matching_tag_brings_the_sellers_ranked_on_it_today() {
    let Some(state) = app_state().await else {
        return;
    };
    let tag = format!("{}-engineering", unique("srchtag"));
    let (leader, second, retired, bare) = (
        unique("srchlead"),
        unique("srchsecond"),
        unique("srchgone"),
        unique("srchbare"),
    );
    seller(&state, &leader, "Leads The Board", "human").await;
    listing_only(&state, &second).await;
    seller(&state, &retired, "Retired Since", "human").await;
    retire(&state, &retired).await;
    for (who, minor) in [
        (&leader, 9_000),
        (&second, 4_000),
        (&retired, 7_000),
        (&bare, 8_000),
    ] {
        ranked(&state, who, &tag, minor).await;
    }

    // Matched from the middle of the tag's name.
    let inner = &tag[3..tag.len() - 4];
    let (status, body) = look(&state, inner).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let tag_row = body["tags"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["tag"] == tag.as_str()))
        .unwrap_or_else(|| panic!("the tag is not found by part of its name: {body}"));
    assert_eq!(
        tag_row["claims_today"], 4,
        "ranks held on it today: {tag_row}"
    );

    let got = handles(&body);
    assert_eq!(
        got,
        vec![leader.clone(), second.clone()],
        "the tag's sellers, in its board's paid order, with no retired handle and no handle that \
         has neither a card nor a listing: {body}"
    );
    let rows = body["sellers"].as_array().expect("sellers");
    assert!(
        rows.iter()
            .all(|row| row["tags"] == serde_json::json!([tag.clone()])),
        "each says which tag brought it: {body}"
    );

    // A name match comes first, and carries the matching tags it holds: none for this query,
    // which no tag contains.
    let (_, by_name) = look(&state, &leader).await;
    assert_eq!(handles(&by_name).first(), Some(&leader), "{by_name}");
    assert_eq!(
        by_name["sellers"][0]["tags"],
        serde_json::json!([]),
        "{by_name}"
    );
}

/// `limit` is 1 to 25 and defaults to 25; the header's autocomplete asks for 6.
#[tokio::test]
async fn the_limit_is_clamped_and_bounds_every_kind() {
    let Some(state) = app_state().await else {
        return;
    };
    let stem = unique("srchlim");
    for n in 0..4 {
        let handle = format!("{stem}-{n}");
        seller(&state, &handle, "Limit Seller", "human").await;
        ranked(&state, &handle, &format!("{stem}-tag-{n}"), 600).await;
    }

    let (_, two) = look_at(&state, &format!("/v1/search?q={stem}&limit=2")).await;
    assert_eq!(two["limit"], 2, "{two}");
    assert_eq!(handles(&two).len(), 2, "{two}");
    assert_eq!(two["tags"].as_array().map(Vec::len), Some(2), "{two}");

    let (_, low) = look_at(&state, &format!("/v1/search?q={stem}&limit=0")).await;
    assert_eq!(low["limit"], 1, "a limit below one is one: {low}");
    let (_, high) = look_at(&state, &format!("/v1/search?q={stem}&limit=500")).await;
    assert_eq!(
        high["limit"], 25,
        "a limit above the cap is the cap: {high}"
    );
    // THE CONTROL: unclamped, all four of this test's sellers and tags come back.
    let (_, all) = look(&state, &stem).await;
    assert_eq!(all["limit"], 25, "{all}");
    assert_eq!(handles(&all).len(), 4, "{all}");
    assert_eq!(all["tags"].as_array().map(Vec::len), Some(4), "{all}");
}
