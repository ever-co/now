// SPDX-License-Identifier: Apache-2.0
//! `GET /og/moment/{handle}.png` — offered only where money settled.
//!
//! # The pair is the test
//!
//! A moment card states a fact about money in a picture that outlives the page it came from, on a
//! network where nobody can check it. So the route refuses unless the seller has a slot that
//! **settled** and was **not refunded** — the same population `/v1/stats` counts as delivered.
//!
//! A test that only asserted the refusal would pass on a route that answered `404` for everybody,
//! including a route whose renderer had been broken for a month. So every refusal here is asserted
//! **beside a seller who differs in exactly one column** and gets a card: pending versus settled,
//! and settled versus refunded. One column apart is what makes the 404 evidence about settlement
//! rather than about the route being dead.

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
use ever_now_realtime::Hub;
use sqlx::PgPool;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — a card that states a \
             money fact must not have its settlement rule skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    // The plugin schemas these routes read. Applied here rather than inherited from whichever test
    // binary migrated the database first: inheriting them, every test here would fail at the
    // listing insert on a fresh database, and pass only when it happened to run after another
    // suite.
    for (schema, migrations) in [
        ("p_auction", ever_now_plugin_auction::MIGRATIONS),
        ("p_ranks", ever_now_plugin_ranks::MIGRATIONS),
        ("p_profiles", ever_now_plugin_profiles::MIGRATIONS),
    ] {
        apply_migrations(
            &pool,
            &ever_now_plugin_api::MigrationSet { schema, migrations },
        )
        .await
        .expect("plugin migrations");
    }
    Some(pool)
}

/// A handle nothing else in the suite holds, INSIDE the 30-character cap.
///
/// A full ULID is 26 characters, so `{label}-{ulid}` is over the cap for any label longer than
/// three — and an over-long handle is refused by `is_claimable_handle` before the route ever looks
/// at a slot, which reads as "no settled sale" and is not.
fn unique(label: &str) -> String {
    let tail = Ulid::new().to_string().to_lowercase();
    format!("{label}-{}", &tail[tail.len() - 12..])
}

/// A seller with one slot in the state described. `settled` and `refunded` are the two columns the
/// route reads; everything else is the same for every fixture here, which is the point.
async fn seller_with_slot(pool: &PgPool, label: &str, settled: bool, refunded: bool) -> String {
    let handle = unique(label);
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(Ulid::new().to_string())
        .bind(format!("{handle}@moment.test"))
        .bind(&handle)
        .execute(pool)
        .await
        .expect("account");
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, $2, $3, 'USD')
         ON CONFLICT (seller) DO NOTHING",
    )
    .bind(&handle)
    .bind(3_600_000_000_000i64)
    .bind(5_000i64)
    .execute(pool)
    .await
    .expect("listing");
    sqlx::query(
        "INSERT INTO p_auction.slot
           (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
            settled_at, release_state)
         VALUES ($1, $2, $3, $4, 'USD', now() - interval '3 hours', now() - interval '1 hour',
                 'done', $5, $6)",
    )
    .bind(Ulid::new().to_string())
    .bind(&handle)
    .bind(unique("mo-buy"))
    .bind(48_000i64)
    .bind(if settled {
        Some(time::OffsetDateTime::now_utc())
    } else {
        None
    })
    .bind(if refunded { "refunded" } else { "released" })
    .execute(pool)
    .await
    .expect("slot");
    handle
}

async fn card(pool: &PgPool, handle: &str) -> (StatusCode, Vec<u8>) {
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    let response = router(state)
        .oneshot(
            Request::builder()
                .uri(format!("/og/moment/{handle}.png"))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 22)
        .await
        .expect("body");
    (status, bytes.to_vec())
}

#[tokio::test]
async fn a_settled_sale_gets_a_card_and_a_pending_one_does_not() {
    let Some(pool) = pool().await else { return };

    let settled = seller_with_slot(&pool, "mo-set", true, false).await;
    let (status, bytes) = card(&pool, &settled).await;
    assert_eq!(status, StatusCode::OK, "a settled sale was refused a card");
    assert_eq!(
        bytes[..8],
        [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
        "the card is not a PNG"
    );
    assert!(bytes.len() > 5_000, "the card came back blank");

    // ONE COLUMN APART. Without this the 404 below would be evidence of nothing — a route that
    // always answered 404 would pass it, and so would a route whose renderer had stopped working.
    let pending = seller_with_slot(&pool, "mo-pen", false, false).await;
    let (status, _) = card(&pool, &pending).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a sale that has not settled was offered a card stating that it had"
    );
}

#[tokio::test]
async fn a_refunded_sale_is_not_a_moment() {
    let Some(pool) = pool().await else { return };

    // Settled AND refunded: the money moved and then came back, so there is nothing to post.
    let refunded = seller_with_slot(&pool, "mo-ref", true, true).await;
    let (status, _) = card(&pool, &refunded).await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a refunded sale was offered a card"
    );

    // The control, again one column apart.
    let kept = seller_with_slot(&pool, "mo-kep", true, false).await;
    let (status, _) = card(&pool, &kept).await;
    assert_eq!(status, StatusCode::OK, "{kept} settled and was refused");
}

