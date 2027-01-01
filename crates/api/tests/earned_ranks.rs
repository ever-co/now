// SPDX-License-Identifier: Apache-2.0
//! D114 on the wire: the global boards list everyone who paid for rank in the span, by what they
//! paid, and then everyone else in the market with counted earnings settled in it, by those
//! earnings — one page at a time. A closed day's board is composed the same way over that day,
//! and stays frozen: its span ends at the next midnight. Every row names the boards its seller
//! ranked on.
//!
//! Every assertion is relative to rows this test made, because the unscoped board these rows live
//! on is shared with every other test in the run: earned rows carry no locale, so a unique locale
//! cannot isolate them the way the paid-board tests isolate theirs.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::HashSet;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, place_claim};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::{Acquire as _, PgPool};
use time::{Date, Duration, OffsetDateTime};
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the board's order is a \
             product surface and must not be skipped silently"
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
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("a response body");
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// A human seller with a card, so the board knows which market they belong to.
async fn human(pool: &PgPool, handle: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_plugin_profiles::store::upsert_profile(
        &mut conn,
        handle,
        &ever_now_plugin_profiles::store::NewProfile::new("human", Some("A seller"), None),
    )
    .await
    .expect("a saved card");
}

/// A claim onto the unscoped human board, today.
async fn claim(pool: &PgPool, seller: &str, minor: i64) {
    claim_on(
        pool,
        seller,
        &unique("tag"),
        minor,
        OffsetDateTime::now_utc(),
    )
    .await;
}

/// A claim onto one unscoped human board as of `at` — the real writer, so a past day's claim is
/// exactly what that day would have recorded.
async fn claim_on(pool: &PgPool, seller: &str, tag: &str, minor: i64, at: OffsetDateTime) {
    claim_in(pool, seller, tag, "human", minor, at).await;
}

/// [`claim_on`], onto `market`'s unscoped board.
async fn claim_in(
    pool: &PgPool,
    seller: &str,
    tag: &str,
    market: &str,
    minor: i64,
    at: OffsetDateTime,
) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: seller.to_owned(),
            tag: tag.to_owned(),
            locale: String::new(),
            market: market.to_owned(),
            amount: Money::from_minor(minor, Currency::Usd),
            idempotency_key: Ulid::new().to_string(),
            rail_ref: None,
        },
        at,
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    assert_eq!(
        claimed.response["outcome"], "claimed",
        "{}",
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

/// A settled sale, posted as `map_settle` posts it: four legs, the payable naming the buyer.
async fn settled(pool: &PgPool, seller: &str, net_minor: i64) {
    settled_at(pool, seller, net_minor, None).await;
}

/// [`settled`], dated `at` when given — how a closed day comes to hold a credit.
///
/// The ledger is append-only and dates an entry by its transaction's start
/// (`occurred_at DEFAULT now()`), so no writer can post yesterday's credit today. This moves the
/// column's default for its own transaction only — DDL is transactional, and the default is put
/// back before the commit, or rolled back with everything else — and posts through the real
/// writer, so the entry and the hash chain are exactly what `post` writes (the hash does not cover
/// the date). The ledger's advisory lock is taken FIRST, so no writer can be holding it while it
/// waits on the table this locks.
async fn settled_at(pool: &PgPool, seller: &str, net_minor: i64, at: Option<OffsetDateTime>) {
    use ever_now_ledger::{NewEntry, Posting, ensure_account, post};
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller_key = format!("seller:{seller}");
    let payable = format!("payable:{}", unique("buyer"));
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
    if let Some(at) = at {
        let stamp = at
            .format(&time::format_description::well_known::Rfc3339)
            .expect("an RFC3339 instant");
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ever_now_ledger_tail'))")
            .execute(&mut *tx)
            .await
            .expect("the ledger's writer lock");
        // The literal is an instant this test formatted, never input — audited, hence the assert.
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "ALTER TABLE ledger_entry ALTER COLUMN occurred_at SET DEFAULT '{stamp}'::timestamptz"
        )))
        .execute(&mut *tx)
        .await
        .expect("date this transaction's entry");
    }
    post(&mut tx, &entry).await.expect("post the settlement");
    if at.is_some() {
        sqlx::raw_sql("ALTER TABLE ledger_entry ALTER COLUMN occurred_at SET DEFAULT now()")
            .execute(&mut *tx)
            .await
            .expect("restore the default");
    }
    tx.commit().await.expect("commit");
}

