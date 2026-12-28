// SPDX-License-Identifier: Apache-2.0
//! Rank history at the HTTP boundary: **when** a seller was ranked, on the wire.
//!
//! The ranks plugin's own suite proves the two moments are recorded and read correctly. What it
//! cannot prove is the thing the web client actually depends on — the JSON. A board row is
//! `#[serde(rename_all = "camelCase")]` and a profile's rank list is not, so the same fact is
//! spelled `rankedSince` on one endpoint and `ranked_since` on another. Fixture-driven tests in
//! `apps/web` pass happily against a fixture with either spelling; only a real response can say
//! which one a real page will receive.
//!
//! So these tests drive the real router over the real database and assert on the bytes:
//!
//!  1. `GET /v1/tags/{slug}/board` — a row carries both moments, and `rankedSince` is the
//!     seller's FIRST day rather than the day the row on screen belongs to.
//!  2. `GET /v1/boards/{date}` — the cross-tag board carries them too, under its own spelling,
//!     aggregated the way their meanings do.
//!  3. `GET /v1/profiles/{handle}` — the card carries `ranks`, including a board the seller does
//!     not hold today, which is the fact the whole tenure table exists for.
//!
//! # Why the claims are placed through `place_claim` rather than inserted
//!
//! `my_sales.rs` sets its fixtures with SQL because its question is what a surface DISCLOSES for
//! a given database state. The question here is different: it is whether the moment the money
//! path recorded survives all the way to a reader. Inserting the tenure rows by hand would prove
//! the serializer and nothing else — it would pass even if `place_claim` never wrote a tenure row
//! at all.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, place_claim};
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::{Acquire as _, PgPool};
use time::OffsetDateTime;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a board row's \
             disclosures are a product surface and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    // Every schema a board row composes from. The board endpoints read all four owners in one
    // request, so a missing neighbour is a 503 rather than a gap in one column.
    for (schema, migrations) in [
        ("p_auction", ever_now_plugin_auction::MIGRATIONS),
        ("p_profiles", ever_now_plugin_profiles::MIGRATIONS),
        ("p_ranks", ever_now_plugin_ranks::MIGRATIONS),
    ] {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("plugin migrations");
    }
    Some(pool)
}

fn unique(label: &str) -> String {
    format!("{label}-{}", Ulid::new().to_string().to_lowercase())
}

/// A moment as Postgres can hold it — `TIMESTAMPTZ` keeps microseconds and this machine's clock
/// does not, so a value read back is not bit-identical to the one written. Truncating the clock
/// keeps every assertion below an exact string equality (see `crates/plugins/ranks/tests`).
fn as_stored(at: OffsetDateTime) -> OffsetDateTime {
    at.replace_nanosecond((at.nanosecond() / 1_000) * 1_000)
        .expect("truncating to microseconds is always in range")
}

fn rfc3339(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .expect("rfc3339")
}

/// A real claim on the real money path, as of a named instant.
async fn claim(pool: &PgPool, seller: &str, tag: &str, minor: i64, now: OffsetDateTime) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: seller.to_owned(),
            tag: tag.to_owned(),
            locale: String::new(),
            market: "human".to_owned(),
            amount: Money::from_minor(minor, Currency::Usd),
            idempotency_key: Ulid::new().to_string(),
            rail_ref: None,
        },
        now,
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    let response = &claimed.response;
    assert_eq!(
        response["outcome"], "claimed",
        "the fixture claim: {response}"
    );
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
}

async fn card(pool: &PgPool, handle: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, display_name, bio, kind)
         VALUES ($1, 'Maya Chen', 'I fix Rust.', 'human')",
    )
    .bind(handle)
    .execute(&mut *conn)
    .await
    .expect("profile row");
}

fn state(pool: &PgPool) -> AppState {
    let mut state = AppState::new(Hub::new()).with_pool(pool.clone());
    // These are public reads; the closed posture belongs to `require_auth.rs`.
    state.require_auth = false;
    state
}

async fn get(state: &AppState, uri: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(uri)
        .body(Body::empty())
        .expect("a well-formed request");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 512 * 1024)
        .await
        .expect("a response body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, value)
}

