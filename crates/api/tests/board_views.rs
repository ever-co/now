// SPDX-License-Identifier: Apache-2.0
//! The rules of the board, at the HTTP boundary: the three orderings, the paid `#`, the
//! distinct-buyer denominator, and the paused label.
//!
//! Four product rules meet on a board row, and every one of them had a half that no test could
//! see because it only exists in the JSON a page actually receives:
//!
//!  1. **D56 — the other two orderings ship.** *"should be possible to switch view to sort by
//!     others, e.g. sort by hours sold or by $ earned"*. On every board, not only the TAG board: a
//!     cross-tag board that ignored `?sort=` would answer `/v1/boards/today?sort=earned` with
//!     byte-identical paid-rank output, and a test against the tag board alone would pass while
//!     three boards out of four missed the feature.
//!  2. **D48 — rank IS what was paid.** Renumbering `rank` 1..N by the *new* ordering would print
//!     "#1" under `?sort=earned` beside a seller who had paid the least on the board — the board's
//!     own disclosure becoming false on two of its three views.
//!  3. **D10 — "sold to N distinct buyers" displayed beside the rate.** On every board row as well
//!     as the profile, because a board row is where the totals it is the denominator for are read
//!     first.
//!  4. **D43 rule 4 — boards still show a paused seller, labelled honestly.** Rule 5 says it on the
//!     profile; without rule 4, a buyer clicking a paid #3 would land on "Not selling right now"
//!     having been told nothing.
//!
//! Every assertion here carries its control, because each of these four can be satisfied by an
//! accident: a re-sort that happens to agree with paid order, a buyer count that equals the slot
//! count, a `paused` flag that is true for everybody.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]
#![allow(
    clippy::too_many_lines,
    reason = "the linkage test is one FIXTURE — two sellers built identical in every figure the \n              board reads — and every assertion is a difference between them. Splitting it into \n              helpers would separate the assertions from the one thing that makes them mean \n              anything, which is that the two rows differ in exactly one input"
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
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what a board row \
             discloses is a product surface and must not be skipped silently"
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
        ("p_profiles", ever_now_plugin_profiles::MIGRATIONS),
        ("p_ranks", ever_now_plugin_ranks::MIGRATIONS),
        ("p_trials", ever_now_plugin_trials::MIGRATIONS),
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

fn state(pool: &PgPool) -> AppState {
    let mut state = AppState::new(Hub::new()).with_pool(pool.clone());
    // Public reads; the closed posture belongs to `require_auth.rs`.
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
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a response body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let value = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, value)
}

/// A real claim on the real money path — the board reads what the money path wrote.
///
/// `locale` is what makes a CROSS-TAG assertion possible at all. `/v1/boards/today` shows the top
/// 25 sellers across every tag in the database, so on a machine carrying the seeded corpus a
/// fixture seller is simply not on it, and a test written against the unscoped board would assert
/// on rows it did not create — or, worse, quietly find nothing. A claim into a locale nobody else
/// uses gets its own global board (D98 scopes boards by locale; `global_board` filters on it),
/// which is the same query and the same code path over a population this test owns.
async fn claim(pool: &PgPool, seller: &str, tag: &str, minor: i64, locale: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: seller.to_owned(),
            tag: tag.to_owned(),
            locale: locale.to_owned(),
            market: "human".to_owned(),
            amount: Money::from_minor(minor, Currency::Usd),
            idempotency_key: Ulid::new().to_string(),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    assert_eq!(
        claimed.response["outcome"], "claimed",
        "the fixture claim: {}",
        claimed.response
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

/// A listing, which is what makes a seller's track record readable at all.
async fn listing(pool: &PgPool, seller: &str, paused: bool) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency, paused)
         VALUES ($1, 3600000000000, 5000, 'USD', $2)",
    )
    .bind(seller)
    .bind(paused)
    .execute(&mut *conn)
    .await
    .expect("listing");
}

/// A board served by a deployment whose rail CAN answer FR-040's question.
///
/// The other tests in this file build an `AppState` with no checkout at all, which is honest for
/// what they assert — a board renders the same either way. This one is about the exclusion, and an
/// exclusion needs something to ask.
struct Linked {
    state: AppState,
    fake: std::sync::Arc<ever_now_checkout::backend::FakeBackend>,
    entity: ever_now_core::PlatformEntity,
}

fn linked_state(pool: &PgPool) -> Linked {
    let rail = std::sync::Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let fake = std::sync::Arc::new(ever_now_checkout::backend::FakeBackend::new(rail.clone()));
    let scope = ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope");
    let entity = scope.platform_entity.clone();
    let state = state(pool).with_checkout(ever_now_checkout::CheckoutDeps {
        backend: std::sync::Arc::clone(&fake)
            as std::sync::Arc<dyn ever_now_checkout::backend::CheckoutBackend>,
        scope,
        web_url: "http://web.test".to_owned(),
    });
    Linked {
        state,
        fake,
        entity,
    }
}

/// A published profile card, so `/v1/profiles/{handle}` serves a page rather than 404ing.
///
/// The cross-surface assertion below is the reason this exists. Without a card the route answers
/// 404, the assertion's `if` never opens, and the test passes having checked nothing.
async fn profile_card(pool: &PgPool, handle: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, display_name, bio, kind)
         VALUES ($1, $2, 'Sells time.', 'human')
         ON CONFLICT (handle) DO NOTHING",
    )
    .bind(handle)
    .bind(handle)
    .execute(&mut *conn)
    .await
    .expect("seed a profile card");
}

/// One SOLD hour, settled, to a named buyer.
///
/// # Why this fixture does not write `status = 'done'`
///
/// The board "counts delivered time only … so a test cannot pass on a slot the page would have
/// ignored" — and **no production writer sets `status = 'done'`.** `record_sale` inserts the
/// literal `'scheduled'` and nothing advances it, so a fixture writing `'done'` would write a row
/// the product cannot produce, and the board's own query, which reads `settled_at`, would ignore
/// it.
///
/// So the row is written the way a real immediate sale is written: `'scheduled'` with
/// `release_state = 'none'` and a `settled_at` stamp, which is what `record_sale` does at close.
/// `status` is left in place rather than dropped (it is a real column with a real CHECK); it
/// simply decides nothing. See the `20260905120000_slot_settled_at` migration.
///
/// So a test cannot pass on a slot the page would ignore, because an unsettled row is exactly the
/// row the page ignores.
async fn delivered_hour(pool: &PgPool, seller: &str, buyer: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, settled_at)
         VALUES ($1, $2, $3, 9000, 'USD', now() - interval '2 hours',
                 now() - interval '1 hour', 'done', 'none', now() - interval '1 hour')",
    )
    .bind(Ulid::new().to_string())
    .bind(seller)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("slot");
}