/// Every row of one human global board (`today`, `all` or a date), page by page — the shared board
/// holds more sellers than one page, and an assertion about "after every paid row" has to see all
/// of them.
///
/// The tests of this file put sellers on the same boards at the same time, and a row that lands
/// between two pages moves the ones behind it. So a walk counts only when the board stood still for
/// all of it: the last page says the same size as the first, and nobody is on two pages. What the
/// size is, and whether the rows add up to it, stays the caller's to assert.
async fn every_row(state: &AppState, scope: &str) -> (Vec<Value>, Value) {
    for _ in 0..50 {
        let (rows, first, last) = walk(state, scope).await;
        let sellers: HashSet<&str> = rows
            .iter()
            .filter_map(|row| row["seller"].as_str())
            .collect();
        if first["total_rows"] == last["total_rows"] && sellers.len() == rows.len() {
            return (rows, first);
        }
    }
    panic!("the {scope} board never stood still for one walk");
}

/// One walk over a board's pages: its rows, its first page, and the empty page after the last.
async fn walk(state: &AppState, scope: &str) -> (Vec<Value>, Value, Value) {
    let mut rows = Vec::new();
    let mut first = Value::Null;
    for page in 1.. {
        let (status, board) = get(
            state,
            &format!("/v1/boards/{scope}?market=human&per_page=100&page={page}"),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{board}");
        let entries = board["entries"].as_array().cloned().unwrap_or_default();
        if page == 1 {
            first = board.clone();
        }
        if entries.is_empty() {
            return (rows, first, board);
        }
        rows.extend(entries);
    }
    unreachable!("the pages end");
}

fn row<'a>(rows: &'a [Value], handle: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["seller"] == handle)
        .unwrap_or_else(|| panic!("{handle} is not on the board"))
}

#[tokio::test]
async fn paid_ranks_come_first_then_counted_earners() {
    let Some(pool) = pool().await else { return };
    let state = state(&pool);

    // A payer who also earned, and an earner who paid nothing — the earner earning far more.
    let payer = unique("payer");
    let earner = unique("earner");
    human(&pool, &payer).await;
    human(&pool, &earner).await;
    claim(&pool, &payer, 500).await;
    settled(&pool, &payer, 2_000).await;
    settled(&pool, &earner, 900_000).await;

    let (rows, board) = every_row(&state, "today").await;
    assert_eq!(
        board["total_rows"].as_u64(),
        Some(rows.len() as u64),
        "total_rows counts exactly the rows the pages hold"
    );

    // The payer is in the paid section however little they paid; their earnings ride along.
    let paid = row(&rows, &payer);
    assert_eq!(paid["basis"], "paid");
    assert_eq!(paid["paid_minor"], 500);
    assert_eq!(paid["span_earned_minor"], 2_000);

    // The earner is ranked by earnings, after EVERY paid row, and has made no claim.
    let earner_row = row(&rows, &earner);
    assert_eq!(earner_row["basis"], "earned");
    assert_eq!(earner_row["paid_minor"], 0);
    assert_eq!(earner_row["span_earned_minor"], 900_000);
    assert!(earner_row.get("last_claimed_at").is_none(), "{earner_row}");
    let earner_rank = earner_row["rank"].as_i64().expect("a rank");
    let last_paid = rows
        .iter()
        .filter(|row| row["basis"] == "paid")
        .map(|row| row["rank"].as_i64().expect("a rank"))
        .max()
        .expect("at least the payer");
    assert!(
        earner_rank > last_paid,
        "an earner (#{earner_rank}) must rank after every payer (last #{last_paid})"
    );

    // The counter counts the whole market's earnings today, both sellers included.
    let earned_today = board["totals"]["earned_minor"]
        .as_i64()
        .expect("earned_minor");
    assert!(earned_today >= 902_000, "{}", board["totals"]);
}