/// The tag board's row states when the seller FIRST took the tag — not when today's row opened.
///
/// The two are deliberately different here: the seller's first claim is four days old, and the
/// row the page renders belongs to today. A `ranked_since` read off the day row rather than off
/// the tenure row would say "today", which is the exact failure this table was added to end.
#[tokio::test]
async fn a_tag_board_row_states_when_the_seller_first_took_the_tag() {
    let Some(pool) = pool().await else { return };
    let seller = unique("maya");
    let tag = unique("rust");
    let now = as_stored(OffsetDateTime::now_utc());
    let first = now - time::Duration::days(4);

    claim(&pool, &seller, &tag, 1_000, first).await;
    claim(&pool, &seller, &tag, 500, now).await;

    let (status, body) = get(&state(&pool), &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let row = &body["entries"][0];
    assert_eq!(row["handle"], seller.as_str(), "{body}");

    // camelCase — the tag board's own convention (`BoardEntry` is `rename_all = "camelCase"`).
    // Asserted here rather than assumed, because the page reads these exact keys.
    assert_eq!(
        row["rankedSince"],
        rfc3339(first),
        "the row must state the FIRST appearance, four days ago — not today's row: {body}"
    );
    assert_eq!(
        row["lastClaimedAt"],
        rfc3339(now),
        "and the latest claim, which is today's: {body}"
    );
    // The control that makes the assertion above mean something: today's claim really is a
    // different day from the first one, so a `ranked_since` derived from the day row could not
    // have accidentally produced the right answer.
    assert_ne!(rfc3339(first), rfc3339(now));
}

/// The cross-tag board carries both moments too, under its own `snake_case` spelling.
#[tokio::test]
async fn a_daily_board_row_carries_both_moments() {
    let Some(pool) = pool().await else { return };
    let seller = unique("atlas");
    let tag = unique("design");
    let now = as_stored(OffsetDateTime::now_utc());

    claim(&pool, &seller, &tag, 999_900, now).await;

    let day = now.date();
    let (status, body) = get(&state(&pool), &format!("/v1/boards/{day}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let row = body["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|row| row["seller"] == seller.as_str())
        .unwrap_or_else(|| panic!("the seller is on today's global board: {body}"));
    assert_eq!(row["ranked_since"], rfc3339(now), "{body}");
    assert_eq!(row["last_claimed_at"], rfc3339(now), "{body}");
}

/// The public card lists every board the seller has ever paid onto — including one they have
/// left, which is the fact that only the tenure row can carry.
#[tokio::test]
async fn a_public_profile_lists_the_boards_and_when_each_began() {
    let Some(pool) = pool().await else { return };
    let seller = unique("maya");
    let held = unique("rust");
    let lapsed = unique("design");
    let now = as_stored(OffsetDateTime::now_utc());
    let week = now - time::Duration::days(7);

    card(&pool, &seller).await;
    claim(&pool, &seller, &held, 2_000, now).await;
    claim(&pool, &seller, &lapsed, 3_000, week).await;

    let (status, body) = get(&state(&pool), &format!("/v1/profiles/{seller}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ranks = body["ranks"].as_array().expect("the card carries ranks");
    assert_eq!(ranks.len(), 2, "one row per board ever paid onto: {body}");

    // Today's stake first.
    let today = &ranks[0];
    assert_eq!(today["tag"], held.as_str(), "{body}");
    assert_eq!(today["ranked_since"], rfc3339(now), "{body}");
    assert_eq!(today["today"]["rank"], 1, "{body}");
    assert_eq!(today["today"]["paid_minor"], 2_000, "{body}");

    // The board they have left: still listed, still dated, and explicitly holding no position.
    let gone = &ranks[1];
    assert_eq!(gone["tag"], lapsed.as_str(), "{body}");
    assert_eq!(gone["ranked_since"], rfc3339(week), "{body}");
    assert_eq!(gone["last_claimed_at"], rfc3339(week), "{body}");
    assert_eq!(
        gone["today"],
        Value::Null,
        "a board with no standing today must say so rather than imply one: {body}"
    );

    // And the card's own fields are untouched — `ranks` is an addition, not a replacement.
    assert_eq!(body["handle"], seller.as_str(), "{body}");
    assert_eq!(body["display_name"], "Maya Chen", "{body}");
}
