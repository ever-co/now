// SPDX-License-Identifier: Apache-2.0
//! `/v1/stats` — the eight tiles, and the population each of them counts.
//!
//! # Why every tile counts the settled population
//!
//! `/stats` is the one page whose stated premise is that it cannot show a wrong number: *"what the
//! page discloses is what the database can prove"* (`apps/web/src/routes/stats.tsx`). A tile that
//! filters `status = 'done'` cannot keep that promise: `status` is written exactly once, as the
//! literal `'scheduled'` in `record_sale`, and nothing advances it, so no sale the product is
//! capable of making satisfies the predicate. Beside a tile that counts every row with no
//! predicate at all, two real purchases totalling $121 would render as
//!
//! > SLOTS DELIVERED **0** · HOURS DELIVERED **0.0** · TIME GMV **$0.00** · DISTINCT BUYERS **1**
//!
//! a buyer who had bought nothing, and D17.4's north-star figure ("hours settled through Ever Now —
//! the TPV equivalent") reading zero while money moved.
//!
//! So every assertion below is written against the SETTLED population — `settled_at IS NOT NULL`
//! and not refunded — and every one of them carries a control: a row `status = 'done'` would
//! count, or one it would miss.
//!
//! # Why the fixtures are SQL
//!
//! The auction engine's own write path is covered in `crates/plugins/auction`. The question here
//! is what the HTTP surface REPORTS for a given database state, so the state is set directly and
//! varied one column at a time — which is what lets "settled" and "refunded" be the same row
//! differing only in the column the rule is about.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::LazyLock;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — /v1/stats is the \
             transparency page's only source and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for (schema, migrations) in [
        ("p_auction", ever_now_plugin_auction::MIGRATIONS),
        ("p_ranks", ever_now_plugin_ranks::MIGRATIONS),
    ] {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("plugin migrations");
    }
    Some(pool)
}

/// Serialises the tests in this file against each other.
///
/// # 🔴 Why an aggregate test needs a lock, learned the hard way
///
/// Every assertion here is a BEFORE/AFTER delta on a global aggregate — `/v1/stats` counts the
/// whole `p_auction.slot` table, so "this row moved the tile by exactly one" is only true while
/// nothing else writes a slot between the two reads. `cargo test` runs the tests inside one
/// binary on parallel threads, so the four tests below were each other's interference: CI failed
/// on `buyers must not move for money that has not settled` and `buyers must not count a refunded
/// sale`, both of them true statements about the row under test and both of them measuring a
/// DIFFERENT test's settled sale landing in between.
///
/// The lock is the honest fix. The tempting one is to relax the assertions to `>=`, and it is
/// exactly wrong: a lower bound still passes while the tile it guards is stuck at zero, which is
/// the precise defect this whole file exists to catch. Keep the equality; remove the interference.
///
/// Cross-BINARY interference needs no lock — `cargo test` runs one test target at a time — but if
/// this repository ever moves to a parallel runner, these tests need their own database rather
/// than a wider lock, and this comment is where that decision starts.
static STATS_SERIAL: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

fn unique(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", Ulid::new())
}

/// A listed seller.
async fn list_seller(conn: &mut PgConnection, seller: &str) {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("listing");
}

/// One slot, stated exactly: a status, a gate, and whether its money settled.
///
/// `status` and `settled_at` are separate arguments on purpose — the whole defect was one column
/// standing in for the other, and a fixture that could not tell them apart could not catch it.
struct Slot<'a> {
    /// The listed seller.
    seller: &'a str,
    /// The buyer who paid.
    buyer: &'a str,
    /// `scheduled` | `running` | `done` | `moved` — a statement about DELIVERY.
    status: &'a str,
    /// `none` | `pending` | `released` | `disputed` | `refunded` — where the money stands.
    release_state: &'a str,
    /// Whether this sale's money reached the seller (`settled_at`).
    settled: bool,
    /// Bid plus the buyer fee, in minor units.
    charged_minor: i64,
    /// The currency the charge is denominated in.
    currency: &'a str,
}