#[tokio::test]
async fn a_name_nobody_holds_has_no_moment_either() {
    let Some(pool) = pool().await else { return };
    let (status, _) = card(&pool, &unique("mo-nob")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // And the `.png` spelling is load-bearing, exactly as it is for the other two cards.
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    let response = router(state)
        .oneshot(
            Request::builder()
                .uri("/og/moment/maya")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

/// A rank claim for `seller` on `tag` today, at `minor`.
async fn claim(pool: &PgPool, seller: &str, tag: &str, minor: i64) {
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, market, day, amount_minor, currency)
         VALUES ($1, $2, 'human', CURRENT_DATE, $3, 'USD')
         ON CONFLICT (seller, tag, locale, market, day)
         DO UPDATE SET amount_minor = EXCLUDED.amount_minor",
    )
    .bind(seller)
    .bind(tag)
    .bind(minor)
    .execute(pool)
    .await
    .expect("claim");
}

async fn get(pool: &PgPool, path: &str) -> StatusCode {
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    router(state)
        .oneshot(
            Request::builder()
                .uri(path)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response")
        .status()
}

#[tokio::test]
async fn the_tag_card_is_for_number_one_and_second_place_does_not_get_one() {
    let Some(pool) = pool().await else { return };
    let tag = unique("mc-tag");
    let top = seller_with_slot(&pool, "mo-top", true, false).await;
    let second = seller_with_slot(&pool, "mo-2nd", true, false).await;
    claim(&pool, &top, &tag, 9_000).await;
    claim(&pool, &second, &tag, 4_000).await;

    assert_eq!(
        get(&pool, &format!("/og/moment/{top}/tag.png")).await,
        StatusCode::OK,
        "the seller who outpaid everyone was refused a #1 card"
    );

    // THE CONTROL, and the whole reason this route has a query rather than a lookup: second place
    // must not get a card that says "#1". Same tag, same day, one column apart.
    assert_eq!(
        get(&pool, &format!("/og/moment/{second}/tag.png")).await,
        StatusCode::NOT_FOUND,
        "second place was offered a card saying it was first"
    );
}

#[tokio::test]
async fn a_tie_gives_both_sellers_a_card() {
    let Some(pool) = pool().await else { return };
    let tag = unique("mc-tie");
    let one = seller_with_slot(&pool, "mo-tie1", true, false).await;
    let two = seller_with_slot(&pool, "mo-tie2", true, false).await;
    claim(&pool, &one, &tag, 7_000).await;
    claim(&pool, &two, &tag, 7_000).await;

    // `>` and not `>=` on the rival: a tie is a tie, and the board's tie-break is a display order
    // rather than a fact about who paid more.
    assert_eq!(
        get(&pool, &format!("/og/moment/{one}/tag.png")).await,
        StatusCode::OK
    );
    assert_eq!(
        get(&pool, &format!("/og/moment/{two}/tag.png")).await,
        StatusCode::OK
    );
}

#[tokio::test]
async fn the_rate_card_needs_two_settled_sales_and_a_real_rise() {
    let Some(pool) = pool().await else { return };

    // One settled sale is not a rise — there is nothing to have risen from.
    let single = seller_with_slot(&pool, "mo-one", true, false).await;
    assert_eq!(
        get(&pool, &format!("/og/moment/{single}/rate.png")).await,
        StatusCode::NOT_FOUND,
        "one sale was described as a rate rising"
    );

    // Two, the newer higher: a rise.
    let risen = seller_with_slot(&pool, "mo-up", true, false).await;
    sqlx::query(
        "INSERT INTO p_auction.slot
           (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
            settled_at, release_state)
         VALUES ($1, $2, $3, $4, 'USD', now() - interval '9 hours', now() - interval '8 hours',
                 'done', now() - interval '8 hours', 'none')",
    )
    .bind(Ulid::new().to_string())
    .bind(&risen)
    .bind(unique("mo-buy"))
    .bind(20_000i64)
    .execute(&pool)
    .await
    .expect("older, cheaper sale");
    assert_eq!(
        get(&pool, &format!("/og/moment/{risen}/rate.png")).await,
        StatusCode::OK,
        "a genuine rise was refused"
    );

    // THE CONTROL: two sales at the SAME amount. "Rose" is the word on the card, so equal is not
    // a rise and the card does not get to round.
    let flat = seller_with_slot(&pool, "mo-flat", true, false).await;
    sqlx::query(
        "INSERT INTO p_auction.slot
           (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
            settled_at, release_state)
         VALUES ($1, $2, $3, 48000, 'USD', now() - interval '9 hours', now() - interval '8 hours',
                 'done', now() - interval '8 hours', 'none')",
    )
    .bind(Ulid::new().to_string())
    .bind(&flat)
    .bind(unique("mo-buy"))
    .execute(&pool)
    .await
    .expect("older sale at the same price");
    assert_eq!(
        get(&pool, &format!("/og/moment/{flat}/rate.png")).await,
        StatusCode::NOT_FOUND,
        "an unchanged rate was described as having risen"
    );
}