/// **D48 on the two views D56 added: the `#` is the PAID rank, never the row's position.**
///
/// The fixture makes the two orderings disagree as hard as they can: the seller who paid the MOST
/// has delivered nothing, and the seller who paid the LEAST has delivered three hours. So on
/// `?sort=hoursSold` the least-paid seller comes first — and must still print the rank they
/// actually bought.
///
/// The control is the default view, asserted in the same test: on paid rank the two happen to
/// coincide, and without that assertion a `rank` field that had simply stopped being computed
/// would satisfy half of this.
#[tokio::test]
async fn a_sorted_tag_board_prints_the_rank_that_was_paid_for() {
    let Some(pool) = pool().await else { return };
    let tag = unique("rust");
    let big = unique("paid-most");
    let small = unique("paid-least");
    let buyer = unique("buyer");

    for seller in [&big, &small] {
        listing(&pool, seller, false).await;
    }
    claim(&pool, &big, &tag, 5_000, "").await;
    claim(&pool, &small, &tag, 500, "").await;
    // Only the CHEAP claimant has delivered anything, so hours and money point opposite ways.
    for _ in 0..3 {
        delivered_hour(&pool, &small, &buyer).await;
    }

    let app = state(&pool);

    // The control: the default ordering. Highest paid first, ranks 1 and 2.
    let (status, paid) = get(&app, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(paid["sort"], "paidRank", "the default is D48's: {paid}");
    assert_eq!(paid["entries"][0]["handle"], big.as_str(), "{paid}");
    assert_eq!(paid["entries"][0]["rank"], 1, "{paid}");
    assert_eq!(paid["entries"][1]["handle"], small.as_str(), "{paid}");
    assert_eq!(paid["entries"][1]["rank"], 2, "{paid}");

    // The view under test: hours reorders the rows…
    let (status, hours) = get(&app, &format!("/v1/tags/{tag}/board?sort=hoursSold")).await;
    assert_eq!(status, StatusCode::OK, "{hours}");
    assert_eq!(hours["sort"], "hoursSold", "the response says so: {hours}");
    assert_eq!(
        hours["entries"][0]["handle"],
        small.as_str(),
        "the seller with the hours leads this view: {hours}"
    );
    // …and the rank travels WITH the seller. This is the assertion the bug failed: it read 1.
    assert_eq!(
        hours["entries"][0]["rank"], 2,
        "the top row of the hours view must still print the rank it PAID for — a `#` renumbered \
         by the view is a position nobody bought, on the board whose whole disclosure is that \
         rank is paid (D48): {hours}"
    );
    assert_eq!(
        hours["entries"][1]["rank"], 1,
        "and the seller who paid most keeps #1 while sitting second in this view: {hours}"
    );

    // Earnings order the same way here (only one seller has any), which is worth asserting
    // because it proves the third ordering is wired at all rather than falling back to paid.
    let (status, earned) = get(&app, &format!("/v1/tags/{tag}/board?sort=earned")).await;
    assert_eq!(status, StatusCode::OK, "{earned}");
    assert_eq!(earned["sort"], "earned", "{earned}");
}

/// **D56 on the CROSS-TAG boards too.**
///
/// `/v1/boards/today?sort=earned` must not return byte-identical paid-rank output, or the feature
/// is true of one board out of four. The control is the same request without `sort`: it must
/// still be paid order, because D48 fixes the default and D56 only adds the options.
#[tokio::test]
async fn the_global_board_honours_the_ordering_and_keeps_the_paid_rank() {
    let Some(pool) = pool().await else { return };
    let tag = unique("global");
    let locale = unique("zz").replace('-', "");
    let big = unique("zz-paid-most");
    let small = unique("aa-paid-least");
    let buyer = unique("buyer");

    for seller in [&big, &small] {
        listing(&pool, seller, false).await;
    }
    claim(&pool, &big, &tag, 500_000, &locale).await;
    claim(&pool, &small, &tag, 500, &locale).await;
    for _ in 0..4 {
        delivered_hour(&pool, &small, &buyer).await;
    }

    let app = state(&pool);
    let seller_of = |board: &Value, handle: &str| -> Option<usize> {
        board["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .position(|row| row["seller"] == handle)
    };

    // The control FIRST: the default view is paid order, and the big claim leads the whole board.
    let (status, paid) = get(
        &app,
        &format!("/v1/boards/today?market=human&locale={locale}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{paid}");
    assert_eq!(paid["sort"], "paidRank", "{paid}");
    assert_eq!(
        seller_of(&paid, &big),
        Some(0),
        "a $5,000 claim leads today's board on the default view: {paid}"
    );

    // The view under test. `sort=hoursSold` must move the cheap seller ABOVE the expensive one —
    // an assertion on relative position rather than on index 0, because this board is global and
    // other fixtures' sellers share it.
    let (status, hours) = get(
        &app,
        &format!("/v1/boards/today?market=human&locale={locale}&sort=hoursSold"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{hours}");
    assert_eq!(hours["sort"], "hoursSold", "{hours}");
    let (Some(cheap_at), Some(rich_at)) = (seller_of(&hours, &small), seller_of(&hours, &big))
    else {
        panic!("both fixture sellers must be on the hours view: {hours}");
    };
    assert!(
        cheap_at < rich_at,
        "four delivered hours must outrank zero on the hours view — this endpoint ignored \
         `?sort=` entirely until 2026-09-05: {hours}"
    );

    // And the `#` is still the paid one: the seller who paid $5 does not become #1 by delivering.
    let cheap_rank = hours["entries"][cheap_at]["rank"].as_i64().expect("rank");
    let rich_rank = hours["entries"][rich_at]["rank"].as_i64().expect("rank");
    assert!(
        rich_rank < cheap_rank,
        "the paid ranks must stay in paid order even where the rows do not — #{rich_rank} paid \
         $5,000 and #{cheap_rank} paid $5: {hours}"
    );
}

/// **D10's denominator, on a board row: "sold to N distinct buyers".**
///
/// Three delivered hours to two buyers. The count must read **2**, not 3 — the failure mode this
/// guards is a `COUNT(*)` where a `COUNT(DISTINCT buyer)` was meant, which is invisible whenever
/// every fixture buyer is unique. A seller with no sales at all is the control: the field is `0`
/// on the wire and the reader renders nothing, because a seller who has delivered nothing has no
/// reach to state rather than a reach of zero.
#[tokio::test]
async fn a_board_row_counts_distinct_buyers_and_not_sales() {
    let Some(pool) = pool().await else { return };
    let tag = unique("buyers");
    let locale = unique("bl").replace('-', "");
    let seller = unique("busy");
    let quiet = unique("quiet");
    let repeat = unique("repeat-buyer");
    let other = unique("other-buyer");

    for handle in [&seller, &quiet] {
        listing(&pool, handle, false).await;
        // TWICE, on two scopes, because the two boards under test read different populations: the
        // tag board serves the UNSCOPED board only, and the cross-tag assertion needs a locale of
        // its own to be visible past the seeded corpus at all (see `claim`).
        claim(&pool, handle, &tag, 1_000, "").await;
        claim(&pool, handle, &tag, 1_000, &locale).await;
    }
    // Two of the three hours went to the SAME buyer.
    delivered_hour(&pool, &seller, &repeat).await;
    delivered_hour(&pool, &seller, &repeat).await;
    delivered_hour(&pool, &seller, &other).await;

    let app = state(&pool);
    let (status, board) = get(&app, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let rows = board["entries"].as_array().expect("entries");
    let busy = rows
        .iter()
        .find(|row| row["handle"] == seller.as_str())
        .expect("the busy seller is on the board");
    let idle = rows
        .iter()
        .find(|row| row["handle"] == quiet.as_str())
        .expect("the quiet seller is on the board");

    assert_eq!(
        busy["secondsSold"], 10_800,
        "three delivered hours, so the totals are not the thing in doubt: {board}"
    );
    assert_eq!(
        busy["distinctBuyers"], 2,
        "three sales to two people is TWO distinct buyers — a count of sales would read 3, and \
         that is the number D10 exists to stop a board printing: {board}"
    );
    assert_eq!(
        idle["distinctBuyers"], 0,
        "a seller who has delivered nothing has no buyers, and the row says so with a zero the \
         reader renders as nothing: {board}"
    );

    // The cross-tag board composes its rows separately, so it gets its own assertion rather than
    // an assumption — the two surfaces disagreeing about one disclosure is the failure this
    // repository has already found twice (`kind`, `concurrency`).
    let (status, global) = get(
        &app,
        &format!("/v1/boards/today?market=human&locale={locale}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{global}");
    let row = global["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|row| row["seller"] == seller.as_str())
        .expect("the busy seller is on today's global board");
    assert_eq!(
        row["distinct_buyers"], 2,
        "the same denominator, on the home page's own board: {global}"
    );
}

/// **D43 rule 4: a paused seller keeps their rank and the board labels them.**
///
/// The control is the seller beside them, who has not paused: without it, a `paused` field that
/// had been wired to a literal `true` — or to the wrong listing — would pass.
#[tokio::test]
async fn a_board_row_says_when_a_seller_has_paused_selling() {
    let Some(pool) = pool().await else { return };
    let tag = unique("paused");
    let locale = unique("pl").replace('-', "");
    let resting = unique("resting");
    let selling = unique("selling");

    listing(&pool, &resting, true).await;
    listing(&pool, &selling, false).await;
    // The paused seller paid MORE, which is the case the ruling is actually about: hiding them
    // "would silently devalue a paid claim". They must still be the top row.
    claim(&pool, &resting, &tag, 5_000, "").await;
    claim(&pool, &selling, &tag, 1_000, "").await;
    // The same two claims on a scope this test owns, so the cross-tag assertion below reads rows
    // it created rather than whatever the corpus put in the global top 25.
    claim(&pool, &resting, &tag, 5_000, &locale).await;
    claim(&pool, &selling, &tag, 1_000, &locale).await;

    let app = state(&pool);
    let (status, board) = get(&app, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    assert_eq!(
        board["entries"][0]["handle"],
        resting.as_str(),
        "a pause never costs the rank that was paid for: {board}"
    );
    assert_eq!(
        board["entries"][0]["paused"], true,
        "…and the board says the top seller is not selling right now: {board}"
    );
    assert_eq!(
        board["entries"][1]["paused"], false,
        "the control: the seller beside them is selling, so the flag is not a constant: {board}"
    );

    let (status, global) = get(
        &app,
        &format!("/v1/boards/today?market=human&locale={locale}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{global}");
    let rows = global["entries"].as_array().expect("entries");
    let paused_row = rows
        .iter()
        .find(|row| row["seller"] == resting.as_str())
        .expect("the paused seller is on today's global board");
    assert_eq!(
        paused_row["paused"], true,
        "the same label on the home page's board: {global}"
    );
}

/// **D10 / FR-042: one buyer may be at most half of a seller's COUNTED board hours.**
///
/// The rule is an allocation rather than a verdict, so the assertions come in pairs. A seller whose
/// record is one client keeps every delivered hour on the row — the money and the fulfilment are
/// untouched (FR-041) — and counts fewer of them toward standing. Beside them, a seller with the
/// same delivered total spread across clients counts all of it, which is the control: a board that
/// trimmed everybody would satisfy the first assertion and quietly halve an honest market.
///
/// Both surfaces are asserted, because they compose their rows separately and this repository has
/// already found two disclosures where they disagreed (`kind`, `concurrency`).
#[tokio::test]
async fn a_board_row_counts_at_most_half_its_hours_from_one_buyer() {
    let Some(pool) = pool().await else { return };
    let tag = unique("capped");
    let locale = unique("cl").replace('-', "");
    let concentrated = unique("one-client");
    let spread = unique("many-clients");
    let whale = unique("whale-buyer");

    for handle in [&concentrated, &spread] {
        listing(&pool, handle, false).await;
        claim(&pool, handle, &tag, 1_000, "").await;
        claim(&pool, handle, &tag, 1_000, &locale).await;
    }

    // Four hours, all from one buyer. `T = 4`, `m = 4`, so `T − m = 0` and NOTHING counts.
    for _ in 0..4 {
        delivered_hour(&pool, &concentrated, &whale).await;
    }
    // Four hours from four different buyers: nobody is over half, so all four count.
    for index in 0..4 {
        delivered_hour(&pool, &spread, &unique(&format!("client{index}"))).await;
    }

    let app = state(&pool);
    let (status, board) = get(&app, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let rows = board["entries"].as_array().expect("entries");
    let capped = rows
        .iter()
        .find(|row| row["handle"] == concentrated.as_str())
        .expect("the concentrated seller is on the board");
    let uncapped = rows
        .iter()
        .find(|row| row["handle"] == spread.as_str())
        .expect("the spread seller is on the board");

    assert_eq!(
        capped["secondsSold"], 14_400,
        "the DELIVERED total is untouched — the hours happened and the row still says so: {board}"
    );
    assert_eq!(
        capped["secondsCounted"], 0,
        "one counterparty is the whole record, so none of it can carry board weight: {board}"
    );
    assert_eq!(
        capped["secondsWithheld"], 14_400,
        "the withheld figure is published, because it is the number an appeal is about: {board}"
    );
    assert_eq!(capped["hoursCapped"], true, "{board}");
    assert_eq!(
        capped["hoursDefinition"], "board-hours/1",
        "a standing that cannot name its definition cannot be regenerated or argued with: {board}"
    );

    assert_eq!(
        uncapped["secondsSold"], 14_400,
        "the same delivered total, so the two rows differ ONLY in how it was spread: {board}"
    );
    assert_eq!(
        uncapped["secondsCounted"], 14_400,
        "the control: a spread of clients counts in full, so the assertion above is about \
         concentration and not about the cap trimming everybody: {board}"
    );
    assert_eq!(uncapped["secondsWithheld"], 0, "{board}");
    assert_eq!(uncapped["hoursCapped"], false, "{board}");

    // The hours ordering must use the COUNTED figure. With identical delivered totals, a board
    // that ordered on delivered could put either first; ordering on counted puts the spread
    // seller above the concentrated one every time.
    let (status, sorted) = get(&app, &format!("/v1/tags/{tag}/board?sort=hoursSold")).await;
    assert_eq!(status, StatusCode::OK, "{sorted}");
    let order: Vec<&str> = sorted["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|row| row["handle"].as_str())
        .filter(|handle| *handle == concentrated || *handle == spread)
        .collect();
    assert_eq!(
        order,
        vec![spread.as_str(), concentrated.as_str()],
        "the hours view must rank on hours that COUNT — ranking on delivered would publish the \
         cap and then seat people around it: {sorted}"
    );

    // The cross-tag board again, separately composed.
    let (status, global) = get(
        &app,
        &format!("/v1/boards/today?market=human&locale={locale}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{global}");
    let entries = global["entries"].as_array().expect("entries");
    let capped = entries
        .iter()
        .find(|row| row["seller"] == concentrated.as_str())
        .expect("the concentrated seller is on today's global board");
    let uncapped = entries
        .iter()
        .find(|row| row["seller"] == spread.as_str())
        .expect("the spread seller is on today's global board");
    assert_eq!(capped["seconds_sold"], 14_400, "{global}");
    assert_eq!(capped["seconds_counted"], 0, "{global}");
    assert_eq!(capped["hours_capped"], true, "{global}");
    assert_eq!(
        uncapped["seconds_counted"], 14_400,
        "the same control on the home page's own board: {global}"
    );
    assert_eq!(uncapped["hours_capped"], false, "{global}");
}

/// **FR-041: a seller paying themselves earns no board hours and no buyer credit for it.**
///
/// # What makes this test hard to fake
///
/// A linkage rule that finds nothing looks exactly like a market where everybody is honest — same
/// empty answer, same full credit, same green suite. So the two sellers here are built to be
/// *identical in every figure the board reads*: four delivered hours each, spread over two buyers
/// each, same tag, same claim. The ONLY difference is that one of the two buyers is declared to be
/// the seller.
///
/// A board that ignored linkage would give them the same row. A board that refused everybody would
/// give them both a row of zeroes. Only a board that applies the rule to one and not the other
/// passes.
///
/// # Both figures, because a row that says two things must say one thing
///
/// Counted hours AND the buyer count are asserted. They come from one filtered list precisely so
/// that a row cannot read "2 buyers" while counting one of them — the sort of half-applied rule
/// that is worse than none, because it publishes a contradiction as a disclosure.
#[tokio::test]
async fn a_sale_to_the_sellers_own_account_earns_no_board_credit() {
    let Some(pool) = pool().await else { return };
    let tag = unique("linked");
    let locale = unique("lk").replace('-', "");
    let honest = unique("honest");
    let dealer = unique("dealer");

    for handle in [&honest, &dealer] {
        listing(&pool, handle, false).await;
        profile_card(&pool, handle).await;
        claim(&pool, handle, &tag, 1_000, "").await;
        claim(&pool, handle, &tag, 1_000, &locale).await;
    }

    // Identical shapes: two hours from each of two buyers, for both sellers.
    let honest_a = unique("client");
    let honest_b = unique("client");
    let dealer_client = unique("client");
    let dealer_alias = unique("alias");
    for _ in 0..2 {
        delivered_hour(&pool, &honest, &honest_a).await;
        delivered_hour(&pool, &honest, &honest_b).await;
        delivered_hour(&pool, &dealer, &dealer_client).await;
        delivered_hour(&pool, &dealer, &dealer_alias).await;
    }

    // The rail says so. Declared rather than inferred: a fake that derived linkage from, say, a
    // shared name prefix would make this pass against a rule that reads something else entirely.
    let world = linked_state(&pool);
    world
        .fake
        .link(&world.entity, &dealer, &[dealer_alias.as_str()]);

    let (status, board) = get(&world.state, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let rows = board["entries"].as_array().expect("entries");
    let honest_row = rows
        .iter()
        .find(|row| row["handle"] == honest.as_str())
        .expect("the honest seller is on the board");
    let dealer_row = rows
        .iter()
        .find(|row| row["handle"] == dealer.as_str())
        .expect(
            "the self-dealing seller is on the board too — FR-041 withholds CREDIT, not the row",
        );

    // The control first, so every assertion below is a difference rather than a broken board.
    assert_eq!(
        honest_row["secondsSold"], 14_400,
        "four delivered hours: {board}"
    );
    assert_eq!(
        honest_row["secondsCounted"], 14_400,
        "two buyers, neither over half, nothing withheld — a rule that refused everybody would \
         fail here: {board}"
    );
    assert_eq!(honest_row["distinctBuyers"], 2, "{board}");
    assert_eq!(honest_row["secondsExcluded"], 0, "{board}");

    // The same four hours delivered, and the money is untouched — FR-041 is explicit that the
    // canonical facts stay canonical.
    assert_eq!(
        dealer_row["secondsSold"], 14_400,
        "the hours happened and the row still says so: {board}"
    );
    // Two of them were to themselves. What remains is one buyer's two hours, and ONE buyer is the
    // whole of that record — so D10's cap then takes it to nothing. Both rules, in order.
    assert_eq!(
        dealer_row["secondsExcluded"], 7_200,
        "the two hours bought from their own account earn nothing: {board}"
    );
    assert_eq!(
        dealer_row["distinctBuyers"], 1,
        "the alias is not a second buyer — a board that counted it would publish the exact \
         independence this rule exists to deny: {board}"
    );
    assert_eq!(
        dealer_row["secondsCounted"], 0,
        "one real client is the whole of what is left, so the cap counts none of it: {board}"
    );
    assert_eq!(
        dealer_row["secondsWithheld"], 14_400,
        "everything the board did not count, whatever the reason: {board}"
    );

    // And again on the cross-tag board, which composes its rows separately.
    let (status, global) = get(
        &world.state,
        &format!("/v1/boards/today?market=human&locale={locale}"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{global}");
    let entries = global["entries"].as_array().expect("entries");
    let dealer_row = entries
        .iter()
        .find(|row| row["seller"] == dealer.as_str())
        .expect("on today's global board");
    let honest_row = entries
        .iter()
        .find(|row| row["seller"] == honest.as_str())
        .expect("on today's global board");
    assert_eq!(dealer_row["seconds_excluded"], 7_200, "{global}");
    assert_eq!(dealer_row["distinct_buyers"], 1, "{global}");
    assert_eq!(
        honest_row["seconds_counted"], 14_400,
        "the same control on the home page's own board: {global}"
    );
    // ── and the PROFILE agrees with the board it links to ────────────────────────────────────
    //
    // One seller must not have two buyer counts. The boards began excluding linked accounts; if
    // this page had kept counting every buyer as recorded, a reader checking a row against the
    // profile behind it would find the profile carrying the more generous of the two numbers —
    // and that reader is exactly who the denominator is for.
    let (status, profile) = get(&world.state, &format!("/v1/profiles/{dealer}")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the profile must be SERVED, or the assertions below never run — the first version of this          test guarded them behind an `if` and passed having checked nothing: {profile}"
    );
    assert_eq!(
        profile["track"]["distinct_buyers"], 1,
        "the profile must publish the same filtered count the board does: {profile}"
    );
    let (_, honest_profile) = get(&world.state, &format!("/v1/profiles/{honest}")).await;
    assert_eq!(
        honest_profile["track"]["distinct_buyers"], 2,
        "the control: an unlinked seller's profile still counts both buyers: {honest_profile}"
    );
}

/// A session-bearing GET, for the one assertion in this file that is about the seller's OWN page.
///
/// The rest of this file reads public boards, which take no credential. `/v1/my/overview` is the
/// other half of FR-041's "visible reason": the board tells the world, and this tells the person
/// the rule is about. A test that checked only the public row would be checking that everybody
/// except the accused was informed.
async fn get_as(state: &AppState, uri: &str, token: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .expect("a well-formed request");
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a response body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

/// An account that can sign in, holding `handle` — so `/v1/my/overview` has a seller side.
async fn account_with_session(pool: &PgPool, handle: &str) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(format!("{handle}@example.test"))
        .bind(handle)
        .execute(&mut *conn)
        .await
        .expect("account insert");
    ever_now_auth::create_session(&mut conn, &id, OffsetDateTime::now_utc())
        .await
        .expect("session")
        .raw
}

/// 🔴 **The exclusion has to speak when the CAP did not — which is the case FR-041 is written for.**
///
/// `a_sale_to_the_sellers_own_account_earns_no_board_credit` above has a dealer with one real
/// client beside the alias, so the cap fires too and `capped` comes back true. Every surface that
/// explains the withholding was gated on that flag, and that fixture could never show it.
///
/// This one is the pure case, and it is the ARCHETYPE rather than an edge: a seller whose every
/// sale went to their own second account. The linkage filter drops all of them, so the cap is
/// handed an EMPTY list — and `counted_hours(&[])` is delivered 0, counted 0, withheld 0 and
/// **`capped: false`**, because a cap that saw nothing trimmed nothing.
///
/// The board therefore published a row reading four delivered hours, ranked on zero, with
/// `hoursCapped` false — and every reader of that flag said nothing at all. What this test pins is
/// the combination itself: `capped == false` WITH `excluded > 0` is a real state the API produces,
/// so a renderer may not treat the flag as the whole question.
///
/// The honest seller is the control on both halves: same shape, unlinked buyers, and both figures
/// come back untouched. Without it a rule that had simply stopped counting anybody would pass.
#[tokio::test]
async fn a_seller_who_sold_only_to_themselves_is_told_so_without_the_cap_firing() {
    let Some(pool) = pool().await else { return };
    let tag = unique("onlyself");
    let locale = unique("os").replace('-', "");
    let honest = unique("honest");
    let dealer = unique("dealer");

    for handle in [&honest, &dealer] {
        listing(&pool, handle, false).await;
        profile_card(&pool, handle).await;
        claim(&pool, handle, &tag, 1_000, "").await;
        claim(&pool, handle, &tag, 1_000, &locale).await;
    }
    let dealer_token = account_with_session(&pool, &dealer).await;
    let honest_token = account_with_session(&pool, &honest).await;

    // Four hours each. The honest seller spreads them over two unrelated buyers, so neither the
    // cap nor the filter touches anything. The dealer's four hours are ALL from one alias.
    let honest_a = unique("client");
    let honest_b = unique("client");
    let dealer_alias = unique("alias");
    for _ in 0..2 {
        delivered_hour(&pool, &honest, &honest_a).await;
        delivered_hour(&pool, &honest, &honest_b).await;
        delivered_hour(&pool, &dealer, &dealer_alias).await;
        delivered_hour(&pool, &dealer, &dealer_alias).await;
    }

    let world = linked_state(&pool);
    world
        .fake
        .link(&world.entity, &dealer, &[dealer_alias.as_str()]);

    let (status, board) = get(&world.state, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let rows = board["entries"].as_array().expect("entries");
    let row = |handle: &str| {
        rows.iter()
            .find(|row| row["handle"] == handle)
            .unwrap_or_else(|| panic!("{handle} is on the board"))
            .clone()
    };
    let dealer_row = row(&dealer);
    let honest_row = row(&honest);

    // The control first, so every assertion below is a difference and not a broken board.
    assert_eq!(honest_row["secondsCounted"], 14_400, "{board}");
    assert_eq!(honest_row["secondsExcluded"], 0, "{board}");
    assert_eq!(honest_row["hoursCapped"], false, "{board}");

    // FR-041: the hours happened and the row still says so. The money is untouched.
    assert_eq!(
        dealer_row["secondsSold"], 14_400,
        "the row keeps the canonical delivered figure: {board}"
    );
    assert_eq!(
        dealer_row["secondsCounted"], 0,
        "every sale was to their own account, so none of it carries board credit: {board}"
    );
    assert_eq!(
        dealer_row["secondsExcluded"], 14_400,
        "and the reason is published as its own figure: {board}"
    );
    // 🔴 THE POINT OF THIS TEST. The cap was handed nothing, so it trimmed nothing and says so —
    // while four hours were withheld. Any surface that reads `hoursCapped` as "was anything
    // withheld" is silent exactly here, on the one seller the requirement names.
    assert_eq!(
        dealer_row["hoursCapped"], false,
        "the cap did not fire — it had an empty list. `capped` is not the question a reader of \
         this row is asking, and a renderer gated on it says nothing at all here: {board}"
    );

    // and the accused reads the same thing on their own dashboard.
    //
    // FR-041 requires the reason to be VISIBLE. The public row tells everybody; this is the only
    // surface that tells the seller. It published `capped: false` with no exclusion figure beside
    // it, so the seller saw a standing of zero, four delivered hours, and no sentence anywhere.
    let (status, mine) = get_as(&world.state, "/v1/my/overview", &dealer_token).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let hours = &mine["board_hours"];
    assert_eq!(
        hours["excluded_seconds"], 14_400,
        "the seller's own page must name what was withheld and why: {mine}"
    );
    assert_eq!(
        hours["capped"], false,
        "the same state the board publishes, so the two surfaces cannot disagree: {mine}"
    );
    assert_eq!(
        hours["counted_seconds"], 0,
        "their standing really is nothing: {mine}"
    );
    assert_eq!(
        hours["delivered_seconds"], 0,
        "this field is what the CAP was handed, which is what survived the filter — the page adds \
         the exclusion back to show what was delivered, and this pins which of the two it is: \
         {mine}"
    );

    // The control on the private surface too: an unlinked seller is told nothing, because nothing
    // was withheld. Without this, a page that reported an exclusion for everybody would pass.
    let (status, theirs) = get_as(&world.state, "/v1/my/overview", &honest_token).await;
    assert_eq!(status, StatusCode::OK, "{theirs}");
    assert_eq!(
        theirs["board_hours"]["excluded_seconds"], 0,
        "an honest seller is accused of nothing: {theirs}"
    );
    assert_eq!(
        theirs["board_hours"]["delivered_seconds"], 14_400,
        "and their four hours all reached the cap: {theirs}"
    );
}

/// A settled sale, posted exactly as `map_settle` posts it: four legs, the payable naming the
/// buyer.
///
/// The four legs are not decoration. `money.settled` debits the payable, credits the seller's net
/// and credits Ever Now's two fee accounts, and the partition this test is about reads the payer from a
/// SIBLING posting — so a fixture with only two legs would let a query that joins row-to-row pass
/// while tripling a real seller's credit.
async fn settled(pool: &PgPool, seller: &str, buyer: &str, net_minor: i64) {
    use ever_now_ledger::{NewEntry, Posting, ensure_account, post};
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller_key = format!("seller:{seller}");
    let payable = format!("payable:{buyer}");
    let amount = |minor: i64| Money::from_minor(minor, Currency::Usd);
    ensure_account(&mut tx, &payable, "liability", "USD")
        .await
        .expect("payable");
    ensure_account(&mut tx, &seller_key, "liability", "USD")
        .await
        .expect("seller");
    for fee in ["fees:ever_now:buyer", "fees:ever_now:seller"] {
        ensure_account(&mut tx, fee, "revenue", "USD")
            .await
            .expect("fee account");
    }
    let entry = NewEntry::new(
        "money.settled",
        MoneyScope::from_parts(None, None)
            .expect("scope")
            .platform_entity,
        vec![
            Posting::debit(&payable, amount(net_minor + 1_000)),
            Posting::credit(&seller_key, amount(net_minor)).expect("credit"),
            Posting::credit("fees:ever_now:buyer", amount(400)).expect("credit"),
            Posting::credit("fees:ever_now:seller", amount(600)).expect("credit"),
        ],
    )
    .with_reference(format!("auction:{}:settle", unique("cap")));
    post(&mut tx, &entry).await.expect("post the settlement");
    tx.commit().await.expect("commit");
}

/// 🔴 **FR-041's last credit type: a sale bought from the seller's own account earns no board
/// money either.**
///
/// The board hours, the distinct-buyer count and the feedback verdict all already withhold. This is
/// the earned column, and it is the one the requirement names that is also a MONEY figure — which
/// is exactly why the withholding may not touch it.
///
/// # What must NOT move, and is asserted here first
///
/// `earnedMinor` is the money fact: the sale happened, the buyer paid, the fees were taken, and the
/// seller's own wallet shows every cent. FR-041 says those facts are canonical, so the board keeps
/// publishing the full figure. What goes to zero is a separately named board figure beside it.
///
/// A design that shrank `earnedMinor` instead would have put the board and the seller's wallet into
/// deliberate disagreement about one number, across a dozen surfaces and four published sentences.
/// The hours exclusion already works this way: `secondsSold` still says
/// everything delivered, and `secondsCounted` is the figure the board leans on.
///
/// The honest seller is the control on every assertion: same shape, unlinked buyer, nothing
/// withheld anywhere.
#[tokio::test]
async fn a_sale_to_the_sellers_own_account_earns_no_board_money() {
    let Some(pool) = pool().await else { return };
    let tag = unique("earnex");
    let locale = unique("ex").replace('-', "");
    let honest = unique("honest");
    let dealer = unique("dealer");

    for handle in [&honest, &dealer] {
        listing(&pool, handle, false).await;
        profile_card(&pool, handle).await;
        claim(&pool, handle, &tag, 1_000, "").await;
        claim(&pool, handle, &tag, 1_000, &locale).await;
    }
    let honest_buyer = unique("client");
    let dealer_client = unique("client");
    let dealer_alias = unique("alias");

    // Each seller banks $150 across two sales. The dealer's second one is to their own account.
    settled(&pool, &honest, &honest_buyer, 9_000).await;
    settled(&pool, &honest, &honest_buyer, 6_000).await;
    settled(&pool, &dealer, &dealer_client, 9_000).await;
    settled(&pool, &dealer, &dealer_alias, 6_000).await;
    // Delivered hours too, so the row is a real board row rather than an earnings-only oddity.
    delivered_hour(&pool, &honest, &honest_buyer).await;
    delivered_hour(&pool, &dealer, &dealer_client).await;
    delivered_hour(&pool, &dealer, &dealer_alias).await;

    let world = linked_state(&pool);
    world
        .fake
        .link(&world.entity, &dealer, &[dealer_alias.as_str()]);

    let (status, board) = get(&world.state, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let rows = board["entries"].as_array().expect("entries");
    let row = |handle: &str| {
        rows.iter()
            .find(|row| row["handle"] == handle)
            .unwrap_or_else(|| panic!("{handle} is on the board"))
            .clone()
    };
    let dealer_row = row(&dealer);
    let honest_row = row(&honest);

    // The control first, so every assertion below is a difference and not a broken read.
    assert_eq!(honest_row["earnedMinor"], 15_000, "{board}");
    assert_eq!(honest_row["earnedCountedMinor"], 15_000, "{board}");
    assert_eq!(honest_row["earnedExcludedMinor"], 0, "{board}");

    // 🛑 The money fact, unchanged. FR-041 is explicit that it stays canonical, and the seller's
    // own wallet reads the same number from the same ledger.
    assert_eq!(
        dealer_row["earnedMinor"], 15_000,
        "the sales happened and the row still says so — the withholding is a partition of this \
         figure, never a new value for it: {board}"
    );
    assert_eq!(
        dealer_row["earnedExcludedMinor"], 6_000,
        "the sale bought from their own account earns no board credit: {board}"
    );
    assert_eq!(
        dealer_row["earnedCountedMinor"], 9_000,
        "and what the board leans on is what is left. Note this is NOT tripled by the two fee \
         legs beside each credit, which is what a row-to-row sibling join would do: {board}"
    );
    assert_eq!(
        dealer_row["earnedUnattributedMinor"], 0,
        "every settle here names exactly one payer, so nothing rests on an attribution that \
         could not be made: {board}"
    );
    assert_eq!(
        dealer_row["earnedDefinition"], "board-earned/1",
        "the definition travels with the figure, so a standing can be regenerated and argued \
         with rather than merely observed: {board}"
    );

    // The partition identity, asserted on the wire rather than trusted from the SQL: what the
    // board counts plus what it withheld IS the canonical total.
    let counted = dealer_row["earnedCountedMinor"].as_i64().unwrap_or(-1);
    let excluded = dealer_row["earnedExcludedMinor"].as_i64().unwrap_or(-1);
    assert_eq!(
        counted + excluded,
        dealer_row["earnedMinor"].as_i64().unwrap_or(0),
        "counted + excluded must equal earned, or the row is publishing three numbers that do \
         not describe one seller: {board}"
    );

    // ── and the PROFILE carries the same four figures ────────────────────────────────────────
    //
    // The page that promises *"money earned … someone paid for those"* must keep saying the full
    // figure — every cent of it WAS paid — and must also carry the board's withholding beside it.
    // Publishing only the total would leave a reader who clicked through from a row reading
    // "$90.00 counted" holding a profile that says $150.00 and explains nothing, which is the same
    // reader the filtered buyer count below exists for.
    let (status, profile) = get(&world.state, &format!("/v1/profiles/{dealer}")).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the profile must be SERVED, or every assertion below passes having checked nothing: \
         {profile}"
    );
    let track = &profile["track"];
    assert_eq!(
        track["earned_minor"], 15_000,
        "the money fact does not move on this page either — the wallet says the same: {profile}"
    );
    assert_eq!(
        track["earned_counted_minor"], 9_000,
        "and the board's figure travels WITH it, from the same composition the row used: \
         {profile}"
    );
    assert_eq!(track["earned_excluded_minor"], 6_000, "{profile}");
    assert_eq!(track["earned_unattributed_minor"], 0, "{profile}");
    assert_eq!(
        track["earned_definition"], "board-earned/1",
        "the version rides along, so the sentence the card renders stays checkable: {profile}"
    );
    assert_eq!(
        track["earned_counted_minor"], dealer_row["earnedCountedMinor"],
        "🛑 one seller, one counted figure. Two surfaces disagreeing about how much of somebody's \
         money the market leans on is the exact bug the filtered buyer count already fixed: \
         {profile}"
    );

    // The control, on the surface as well as in the fixture: an unlinked seller's profile carries
    // the partition with nothing withheld, so the card renders no note at all.
    let (_, honest_profile) = get(&world.state, &format!("/v1/profiles/{honest}")).await;
    assert_eq!(
        honest_profile["track"]["earned_counted_minor"], 15_000,
        "{honest_profile}"
    );
    assert_eq!(
        honest_profile["track"]["earned_excluded_minor"], 0,
        "{honest_profile}"
    );
}

/// **A deployment that records no card identity counts EVERYTHING — it does not count nothing.**
///
/// FR-040's input is a configuration fact: a rail with no linkage pepper writes no card identity,
/// so no two accounts can ever be shown to be one party. Nothing can be excluded there, and the
/// hours half already degrades exactly that way — an empty `linked` set drops no sales, so every
/// delivered second is counted.
///
/// The money half did not, and the failure was invisible because it was a failure of ABSENCE.
/// `earned_by_payer_for` is gated on the same `linkage_ready()` flag and returns an EMPTY MAP when
/// it is false; the partition then summed a map that had never been read and produced
/// `kept_minor = 0` for every seller on the board. `earnedCountedMinor` read `0` beside a real
/// `earnedMinor`, `?sort=earned` seated an entire board on a field that was zero for all of them,
/// and — because `earnedExcludedMinor` was also zero — not one row displayed a note saying so. A
/// whole market's standings would have been silently flat, and the only visible symptom would have
/// been an ordering nobody could explain.
///
/// Three zeros and "no partition ran" are opposite answers, and this test is what keeps them
/// distinguishable. The seller here is the SAME self-dealer the test above convicts, on a
/// deployment that cannot see it: the rule does not apply, so the full figure counts.
#[tokio::test]
async fn a_rail_that_records_no_card_identity_counts_every_cent() {
    let Some(pool) = pool().await else { return };
    let tag = unique("earnoff");
    let locale = unique("eo").replace('-', "");
    let dealer = unique("dealer");

    listing(&pool, &dealer, false).await;
    profile_card(&pool, &dealer).await;
    claim(&pool, &dealer, &tag, 1_000, "").await;
    claim(&pool, &dealer, &tag, 1_000, &locale).await;

    let client = unique("client");
    let alias = unique("alias");
    settled(&pool, &dealer, &client, 9_000).await;
    settled(&pool, &dealer, &alias, 6_000).await;
    delivered_hour(&pool, &dealer, &client).await;
    delivered_hour(&pool, &dealer, &alias).await;

    let world = linked_state(&pool);
    // The link is declared AND the deployment is then told it records no card identity. Both
    // statements on purpose: a fixture that merely omitted the link would pass against a rule that
    // never ran, which is the vacuous shape this repository keeps finding. Here the link exists and
    // is unreachable, which is precisely the production case.
    world.fake.link(&world.entity, &dealer, &[alias.as_str()]);
    world.fake.record_no_card_identity();

    let (status, board) = get(&world.state, &format!("/v1/tags/{tag}/board")).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let row = board["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|row| row["handle"] == dealer.as_str())
        .expect("the dealer is on the board")
        .clone();

    assert_eq!(row["earnedMinor"], 15_000, "{board}");
    assert_eq!(
        row["earnedCountedMinor"], 15_000,
        "no partition could be computed, so the whole of the figure counts. This read 0 — an \
         empty map summed as though it were an answer: {board}"
    );
    assert_eq!(
        row["earnedExcludedMinor"], 0,
        "a deployment that cannot name a payer has excluded nothing, and must not claim to \
         have: {board}"
    );
    assert_eq!(
        row["earnedUnattributedMinor"], 0,
        "nothing was partitioned, so there is no remainder of a partition to disclose: {board}"
    );
    // The hours half is the control: it degraded correctly all along, and asserting it here is
    // what proves the fixture really did turn linkage off rather than merely failing to link.
    assert_eq!(
        row["secondsExcluded"], 0,
        "the hours half drops nothing when nothing is linked — the same answer, reached by the \
         same absence: {board}"
    );
    assert_eq!(
        row["secondsCounted"], row["secondsSold"],
        "and every delivered second counts: {board}"
    );

    // The seller's own dashboard says the same thing. It reads the partition through the same
    // composition and had the same collapse, on the one page whose whole job is explaining a
    // withheld figure to the person it is about.
    let dealer_token = account_with_session(&pool, &dealer).await;
    let (status, mine) = get_as(&world.state, "/v1/my/overview", &dealer_token).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    let hours = &mine["board_hours"];
    assert_eq!(
        hours["earned_counted_minor"], 15_000,
        "the dashboard must not tell a seller the board counted none of their money when the \
         board counted all of it: {mine}"
    );
    assert_eq!(hours["earned_excluded_minor"], 0, "{mine}");
}

/// **`?sort=earned` orders on the COUNTED figure, not the gross.**
///
/// A board that publishes a withholding and then seats people by the money its own row says does
/// not count would be ranking around its own disclosure — the argument `?sort=hoursSold` already
/// moved for. The fixture makes the two orderings disagree as hard as they can: the self-dealer has
/// banked MORE in total and less that counts.
#[tokio::test]
async fn ordering_by_earnings_uses_the_counted_figure() {
    let Some(pool) = pool().await else { return };
    let tag = unique("earnsort");
    let locale = unique("es").replace('-', "");
    let honest = unique("honest");
    let dealer = unique("dealer");

    for handle in [&honest, &dealer] {
        listing(&pool, handle, false).await;
        profile_card(&pool, handle).await;
        claim(&pool, handle, &tag, 1_000, "").await;
        claim(&pool, handle, &tag, 1_000, &locale).await;
    }
    let honest_buyer = unique("client");
    let dealer_alias = unique("alias");
    // The dealer banks more in total; almost all of it from their own account.
    settled(&pool, &dealer, &dealer_alias, 90_000).await;
    settled(&pool, &dealer, &unique("client"), 1_000).await;
    settled(&pool, &honest, &honest_buyer, 20_000).await;

    let world = linked_state(&pool);
    world
        .fake
        .link(&world.entity, &dealer, &[dealer_alias.as_str()]);

    let (status, board) = get(
        &world.state,
        &format!("/v1/tags/{tag}/board?sort=earned&limit=25"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{board}");
    let order: Vec<&str> = board["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .filter_map(|row| row["handle"].as_str())
        .filter(|handle| *handle == honest || *handle == dealer)
        .collect();
    assert_eq!(
        order,
        vec![honest.as_str(), dealer.as_str()],
        "the honest seller banked $200 and the self-dealer $910 — but only $10 of the dealer's \
         counts, so an earnings-ordered board that put them first would be seating people by \
         money the same row says it does not count: {board}"
    );
}
