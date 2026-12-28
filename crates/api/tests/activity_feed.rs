// SPDX-License-Identifier: Apache-2.0
//! `/v1/activity` — the merged public feed, and the reason its sort had to stop being lexical.
//!
//! # The defect, which was a wrong SELECTION and not a wrong order
//!
//! The handler asks both sources for the full `limit`, merges, sorts newest-first and truncates.
//! Asking each for half would drop real activity whenever one side was busier, so the merge is the
//! whole design — and the merge sorted the formatted RFC3339 strings, on a comment that said they
//! were fixed width.
//!
//! They are not. `time` trims trailing zeros, so `…:35.083892Z` and `…:35.08389Z` are the same
//! instant to five digits, the second is the EARLIER one, and lexically it sorts higher because
//! `Z` (0x5A) outranks any digit. At the truncation boundary that does not swap two rows: it drops
//! an item that belongs in the feed and keeps an older one instead. Nothing on the page looks
//! wrong, no test failed, and the endpoint had no test at all.
//!
//! # Why the fixture pins those exact microseconds
//!
//! Because the bug needs a trailing zero to exist. A random pair of timestamps sorts correctly
//! lexically almost always — which is precisely why this survived. The two values here are a
//! pair that sorts wrongly as strings, used deliberately.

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
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt as _;
use ulid::Ulid;

/// The earlier instant, and the one that sorts HIGHER as a string. Five fractional digits, because
/// `time` trimmed the sixth — a zero.
///
/// # Why 2099
///
/// `limit=1` asks the feed to choose between the two newest rows in the WHOLE table, and this
/// database is shared with every other test in the run. Present-day stamps can lose to a
/// neighbouring test's claim — a fixture that is not the newest thing present makes the assertion
/// about somebody else's row.
///
/// Far-future stamps make the pair unambiguously the top two, whoever else is inserting. The
/// microseconds are the ones that matter: `…890` against `…892`.
const EARLIER: &str = "2099-09-14 04:52:35.083890+00";
/// The later instant. Six digits, so lexically it sorts BELOW the string above.
const LATER: &str = "2099-09-14 04:52:35.083892+00";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             test this endpoint has, and it had none at all while it was selecting the wrong items"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for MigrationSet { schema, migrations } in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("a plugin's own schema");
    }
    Some(pool)
}

fn state(pool: &PgPool) -> AppState {
    AppState::new(Hub::new()).with_pool(pool.clone())
}

async fn get(state: &AppState, uri: &str) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .uri(uri)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .expect("body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A claim standing at an exact instant. `p_ranks.claim` is keyed on the board, so each call needs
/// its own tag.
/// Clears a far-future window of every row a previous run of this file left in it.
///
/// # Why a test deletes rows at all
///
/// The database is shared with every other test in the run AND with every previous run. These two
/// tests seed far-future stamps so their fixtures sit at the top of the feed whatever else is
/// present — and those rows then persist, so each run pushed the next one further down until the
/// second test's fixture fell out of `limit=50` entirely. That is what it did.
///
/// The two tests own DISJOINT windows and clear only their own, because they run concurrently: a
/// shared cleanup would let one delete the other's fixture mid-flight. No product data can occupy
/// either window, so nothing but a previous run of this file is ever removed.
async fn clear_window(pool: &PgPool, from: &str, to: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("DELETE FROM p_ranks.claim WHERE updated_at >= $1::timestamptz AND updated_at < $2::timestamptz")
        .bind(from)
        .bind(to)
        .execute(&mut *conn)
        .await
        .expect("clear the claim window");
    sqlx::query("DELETE FROM p_auction.slot WHERE created_at >= $1::timestamptz AND created_at < $2::timestamptz")
        .bind(from)
        .bind(to)
        .execute(&mut *conn)
        .await
        .expect("clear the slot window");
}

async fn claim_at(pool: &PgPool, seller: &str, tag: &str, at: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_ranks.claim
             (seller, tag, locale, market, amount_minor, currency, day, updated_at)
         VALUES ($1, $2, '', 'human', 1000, 'USD', CURRENT_DATE, $3::timestamptz)",
    )
    .bind(seller)
    .bind(tag)
    .bind(at)
    .execute(&mut *conn)
    .await
    .expect("seed a claim");
}