#[tokio::test]
async fn a_page_is_a_slice_of_one_ranking() {
    let Some(pool) = pool().await else { return };
    let state = state(&pool);
    let seller = unique("paged");
    human(&pool, &seller).await;
    claim(&pool, &seller, 700).await;

    let (_, first) = get(&state, "/v1/boards/today?market=human&per_page=1&page=1").await;
    let (_, second) = get(&state, "/v1/boards/today?market=human&per_page=1&page=2").await;
    assert_eq!(first["per_page"], 1);
    assert_eq!(first["page"], 1);
    assert_eq!(second["page"], 2);
    assert_eq!(first["entries"].as_array().map(Vec::len), Some(1));
    // Page 2 starts where page 1 ended: ranks continue rather than restarting.
    if second["entries"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
    {
        assert_eq!(
            second["entries"][0]["rank"].as_i64(),
            first["entries"][0]["rank"].as_i64().map(|rank| rank + 1),
        );
    }

    // Control: with no page asked for, the board is the 25 rows it always was.
    let (_, unpaged) = get(&state, "/v1/boards/today?market=human").await;
    assert_eq!(unpaged["per_page"], 25);
}

/// The rank after which every earned row must sit: the last paid one.
fn last_paid_rank(rows: &[Value]) -> i64 {
    rows.iter()
        .filter(|row| row["basis"] == "paid")
        .map(|row| row["rank"].as_i64().expect("a rank"))
        .max()
        .unwrap_or(0)
}

/// Today's date asked for by name is today's board — one composition, the same sections.
#[tokio::test]
async fn todays_date_is_todays_board() {
    let Some(pool) = pool().await else { return };
    let state = state(&pool);
    let earner = unique("dated-earner");
    human(&pool, &earner).await;
    settled(&pool, &earner, 650_000).await;
    let today = OffsetDateTime::now_utc().date();

    let (rows, board) = every_row(&state, &today.to_string()).await;
    assert_eq!(board["scope"], today.to_string(), "{board}");
    assert_eq!(board["per_page"], 100, "{board}");
    // Present, not compared: the other tests in this binary claim onto today's board while the
    // pages are walked, so a count read on page one can trail the rows gathered after it.
    assert!(board["total_rows"].is_u64(), "{board}");
    assert!(board["totals"]["earned_minor"].as_i64() >= Some(650_000));
    let row = row(&rows, &earner);
    assert_eq!(row["basis"], "earned", "{row}");
    assert_eq!(row["span_earned_minor"], 650_000, "{row}");
    assert!(
        rows.iter().all(|row| row.get("basis").is_some()),
        "every row says which section it is in"
    );
}

/// A closed day's board is D114's board for that day — its payers, then that day's earners — and
/// it is frozen: a settlement posted after the day closed is not on it, and money moving later
/// does not move it.
#[tokio::test]
async fn a_closed_days_board_has_its_earned_section_and_stays_frozen() {
    let Some(pool) = pool().await else { return };
    let state = state(&pool);
    let noon = OffsetDateTime::now_utc()
        .date()
        .previous_day()
        .expect("a yesterday")
        .midnight()
        .assume_utc()
        + Duration::hours(12);
    let day = noon.date().to_string();
    let (payer, earner, late) = (
        unique("day-payer"),
        unique("day-earner"),
        unique("day-late"),
    );
    for seller in [&payer, &earner, &late] {
        human(&pool, seller).await;
    }
    let tag = unique("tag");
    claim_on(&pool, &payer, &tag, 500, noon).await;
    settled_at(&pool, &earner, 800_000, Some(noon)).await;
    // Settled TODAY, after the day closed: on today's board, never on the closed one.
    settled(&pool, &late, 700_000).await;

    let (rows, board) = every_row(&state, &day).await;
    assert_eq!(board["scope"], day.as_str(), "{board}");
    assert_eq!(board["total_rows"].as_u64(), Some(rows.len() as u64));
    let paid_row = row(&rows, &payer);
    assert_eq!(paid_row["basis"], "paid", "{paid_row}");
    assert_eq!(paid_row["paid_minor"], 500, "{paid_row}");
    assert_eq!(
        paid_row["tags"],
        json!([{ "tag": tag, "rank": 1 }]),
        "{paid_row}"
    );
    let earned_row = row(&rows, &earner);
    assert_eq!(earned_row["basis"], "earned", "{earned_row}");
    assert_eq!(earned_row["span_earned_minor"], 800_000, "{earned_row}");
    assert_eq!(
        earned_row["tags"],
        json!([]),
        "an earner who never claimed names no board"
    );
    assert!(earned_row["rank"].as_i64().expect("a rank") > last_paid_rank(&rows));
    assert!(
        rows.iter().all(|row| row["seller"] != late.as_str()),
        "a settlement after the day closed must not reach its board"
    );
    let earned_then = board["totals"]["earned_minor"].as_i64().expect("earned");
    assert!(earned_then >= 800_000, "{}", board["totals"]);

    // Frozen: money moves again and the cache is told, and the closed day does not move.
    settled(&pool, &earner, 50_000).await;
    state.earned_pools.invalidate();
    let (again, board_again) = every_row(&state, &day).await;
    assert_eq!(board_again["totals"]["earned_minor"], earned_then);
    assert_eq!(row(&again, &earner)["span_earned_minor"], 800_000);

    // THE CONTROL: the late settlement is real, and is on the board of the day it settled.
    let (today, _) = every_row(&state, "today").await;
    assert_eq!(row(&today, &late)["basis"], "earned");
}

/// Every row names the boards its seller ranked on: today's with the rank held on each, an
/// earner's earlier boards unranked, and the all-time board's by total paid, unranked.
#[tokio::test]
async fn every_row_names_the_boards_its_seller_ranked_on() {
    let Some(pool) = pool().await else { return };
    let state = state(&pool);
    let now = OffsetDateTime::now_utc();
    let (payer, veteran) = (unique("tagged"), unique("veteran"));
    human(&pool, &payer).await;
    human(&pool, &veteran).await;
    let (small, big, old) = (unique("tag"), unique("tag"), unique("tag"));
    // Big enough to sit inside the all-time board's pool on a database every run adds to.
    claim_on(&pool, &payer, &small, 800_000, now).await;
    claim_on(&pool, &payer, &big, 900_000, now).await;
    claim_on(&pool, &veteran, &old, 500, now - Duration::days(3)).await;
    settled(&pool, &veteran, 600_000).await;

    let (rows, _) = every_row(&state, "today").await;
    assert_eq!(
        row(&rows, &payer)["tags"],
        json!([{ "tag": big, "rank": 1 }, { "tag": small, "rank": 1 }]),
        "today's boards, biggest stake first, each with its rank"
    );
    let earned = row(&rows, &veteran);
    assert_eq!(earned["basis"], "earned", "{earned}");
    assert_eq!(
        earned["tags"],
        json!([{ "tag": old, "rank": null }]),
        "no board today, so the boards held before — with no position to report"
    );

    let (all, _) = every_row(&state, "all").await;
    assert_eq!(
        row(&all, &payer)["tags"],
        json!([{ "tag": big, "rank": null }, { "tag": small, "rank": null }]),
        "all time: by total paid, and a sum across days has no rank"
    );
}

/// The earned section is cached until earnings move: a settlement the cache has not heard about
/// is not on the board yet, and the same settlement is there once `invalidate` — what the API's
/// boot wires to the hub's `earnings.settled` — has run.
#[tokio::test]
async fn the_earned_section_is_served_from_cache_until_earnings_move() {
    let Some(pool) = pool().await else { return };
    let state = state(&pool);
    let late = unique("late-earner");
    human(&pool, &late).await;

    // Fill the cache, then settle behind its back.
    let (_, before) = get(&state, "/v1/boards/today?market=human&per_page=1").await;
    settled(&pool, &late, 777_000).await;
    let (_, cached) = get(&state, "/v1/boards/today?market=human&per_page=1").await;
    assert_eq!(
        cached["totals"]["earned_minor"], before["totals"]["earned_minor"],
        "the cache serves what it computed until earnings move"
    );

    state.earned_pools.invalidate();
    let (rows, fresh) = every_row(&state, "today").await;
    let earned_before = before["totals"]["earned_minor"]
        .as_i64()
        .expect("earned_minor");
    let earned_after = fresh["totals"]["earned_minor"]
        .as_i64()
        .expect("earned_minor");
    assert!(
        earned_after >= earned_before + 777_000,
        "after invalidation the total includes the new settlement: {earned_before} → {earned_after}"
    );
    assert_eq!(row(&rows, &late)["basis"], "earned");
}

/// The all-time board carries its own counters, over every day: every claim
/// and payment onto the board ever, and counted earnings settled ever. Asserted as properties,
/// because the unscoped board is shared with every other test in the run: a seller's claim today
/// and yesterday both reach the all-time pair, and the all-time figures can never be below today's.
#[tokio::test]
async fn the_all_time_board_counts_every_day() {
    let Some(pool) = pool().await else { return };
    let seller = unique("alltime");
    human(&pool, &seller).await;
    claim_on(
        &pool,
        &seller,
        &unique("tag"),
        900,
        OffsetDateTime::now_utc() - time::Duration::DAY,
    )
    .await;
    claim(&pool, &seller, 1_100).await;
    let state = state(&pool);

    // Today first, then all-time: other tests settle and claim on the same shared board while this
    // one runs, so only a later all-time read is sure to include everything an earlier today read
    // counted (CI read all-time first and saw today overtake it by a concurrent settlement).
    let (_, today) = get(&state, "/v1/boards/today?market=human").await;
    let (status, all) = get(&state, "/v1/boards/all?market=human").await;
    assert_eq!(status, StatusCode::OK);
    let figure = |board: &Value, key: &str| board["totals"][key].as_i64().unwrap_or(-1);
    for key in ["claims", "paid_minor", "earned_minor"] {
        assert!(
            figure(&all, key) >= 0,
            "the all-time board carries totals.{key}: {all}"
        );
        assert!(
            figure(&all, key) >= figure(&today, key),
            "all-time totals.{key} ({}) is below today's ({})",
            figure(&all, key),
            figure(&today, key)
        );
    }
    // Yesterday's $9 is in the all-time pair and not in today's: at least both claims' money.
    assert!(figure(&all, "paid_minor") >= figure(&today, "paid_minor") + 900);
    assert!(figure(&all, "claims") > figure(&today, "claims"));
}

/// D115's Pro badge (FR-010): a seller whose sales LAST calendar month passed $1,000 carries
/// `pro` on every board row; exactly $1,000 does not, and this month's sales do not count toward
/// it. Gross is counted (credit plus Ever Now's seller fee in the same entry), so a $1,000.01 month is
/// a $994.01 credit plus the $6.00 fee the helper posts.
#[tokio::test]
async fn pro_marks_last_months_sales_over_a_thousand() {
    let Some(pool) = pool().await else { return };
    let last_month = ever_now_core::month_start(OffsetDateTime::now_utc()) - Duration::days(1);
    let over = unique("pro-over");
    let exact = unique("pro-exact");
    let fresh = unique("pro-fresh");
    for seller in [&over, &exact, &fresh] {
        human(&pool, seller).await;
        claim(&pool, seller, 500).await;
    }
    settled_at(&pool, &over, 100_001 - 600, Some(last_month)).await;
    settled_at(&pool, &exact, 100_000 - 600, Some(last_month)).await;
    // This month's sales are next month's badge, not this one's.
    settled(&pool, &fresh, 200_000).await;

    let state = state(&pool);
    let (rows, _) = every_row(&state, "today").await;
    assert_eq!(
        row(&rows, &over)["pro"],
        true,
        "$1,000.01 last month is Pro"
    );
    assert_eq!(
        row(&rows, &exact)["pro"],
        false,
        "exactly $1,000 is not Pro"
    );
    assert_eq!(
        row(&rows, &fresh)["pro"],
        false,
        "this month's sales do not count yet"
    );
}

/// A board served by a deployment whose rail CAN answer FR-041's question, so a sale to the
/// seller's own account is something the time-sold counter can be seen to withhold.
fn linked_state(
    pool: &PgPool,
) -> (
    AppState,
    std::sync::Arc<ever_now_checkout::backend::FakeBackend>,
    ever_now_core::PlatformEntity,
) {
    let rail = std::sync::Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let fake = std::sync::Arc::new(ever_now_checkout::backend::FakeBackend::new(rail));
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let entity = scope.platform_entity.clone();
    let state = state(pool).with_checkout(ever_now_checkout::CheckoutDeps {
        backend: std::sync::Arc::clone(&fake)
            as std::sync::Arc<dyn ever_now_checkout::backend::CheckoutBackend>,
        scope,
        web_url: "http://web.test".to_owned(),
    });
    (state, fake, entity)
}

/// A listing, which a slot must belong to.
async fn listing(pool: &PgPool, seller: &str) {
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD')
         ON CONFLICT (seller) DO NOTHING",
    )
    .bind(seller)
    .execute(pool)
    .await
    .expect("a listing");
}

