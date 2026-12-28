// SPDX-License-Identifier: Apache-2.0
//! **The crawl enumeration lists exactly who may be indexed, and addresses chunks without losing
//! anybody.**
//!
//! 016 FR-074 / FR-083 and 018 FR-081 / FR-082. `GET /v1/profiles/published` is the only thing that
//! can enumerate the published corpus — `/v1/search` is a lookup and refuses an empty query by
//! design — so `/sitemap-profiles/{n}.xml` is built entirely out of this route's answers. Two
//! properties therefore have to hold here and nowhere else:
//!
//! 1. **Eligibility.** A handle is in the sitemap when it has a profile card OR a live listing, and
//!    is not retired. Getting this wrong publishes a URL that answers 410, or hides a seller whose
//!    dashboard is telling them to share the address.
//! 2. **Chunk coverage.** The chunk count in the index is `ceil(total / chunk)`, and chunk `n` is
//!    rows `[(n-1)·chunk, n·chunk)`. If `total` and the rows disagreed, or if two chunks overlapped
//!    or left a gap, FR-082's *"cover each eligible canonical exactly once"* would be quietly false
//!    — every document would still parse, and the only symptom would be handles that never get
//!    crawled.
//!
//! # Every absence carries its control
//!
//! An assertion that a retired handle is missing passes perfectly against a route that returns
//! nothing at all. So each one is written beside a handle that MUST be present, from the same
//! request.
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
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what a crawler is told \
             to index is a public-surface property and must not be skipped silently"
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
///
/// The handles are ordered by construction (`…a`, `…b`, `…c`), because the route orders by handle
/// and a paging test that cannot predict the order is only testing that SOMETHING came back.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn carded(state: &AppState, handle: &str) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, display_name, tagline, kind)
         VALUES ($1, 'A Seller', 'sells time', 'human')
         ON CONFLICT (handle) DO NOTHING",
    )
    .bind(handle)
    .execute(pool)
    .await
    .expect("a profile");
}

/// A seller who is ON the market and has never written a profile card — what every seller looks
/// like between claiming a handle and filling anything in. They have a market page and can be paid.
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