/// **The feed keeps the NEWER item when it can only keep one.**
///
/// `limit=1` is the whole test. With two items and room for one, a sort that gets the pair the
/// wrong way round does not produce a visibly shuffled list — it produces a feed containing the
/// wrong event, and there is nothing on the page to notice.
///
/// The control is the second assertion: asking for both must return both, so a failure above is
/// about WHICH one survived rather than about the feed being empty or the rows being unreadable.
#[tokio::test]
async fn the_feed_keeps_the_newest_item_when_two_stamps_differ_in_the_trimmed_digit() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);
    // This test's own window — the HIGHER of the two, because its assertion is about the very top
    // of the feed. The interleave test sits a year below and can never displace it.
    clear_window(&pool, "2099-09-01", "2099-10-01").await;

    let stem = Ulid::new().to_string().to_lowercase();
    let older = format!("older-{stem}");
    let newer = format!("newer-{stem}");
    // Distinct tags: the claim table is keyed per board, and two rows for one seller on one board
    // would be one row with the later stamp — which would quietly delete the case under test.
    claim_at(&pool, &older, &format!("t-old-{stem}"), EARLIER).await;
    claim_at(&pool, &newer, &format!("t-new-{stem}"), LATER).await;

    // The trap, asserted directly so a reader of this test does not have to take it on faith.
    assert!(
        "2099-09-14T04:52:35.08389Z" > "2099-09-14T04:52:35.083892Z",
        "lexically the EARLIER stamp sorts higher — that is the whole defect, and if this ever \
         stops being true the fixture below is no longer testing anything"
    );

    let (status, feed) = get(&app, "/v1/activity?limit=1").await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let events = feed["events"].as_array().expect("events");
    assert_eq!(events.len(), 1, "limit=1 means one event: {feed}");
    // The fixture really is the newest thing in this shared table — without this, the assertion
    // below could be about a neighbouring test's row, which is what happened on the first run.
    assert!(
        events[0]["seller"]
            .as_str()
            .is_some_and(|seller| seller.ends_with(&stem)),
        "the top of the feed must be one of THIS test's two rows: {feed}"
    );
    assert_eq!(
        events[0]["seller"],
        newer.as_str(),
        "the feed must keep the NEWER claim. A lexical sort keeps the older one here, and the \
         truncation makes that a wrong SELECTION rather than a wrong order — an event that \
         belongs in the feed is simply absent: {feed}"
    );

    // The control: with room for both, both are present and in the right order. Without it, the
    // assertion above is also satisfied by a feed that returned the wrong single row for some
    // unrelated reason, or by one that cannot read these rows at all.
    let (status, feed) = get(&app, "/v1/activity?limit=50").await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let sellers: Vec<&str> = feed["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|event| event["seller"].as_str())
        .filter(|seller| *seller == older || *seller == newer)
        .collect();
    assert_eq!(
        sellers,
        vec![newer.as_str(), older.as_str()],
        "both rows are readable and the newer one comes first: {feed}"
    );
}

/// **The feed is a merge, and the merge is what the limit applies to.**
///
/// Asking each source for half would drop real activity whenever one side was busier — the module
/// doc says so, and this pins it. A claim and a sale interleaved by instant must come back
/// interleaved, not grouped by source.
#[tokio::test]
async fn the_two_sources_interleave_by_instant_rather_than_by_source() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);
    // A year below the other test's window, so the two never collide, and far enough in the future
    // that these three rows sit at the top of the feed whatever real data the shared database
    // holds. Stamped "now", they would sit behind every claim any other test had just written —
    // outside `limit=50` entirely, and the assertion would be about an empty list.
    clear_window(&pool, "2098-06-01", "2098-07-01").await;

    let stem = Ulid::new().to_string().to_lowercase();
    let first = format!("iv-a-{stem}");
    let third = format!("iv-c-{stem}");
    claim_at(
        &pool,
        &first,
        &format!("t-a-{stem}"),
        "2098-06-14 06:00:03+00",
    )
    .await;
    claim_at(
        &pool,
        &third,
        &format!("t-c-{stem}"),
        "2098-06-14 06:00:01+00",
    )
    .await;

    let mut conn = pool.acquire().await.expect("connection");
    let second = format!("iv-b-{stem}");
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD') ON CONFLICT (seller) DO NOTHING",
    )
    .bind(&second)
    .execute(&mut *conn)
    .await
    .expect("a listing to hang the sale off");
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status, created_at)
         VALUES ($1, $2, 'iv-buyer', 5000, 'USD', now(), now() + interval '1 hour', 'scheduled',
                 '2098-06-14 06:00:02+00'::timestamptz)",
    )
    .bind(Ulid::new().to_string())
    .bind(&second)
    .execute(&mut *conn)
    .await
    .expect("seed a sale");

    let (status, feed) = get(&app, "/v1/activity?limit=50").await;
    assert_eq!(status, StatusCode::OK, "{feed}");
    let order: Vec<&str> = feed["events"]
        .as_array()
        .expect("events")
        .iter()
        .filter_map(|event| event["seller"].as_str())
        .filter(|seller| seller.starts_with("iv-") && seller.ends_with(&stem))
        .collect();
    assert_eq!(
        order,
        vec![first.as_str(), second.as_str(), third.as_str()],
        "claim, sale, claim — newest first across BOTH sources. Grouping by source would put the \
         two claims together and is what asking each side for half of the limit would produce: \
         {feed}"
    );
}