/// A block of `seconds` sold to `buyer` and settled at `at`, written the way `record_sale` writes
/// an immediate sale: `'scheduled'`, no escrow, and the `settled_at` stamp the money carries.
async fn sold(pool: &PgPool, seller: &str, buyer: &str, seconds: i64, at: OffsetDateTime) {
    let start = at + Duration::days(1);
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, settled_at)
         VALUES ($1, $2, $3, 9000, 'USD', $4, $5, 'scheduled', 'none', $6)",
    )
    .bind(Ulid::new().to_string())
    .bind(seller)
    .bind(buyer)
    .bind(start)
    .bind(start + Duration::seconds(seconds))
    .bind(at)
    .execute(pool)
    .await
    .expect("a settled slot");
}

/// One figure from a board's `totals`, or `-1` when it is absent.
async fn total(state: &AppState, uri: &str, key: &str) -> i64 {
    let (status, board) = get(state, uri).await;
    assert_eq!(status, StatusCode::OK, "{board}");
    board["totals"][key].as_i64().unwrap_or(-1)
}

/// A "Time sold" tile sits beside "earned". Every global board's `totals` carries
/// `seconds_sold` — the time its market sold in the board's span — and `seconds_counted`, the same
/// under D10's cap. It is cached with the earned section and moves when earnings do; a closed day's
/// stays frozen; FR-041 withholds a sale to the seller's own account; and the all-time figure is
/// never below a day's.
///
/// The deltas are asserted EXACTLY, which the earned assertions above cannot be: this is the only
/// test in this binary that writes a slot settled today or yesterday (the tag index test's settle
/// ten days back), so nothing else can move those days' time sold while it runs.
#[tokio::test]
async fn every_global_board_counts_the_time_its_market_sold() {
    let Some(pool) = pool().await else { return };
    let (state, fake, entity) = linked_state(&pool);
    let (seller, buyer, other, own) = (
        unique("time-seller"),
        unique("time-buyer"),
        unique("time-other"),
        unique("time-own"),
    );
    human(&pool, &seller).await;
    listing(&pool, &seller).await;
    // FR-041: the rail records `own` as the seller's own account.
    fake.link(&entity, &seller, &[own.as_str()]);
    let today = "/v1/boards/today?market=human&per_page=1";
    let agents = "/v1/boards/today?market=agent&per_page=1";

    let before = total(&state, today, "seconds_sold").await;
    let counted_before = total(&state, today, "seconds_counted").await;
    let agents_before = total(&state, agents, "seconds_sold").await;
    assert!(before >= 0, "today's board carries totals.seconds_sold");
    assert!(
        counted_before >= 0,
        "today's board carries totals.seconds_counted"
    );
    assert!(counted_before <= before, "the cap can only remove time");

    // Two hours to one buyer, one to another, and one to the seller's own account.
    let now = OffsetDateTime::now_utc();
    sold(&pool, &seller, &buyer, 7_200, now).await;
    sold(&pool, &seller, &other, 3_600, now).await;
    sold(&pool, &seller, &own, 3_600, now).await;

    // Cached: a slot the cache has not heard about is not counted yet.
    assert_eq!(
        total(&state, today, "seconds_sold").await,
        before,
        "the counter is served from the earned section's cache until earnings move"
    );

    state.earned_pools.invalidate();
    assert_eq!(
        total(&state, today, "seconds_sold").await - before,
        10_800,
        "three hours sold to two buyers; the hour sold to the seller's own account is not time \
         sold to the market (FR-041)"
    );
    assert_eq!(
        total(&state, today, "seconds_counted").await - counted_before,
        7_200,
        "under D10's cap the two-hour buyer counts no more than the rest of the seller's day"
    );
    assert_eq!(
        total(&state, agents, "seconds_sold").await,
        agents_before,
        "a human seller's sales are not the agent market's time sold (D54)"
    );

    // A closed day counts what settled on it, and stays frozen. Not yesterday: a day stays open for
    // five minutes after its midnight (`SETTLE_GRACE`), so until 00:05 UTC yesterday still moves.
    let noon = now
        .date()
        .previous_day()
        .and_then(Date::previous_day)
        .expect("the day before yesterday")
        .midnight()
        .assume_utc()
        + Duration::hours(12);
    let day = format!("/v1/boards/{}?market=human&per_page=1", noon.date());
    let closed_before = total(&state, &day, "seconds_sold").await;
    assert!(
        closed_before >= 0,
        "a closed day's board carries totals.seconds_sold"
    );
    // Settled before a fresh process first reads the day, so it is in the frozen figure below...
    let (state_closed, _, _) = linked_state(&pool);
    sold(&pool, &seller, &buyer, 1_800, noon).await;
    let closed = total(&state_closed, &day, "seconds_sold").await;
    assert_eq!(
        closed - closed_before,
        1_800,
        "a slot settled on a closed day is that day's time sold"
    );
    // ...and one settled on that day later (a straggler this test writes by hand) is not: the
    // day was computed once and is not computed again, however often earnings move.
    sold(&pool, &seller, &other, 900, noon).await;
    state_closed.earned_pools.invalidate();
    assert_eq!(
        total(&state_closed, &day, "seconds_sold").await,
        closed,
        "a closed day's time sold is frozen (FR-040)"
    );

    // All time is every day's: never below today's, and it holds the closed day's slots too.
    let all = total(
        &state,
        "/v1/boards/all?market=human&per_page=1",
        "seconds_sold",
    )
    .await;
    let today_now = total(&state, today, "seconds_sold").await;
    assert!(
        all >= today_now + 2_700,
        "all-time time sold ({all}) holds today's ({today_now}) and the closed day's slots"
    );

    // A locale-scoped board has no time sold to report: a sale records no locale.
    let (_, scoped) = get(&state, "/v1/boards/today?market=human&locale=de&per_page=1").await;
    assert!(
        scoped["totals"].get("seconds_sold").is_none(),
        "a locale-scoped board does not invent a time sold: {}",
        scoped["totals"]
    );
    // THE CONTROL for that absence: the unscoped board carries it.
    assert!(total(&state, today, "seconds_sold").await > 0);
}