/// Writes one [`Slot`], returning its id.
async fn slot(conn: &mut PgConnection, spec: &Slot<'_>) -> String {
    let Slot {
        seller,
        buyer,
        status,
        release_state,
        settled,
        charged_minor,
        currency,
    } = *spec;
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, capture_ref, charged_minor, settled_at)
         VALUES ($1, $2, $3, $4, $5, now() - interval '3 hours', now() - interval '2 hours',
                 $6, $7, $8, $4,
                 CASE WHEN $9 THEN now() - interval '2 hours' ELSE NULL END)",
    )
    .bind(&id)
    .bind(seller)
    .bind(buyer)
    .bind(charged_minor)
    .bind(currency)
    .bind(status)
    .bind(release_state)
    .bind(unique("cap"))
    .bind(settled)
    .execute(&mut *conn)
    .await
    .expect("slot");
    id
}

/// `GET /v1/stats`, decoded.
async fn read_stats(pool: &PgPool) -> Value {
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    let response = router(state)
        .oneshot(
            Request::builder()
                .uri("/v1/stats")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK, "/v1/stats must answer");
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    serde_json::from_slice(&bytes).expect("json")
}

fn n(stats: &Value, key: &str) -> i64 {
    stats
        .get(key)
        .and_then(Value::as_i64)
        .unwrap_or_else(|| panic!("/v1/stats is missing `{key}`"))
}

/// The demand pair cannot disagree, and the delivery pair cannot freeze.
///
/// One settled sale must move all four tiles together. Under a `status = 'done'` predicate this
/// sale would move `buyers` to 1 and leave the other three at 0 — the exact contradiction a
/// stranger reads off the page as evidence that the page is lying.
#[tokio::test]
async fn a_settled_sale_moves_every_tile_it_belongs_to() {
    let Some(pool) = pool().await else { return };
    // Held for the whole test: the delta below is only meaningful while nothing else writes a
    // slot between this test's two reads of the global aggregate.
    let _serial = STATS_SERIAL.lock().await;
    let mut conn = pool.acquire().await.expect("connection");
    let seller = unique("stats-seller");
    let buyer = unique("stats-buyer");
    list_seller(&mut conn, &seller).await;

    let before = read_stats(&pool).await;

    // A real sale, written the only way production writes one: `status = 'scheduled'`, money
    // settled at close because this lane is not escrowed.
    slot(
        &mut conn,
        &Slot {
            seller: &seller,
            buyer: &buyer,
            status: "scheduled",
            release_state: "none",
            settled: true,
            charged_minor: 9_975,
            currency: "USD",
        },
    )
    .await;

    let after = read_stats(&pool).await;
    assert_eq!(
        n(&after, "buyers") - n(&before, "buyers"),
        1,
        "the buyer who paid must be counted"
    );
    assert_eq!(
        n(&after, "slots_delivered") - n(&before, "slots_delivered"),
        1,
        "the slot they paid for must be counted — this read 0 while `buyers` read 1"
    );
    assert_eq!(
        n(&after, "seconds_delivered") - n(&before, "seconds_delivered"),
        3_600,
        "one hour sold"
    );
    assert_eq!(
        n(&after, "time_gmv_minor") - n(&before, "time_gmv_minor"),
        9_975,
        "the charge is what changed hands; a $0.00 GMV beside a non-zero buyer count is the defect"
    );
}

/// Control one: `status = 'done'` alone proves nothing, and money that never settled is not GMV.
///
/// This is the row `status = 'done'` counts and the settled predicate must not. It is also the
/// row the seeder writes, which is why a `status` filter looks right in every demo: seeded history
/// satisfies `status = 'done'` and no real sale ever can.
#[tokio::test]
async fn an_unsettled_slot_counts_nowhere_however_its_status_reads() {
    let Some(pool) = pool().await else { return };
    // Held for the whole test: the delta below is only meaningful while nothing else writes a
    // slot between this test's two reads of the global aggregate.
    let _serial = STATS_SERIAL.lock().await;
    let mut conn = pool.acquire().await.expect("connection");
    let seller = unique("stats-seller");
    let buyer = unique("stats-buyer");
    list_seller(&mut conn, &seller).await;

    let before = read_stats(&pool).await;
    // Escrow still pending: the buyer paid, but this money is not the seller's and may never be.
    slot(
        &mut conn,
        &Slot {
            seller: &seller,
            buyer: &buyer,
            status: "done",
            release_state: "pending",
            settled: false,
            charged_minor: 9_975,
            currency: "USD",
        },
    )
    .await;
    let after = read_stats(&pool).await;

    for key in [
        "buyers",
        "slots_delivered",
        "seconds_delivered",
        "time_gmv_minor",
    ] {
        assert_eq!(
            n(&after, key),
            n(&before, key),
            "`{key}` must not move for money that has not settled — even at status 'done'"
        );
    }

    // The control on the control: the identical row, settled, DOES move them. Without this the
    // assertion above would pass just as happily if the endpoint had stopped counting entirely.
    slot(
        &mut conn,
        &Slot {
            seller: &seller,
            buyer: &buyer,
            status: "done",
            release_state: "released",
            settled: true,
            charged_minor: 9_975,
            currency: "USD",
        },
    )
    .await;
    let settled = read_stats(&pool).await;
    assert_eq!(
        n(&settled, "slots_delivered") - n(&before, "slots_delivered"),
        1,
        "the same row, settled, must count — the silence above is about settlement, not about \
         the endpoint having stopped reading the table"
    );
}