async fn retire(state: &AppState, handle: &str) {
    let pool = state.pool.as_ref().expect("a pool");
    sqlx::query("INSERT INTO handle_retirement (handle) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(handle)
        .execute(pool)
        .await
        .expect("a retirement");
}

async fn published(state: &AppState, query: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("GET")
        .uri(format!("/v1/profiles/published?{query}"))
        .body(Body::empty())
        .expect("a well-formed request");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("a response body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, value)
}

fn handles(value: &Value) -> Vec<String> {
    value["handles"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// Everything this test's own prefix put in the corpus, in the order the route returned it.
fn mine(value: &Value, prefix: &str) -> Vec<String> {
    handles(value)
        .into_iter()
        .filter(|handle| handle.starts_with(prefix))
        .collect()
}

#[tokio::test]
async fn it_publishes_a_carded_seller_and_a_listing_only_seller_and_never_a_retired_one() {
    let Some(state) = app_state().await else {
        return;
    };
    let prefix = unique("pub-elig-");
    let with_card = format!("{prefix}a");
    let on_market = format!("{prefix}b");
    let gone = format!("{prefix}c");

    carded(&state, &with_card).await;
    listing_only(&state, &on_market).await;
    carded(&state, &gone).await;
    retire(&state, &gone).await;

    // Anchored on this test's own prefix, which sorts immediately before `{prefix}a`, so these
    // three rows are at the FRONT of the answer rather than somewhere in a corpus that other
    // tests have been filling. An unanchored page is this test's data only while the database is
    // smaller than one page.
    let (status, body) = published(&state, &format!("after={prefix}&limit=10000")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let got = handles(&body);

    // The two controls first, so the absence below is about the retirement join and not about a
    // route that answered with nothing.
    assert!(
        got.contains(&with_card),
        "a seller with a profile card is not in the crawl enumeration: {with_card}"
    );
    assert!(
        got.contains(&on_market),
        "a seller with a live listing and no card is not in the crawl enumeration: {on_market}"
    );
    // D88: a retired handle answers 410. Advertising it would be the sitemap telling a crawler to
    // go and fetch a page the product has already said is gone.
    assert!(
        !got.contains(&gone),
        "a RETIRED handle reached the crawl enumeration: {gone}"
    );
}

#[tokio::test]
async fn it_counts_the_whole_corpus_regardless_of_the_page_asked_for() {
    let Some(state) = app_state().await else {
        return;
    };
    let prefix = unique("pub-total-");
    for suffix in ["a", "b", "c"] {
        carded(&state, &format!("{prefix}{suffix}")).await;
    }

    let all: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|suffix| format!("{prefix}{suffix}"))
        .collect();
    let (_, one) = published(&state, "limit=1").await;
    let (_, whole) = published(&state, &format!("after={prefix}&limit=10000")).await;

    // The property, stated so a concurrent writer cannot break it.
    //
    // The sitemap index reads `total` from a `limit=1` request, because it wants the count and not
    // 10,000 handles. A `total` that described the PAGE would report 1 here — and the index would
    // name exactly one chunk no matter how large the corpus grew, leaving the rest of it
    // advertised nowhere.
    //
    // 🛑 This was `assert_eq!(one["total"], whole["total"])`, which is the same property said in a
    // way that RACES: the tests in this binary run concurrently, so another one inserting a
    // profile between the two requests makes the second total larger and fails a test that found
    // nothing wrong. Observed once in a workspace run. A count over a corpus other tests are
    // writing to can only be asserted in terms that survive it growing.
    let one_total = one["total"].as_i64().expect("a total");
    assert!(
        one_total >= 3,
        "a limit=1 page reports a total of {one_total}, so `total` is counting the page rather \
         than the corpus this test put three rows into"
    );
    assert_eq!(
        handles(&one).len(),
        1,
        "the control: `limit=1` really did return one row"
    );
    // And the page anchored at this test's own prefix carries its three rows, in order — which is
    // what makes the total above a count OF something this test can see.
    assert_eq!(
        mine(&whole, &prefix),
        all,
        "the anchored page does not carry this test's own rows: {whole}"
    );
    let whole_total = whole["total"].as_i64().expect("a total");
    let page_size = i64::try_from(handles(&whole).len()).unwrap_or(i64::MAX);
    assert!(
        whole_total >= page_size,
        "the count ({whole_total}) is below the page it came with ({page_size}) — an index \
         dividing that total would advertise fewer chunks than exist"
    );
    // The chunk size is published rather than assumed, and `apps/web/src/sitemap-chunks.test.ts`
    // reads this same number out of the source to keep the web constant from drifting.
    assert_eq!(one["chunk"], 10_000, "the published chunk size moved");
}

#[tokio::test]
async fn it_addresses_chunks_by_skip_without_a_gap_or_an_overlap() {
    let Some(state) = app_state().await else {
        return;
    };
    let prefix = unique("pub-chunk-");
    let all: Vec<String> = ["a", "b", "c"]
        .iter()
        .map(|suffix| format!("{prefix}{suffix}"))
        .collect();
    for handle in &all {
        carded(&state, handle).await;
    }

    // 🛑 Every request below is ANCHORED with `after={prefix}`, which sorts immediately before
    // `{prefix}a` and therefore puts this test's three rows at the front of the answer.
    //
    // Without the anchor the walk asks for the first rows of the WHOLE database and filters them
    // by prefix afterwards — which is this test's data only when this test is the only thing in
    // the corpus. Run alone on a fresh database it would pass; run in the workspace suite, where
    // other tests have inserted hundreds of profiles, the first ten rows can contain none of these
    // three and the assertion comes back empty — the prefix filter doing the isolating and the
    // cursor doing nothing.
    //
    // The anchor also makes the test sharper rather than merely greener: `after` and `skip` are
    // exercised TOGETHER, which is the combination the route has to get right and the one a
    // single-mechanism test never reaches.
    let (_, page) = published(&state, &format!("after={prefix}&limit=10000")).await;
    let ordered = mine(&page, &prefix);
    assert_eq!(
        ordered, all,
        "the enumeration is not ordered by handle, so no chunk address is stable"
    );

    // The cursor form: exclusive, so the page after `a` starts at `b`.
    let (_, after_first) = published(&state, &format!("after={}&limit=10000", all[0])).await;
    assert_eq!(
        mine(&after_first, &prefix),
        all[1..],
        "`after` is not exclusive, so consecutive chunks would repeat a handle"
    );

    // The chunk-address form, which is what `/sitemap-profiles/{n}.xml` uses: one row per chunk,
    // stepping over the ones already served. Chunks must tile the corpus — every handle in exactly
    // one of them. Four steps for three rows, so a fourth chunk that wrongly returned something
    // would be caught rather than never asked for.
    let mut tiled: Vec<String> = Vec::new();
    for step in 0..4 {
        let (_, chunk) = published(&state, &format!("after={prefix}&limit=1&skip={step}")).await;
        tiled.extend(mine(&chunk, &prefix));
    }
    assert_eq!(
        tiled, all,
        "stepping one row at a time did not cover each handle exactly once"
    );
}

#[tokio::test]
async fn it_says_when_a_page_is_the_last_one() {
    let Some(state) = app_state().await else {
        return;
    };
    let prefix = unique("pub-next-");
    carded(&state, &format!("{prefix}a")).await;

    let (_, full) = published(&state, "limit=1").await;
    // A full page might have more behind it, so the cursor to ask for is stated rather than left
    // for the caller to infer — inferring it is wrong exactly once, on a corpus whose size is a
    // multiple of the limit.
    assert_eq!(
        full["next"].as_str(),
        handles(&full).last().map(String::as_str),
        "a full page did not name the cursor to continue from"
    );

    let (_, beyond) = published(&state, "limit=10000&skip=1000000").await;
    assert!(
        handles(&beyond).is_empty(),
        "the control: a skip past the end really is an empty page"
    );
    assert!(
        beyond["next"].is_null(),
        "a short page still named a cursor, which sends a crawler round again forever"
    );
}