/// The tag index: each row is the tag's unscoped board in ONE market, so its
/// ranks and money are what `/tag/{tag}?market=…` states, and it sums the time sold and the money
/// earned by the sellers ranked on that board today, each counted as their board row counts it:
/// FR-041 withholds a sale to the seller's own account, and `seconds_counted` adds D10's cap.
/// The sums are cached until earnings move, like the boards' earned sections.
#[tokio::test]
async fn the_tag_index_counts_one_market_and_sums_its_sellers_records() {
    let Some(pool) = pool().await else { return };
    let (state, fake, entity) = linked_state(&pool);
    let tag = unique("indexed");
    let (first, second, agent) = (unique("idx-a"), unique("idx-b"), unique("idx-agent"));
    let (buyer, other, own, third) = (
        unique("idx-buyer"),
        unique("idx-other"),
        unique("idx-own"),
        unique("idx-third"),
    );
    for seller in [&first, &second, &agent] {
        listing(&pool, seller).await;
    }
    human(&pool, &first).await;
    human(&pool, &second).await;
    fake.link(&entity, &first, &[own.as_str()]);
    let now = OffsetDateTime::now_utc();
    claim_in(&pool, &first, &tag, "human", 900, now).await;
    claim_in(&pool, &second, &tag, "human", 500, now).await;
    claim_in(&pool, &agent, &tag, "agent", 700, now).await;
    // Settled ten days back: lifetime figures, and no day's board the time-sold test reads.
    let back = now - Duration::days(10);
    sold(&pool, &first, &buyer, 7_200, back).await;
    sold(&pool, &first, &other, 3_600, back).await;
    sold(&pool, &first, &own, 3_600, back).await;
    sold(&pool, &second, &third, 3_600, back).await;
    settled(&pool, &first, 2_000).await;
    settled(&pool, &second, 3_000).await;

    let after = &tag[..tag.len() - 1];
    let index = |market: &'static str| {
        let state = state.clone();
        let uri = format!("/v1/tags?order=name&limit=5&after={after}&market={market}");
        let tag = tag.clone();
        async move {
            let (status, body) = get(&state, &uri).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(body["market"], market, "{body}");
            body["tags"]
                .as_array()
                .and_then(|rows| rows.iter().find(|row| row["tag"] == tag.as_str()).cloned())
                .unwrap_or_else(|| panic!("{tag} is not on the {market} index: {body}"))
        }
    };

    let human_row = index("human").await;
    assert_eq!(human_row["claims_today"], 2, "{human_row}");
    assert_eq!(human_row["paid_today_minor"], 1_400, "{human_row}");
    assert_eq!(human_row["top_today_minor"], 900, "{human_row}");
    assert_eq!(
        human_row["seconds_sold"], 14_400,
        "three hours from the first seller (the hour to their own account withheld) and one from          the second: {human_row}"
    );
    assert_eq!(
        human_row["seconds_counted"], 7_200,
        "under D10's cap the first seller counts two hours and the single-buyer seller none:          {human_row}"
    );
    assert_eq!(human_row["earned_minor"], 5_000, "{human_row}");

    // The same tag's agent board is a different board, with its own figures.
    let agent_row = index("agent").await;
    assert_eq!(
        (
            agent_row["claims_today"].as_i64(),
            agent_row["paid_today_minor"].as_i64(),
            agent_row["seconds_sold"].as_i64(),
            agent_row["earned_minor"].as_i64(),
        ),
        (Some(1), Some(700), Some(0), Some(0)),
        "{agent_row}"
    );

    // The tag board says the same: the index row counts the ranks the page lists.
    let (_, board) = get(&state, &format!("/v1/tags/{tag}/board?market=human")).await;
    assert_eq!(board["totalClaims"], human_row["claims_today"], "{board}");

    // Cached until earnings move, then read again.
    settled(&pool, &first, 1_000).await;
    assert_eq!(index("human").await["earned_minor"], 5_000);
    state.earned_pools.invalidate();
    assert_eq!(index("human").await["earned_minor"], 6_000);
}