/// Control two: a refund is money that came back, and it comes back out of every tile.
///
/// A fully refunded market must read 0 buyers and $0.00 — never 1 buyer and $0.00, which is the
/// shape of the original contradiction wearing different clothes.
#[tokio::test]
async fn a_refunded_sale_counts_in_no_tile() {
    let Some(pool) = pool().await else { return };
    // Held for the whole test: the delta below is only meaningful while nothing else writes a
    // slot between this test's two reads of the global aggregate.
    let _serial = STATS_SERIAL.lock().await;
    let mut conn = pool.acquire().await.expect("connection");
    let seller = unique("stats-seller");
    let buyer = unique("stats-buyer");
    list_seller(&mut conn, &seller).await;

    let before = read_stats(&pool).await;
    // Settled and then unwound: the stamp survives, the gate says the money went back.
    slot(
        &mut conn,
        &Slot {
            seller: &seller,
            buyer: &buyer,
            status: "scheduled",
            release_state: "refunded",
            settled: true,
            charged_minor: 9_975,
            currency: "USD",
        },
    )
    .await;
    let after = read_stats(&pool).await;

    for key in [
        "buyers",
        "slots_delivered",
        "seconds_delivered",
        "time_gmv_minor",
    ] {
        assert_eq!(
            n(&after, key),
            n(&before, key),
            "`{key}` must not count a refunded sale"
        );
    }
}

/// The money tiles are labelled `USD`, so they must sum USD.
///
/// The response hardcodes `"currency": "USD"` beside a scalar. Summing minor units across
/// currencies under that label is a wrong number wearing a correct one — 100 of something is not
/// $1.00 — so the sum is filtered to the currency the label names. USD is the only currency at
/// MVP (D72 §2.4); the per-currency map lands with the non-USD launch, and this test is what will
/// fail loudly the day a second currency is written before that map exists.
#[tokio::test]
async fn gmv_sums_only_the_currency_its_label_names() {
    let Some(pool) = pool().await else { return };
    // Held for the whole test: the delta below is only meaningful while nothing else writes a
    // slot between this test's two reads of the global aggregate.
    let _serial = STATS_SERIAL.lock().await;
    let mut conn = pool.acquire().await.expect("connection");
    let seller = unique("stats-seller");
    let buyer = unique("stats-buyer");
    list_seller(&mut conn, &seller).await;

    let before = read_stats(&pool).await;
    slot(
        &mut conn,
        &Slot {
            seller: &seller,
            buyer: &buyer,
            status: "scheduled",
            release_state: "none",
            settled: true,
            charged_minor: 5_000,
            currency: "EUR",
        },
    )
    .await;
    let after = read_stats(&pool).await;

    assert_eq!(
        after.get("currency").and_then(Value::as_str),
        Some("USD"),
        "the tile states its currency"
    );
    assert_eq!(
        n(&after, "time_gmv_minor"),
        n(&before, "time_gmv_minor"),
        "a EUR sale must not be added to a total labelled USD"
    );
    // …but it is still a real sale, and the count tiles are currency-free.
    assert_eq!(
        n(&after, "slots_delivered") - n(&before, "slots_delivered"),
        1,
        "the count tiles have no currency and must still see it — otherwise the assertion above \
         would pass by the row being invisible everywhere"
    );
}
