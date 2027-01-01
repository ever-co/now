// SPDX-License-Identifier: Apache-2.0
//! The auction against real Postgres and the real money path (spec 003 US5 + the ledger).
//!
//! These tests run the whole loop the API will run: lock, decide, persist, **apply the effects
//! through the host**, commit — then assert on the LEDGER, because the ledger is where a wrong
//! decision becomes a wrong number in front of a customer.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_auction::engine;
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest, SlotCommitment};
use ever_now_plugin_auction::{MANIFEST, MIGRATIONS, service, store};
use ever_now_plugin_host::{MoneyScope, apply};
use sqlx::{Acquire, PgPool, Row};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

const USD: Currency = Currency::Usd;

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — silently skipping the auction's money-path tests \
             would make a green run meaningless for the mechanism that sells the product"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_auction",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("auction migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

async fn ledger_balance(pool: &PgPool, account: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_ledger_balance(&mut conn, account).await
}

async fn ever_now_ledger_balance(conn: &mut sqlx::PgConnection, account: &str) -> i64 {
    sqlx::query(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint AS total
         FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
         WHERE a.key = $1",
    )
    .bind(account)
    .fetch_one(conn)
    .await
    .expect("balance query")
    .try_get("total")
    .expect("total column")
}

/// Runs one bid the way the API will: decide + persist + apply effects, one transaction.
async fn bid_and_apply(
    pool: &PgPool,
    seller: &str,
    bidder: &str,
    minor: i64,
    key: &str,
) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &BidRequest {
            bidder: bidder.to_owned(),
            amount: usd(minor),
            idempotency_key: key.to_owned(),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .expect("place_bid");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    .expect("apply effects");
    tx.commit().await.expect("commit");
    placed.response
}

async fn list_seller(pool: &PgPool, seller: &str, floor_minor: i64) {
    list_seller_with(pool, seller, floor_minor, false).await;
}

async fn list_seller_with(pool: &PgPool, seller: &str, floor_minor: i64, escrow: bool) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        usd(floor_minor),
        Duration::ZERO,
        escrow,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
}

/// US1 end to end: buy-now books the exact D32 split into the ledger, opens the next round, and
/// records the slot the buyer was shown.
#[tokio::test]
async fn buy_now_books_correct_money_and_opens_the_next_round() {
    let Some(pool) = pool().await else { return };
    let seller = unique("maria");
    let buyer = unique("ben");
    list_seller(&pool, &seller, 6_000).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    assert_eq!(response["outcome"], "won", "response: {response}");
    assert_eq!(response["charged_minor"], 6_300);
    assert!(
        response["slot"]["start"].is_string() && response["slot"]["end"].is_string(),
        "the concrete datetime commitment must be in the response (US0): {response}"
    );

    // The books, per D32: the rail took $63; the seller is owed $54 (bid − 10%); Ever Now earned
    // $3 buyer-side and $6 seller-side; the buyer obligation is fully discharged.
    assert_eq!(ledger_balance(&pool, &format!("seller:{buyer}")).await, 0);
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        0,
        "the buyer obligation must be discharged by the settle"
    );
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -5_400,
        "the seller is owed their net (liability = credit)"
    );

    // The mechanism state: a slot exists with the promised window, and the next round is open
    // with the ratchet applied (floor stays $60 — the winning bid equalled it).
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let listing = store::lock_listing(&mut tx, &seller)
        .await
        .expect("listing")
        .expect("exists");
    assert_eq!(listing.floor.minor(), 6_000);
    let round = store::open_round(&mut tx, &listing)
        .await
        .expect("round query")
        .expect("the next auction must be open after a buy-now");
    assert!(round.leader.is_none());
}

/// US2 + US3 end to end: outbid releases exactly, close captures and settles, the ratchet lands.
#[tokio::test]
async fn outbid_then_close_settles_the_winner_and_ratchets() {
    let Some(pool) = pool().await else { return };
    let seller = unique("sam");
    let (ben, chidi) = (unique("ben"), unique("chidi"));
    list_seller(&pool, &seller, 6_000).await;

    // Buy-now to open the rolling auction, then two ascending bids on the next slot.
    bid_and_apply(&pool, &seller, &unique("first"), 6_000, &unique("k0")).await;
    let led = bid_and_apply(&pool, &seller, &ben, 7_000, &unique("k1")).await;
    assert_eq!(led["outcome"], "leading", "{led}");
    let displaced = bid_and_apply(&pool, &seller, &chidi, 8_000, &unique("k2")).await;
    assert_eq!(displaced["outcome"], "leading", "{displaced}");

    // Ben was made exactly whole: his pending-hold balance is zero (US2.3, asserted on the
    // ledger because the effect alone has lied before).
    assert_eq!(
        ledger_balance(&pool, &format!("holds:pending:{ben}")).await,
        0,
        "an outbid leader's hold must net to zero"
    );
    // Chidi's hold stands at his charged amount ($80 + 5% = $84).
    assert_eq!(
        ledger_balance(&pool, &format!("holds:pending:{chidi}")).await,
        8_400
    );

    // Force the close by rewinding the round's clock — the mechanism under test is the close
    // path, not the passage of an hour.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second'
         WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&mut *conn)
    .await
    .expect("rewind");

    let mut tx = conn.begin().await.expect("begin");
    let closed = service::close_due(&mut tx, &seller, None)
        .await
        .expect("close")
        .into_placed()
        .expect("the round was due");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &closed.effects,
    )
    .await
    .expect("apply close effects");
    tx.commit().await.expect("commit");
    assert_eq!(closed.response["outcome"], "settled");
    assert_eq!(closed.response["winning_bid_minor"], 8_000);

    // The winner's obligation is discharged; the seller's owed balance grew by both sales'
    // nets ($54 + $72); the floor ratcheted to the winning bid (D9).
    assert_eq!(ledger_balance(&pool, &format!("payable:{chidi}")).await, 0);
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -(5_400 + 7_200)
    );
    let mut tx = conn.begin().await.expect("begin");
    let listing = store::lock_listing(&mut tx, &seller)
        .await
        .expect("listing")
        .expect("exists");
    assert_eq!(listing.floor.minor(), 8_000, "the ratchet (D9)");
    assert!(
        store::open_round(&mut tx, &listing)
            .await
            .expect("round query")
            .is_some(),
        "the next round opens at the close"
    );
}

/// US5.1 — two bids race; exactly one leads and the ledger never shows two live holds for one
/// slot. The listing row lock is the mechanism; this is the test that proves it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_racing_bids_produce_one_leader_and_one_hold() {
    let Some(pool) = pool().await else { return };
    let seller = unique("race");
    let (left, right) = (unique("left"), unique("right"));
    list_seller(&pool, &seller, 6_000).await;
    // Open the rolling auction first so both racers hit the SAME round.
    bid_and_apply(&pool, &seller, &unique("opener"), 6_000, &unique("k0")).await;

    let (key_left, key_right) = (unique("kl"), unique("kr"));
    let (a, b) = tokio::join!(
        bid_and_apply(&pool, &seller, &left, 7_000, &key_left),
        bid_and_apply(&pool, &seller, &right, 7_000, &key_right),
    );

    let outcomes = [
        a["outcome"].as_str().unwrap(),
        b["outcome"].as_str().unwrap(),
    ];
    assert!(
        outcomes.iter().filter(|o| **o == "leading").count() == 1
            && outcomes.iter().filter(|o| **o == "rejected").count() == 1,
        "exactly one of two equal racing bids may lead: {a} / {b}"
    );

    // One live hold, for the winner, at $73.50; the loser holds nothing.
    let held: i64 = ledger_balance(&pool, &format!("holds:pending:{left}")).await
        + ledger_balance(&pool, &format!("holds:pending:{right}")).await;
    assert_eq!(held, 7_350, "exactly one hold may stand after the race");
}

/// FR-4 — the same idempotency key twice returns the SAME response and moves no second money.
#[tokio::test]
async fn a_replayed_bid_returns_the_original_and_holds_once() {
    let Some(pool) = pool().await else { return };
    let seller = unique("replay");
    let buyer = unique("ben");
    list_seller(&pool, &seller, 6_000).await;
    bid_and_apply(&pool, &seller, &unique("opener"), 6_000, &unique("k0")).await;

    let key = unique("same-key");
    let first = bid_and_apply(&pool, &seller, &buyer, 7_000, &key).await;
    let balance_after_first = ledger_balance(&pool, &format!("holds:pending:{buyer}")).await;
    let second = bid_and_apply(&pool, &seller, &buyer, 7_000, &key).await;

    assert_eq!(
        first, second,
        "a replay returns the original outcome verbatim"
    );
    assert_eq!(
        ledger_balance(&pool, &format!("holds:pending:{buyer}")).await,
        balance_after_first,
        "a replay must not move a second cent"
    );
}

/// US5.3 — a close racing a late bid resolves to one consistent state: either the bid led and
/// was captured by the close, or the bid lost the race and was rejected. Never a captured winner
/// AND an unreleased challenger.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_close_racing_a_bid_leaves_one_consistent_state() {
    let Some(pool) = pool().await else { return };
    let seller = unique("closerace");
    let (ben, late) = (unique("ben"), unique("late"));
    list_seller(&pool, &seller, 6_000).await;
    bid_and_apply(&pool, &seller, &unique("opener"), 6_000, &unique("k0")).await;
    bid_and_apply(&pool, &seller, &ben, 7_000, &unique("k1")).await;

    // Make the close due, then race a bid against it.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second',
                                     hard_cap = now() - interval '1 second'
         WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&mut *conn)
    .await
    .expect("rewind");
    drop(conn);

    let close_pool = pool.clone();
    let close_seller = seller.clone();
    let closer = tokio::spawn(async move {
        let mut conn = close_pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let closed = service::close_due(&mut tx, &close_seller, None)
            .await
            .expect("close")
            .into_placed();
        if let Some(placed) = &closed {
            apply(
                &mut tx,
                MANIFEST.id,
                MANIFEST.capabilities,
                &MoneyScope::launch_defaults(),
                &placed.effects,
            )
            .await
            .expect("apply");
        }
        tx.commit().await.expect("commit");
    });
    let late_key = unique("k2");
    let racer = bid_and_apply(&pool, &seller, &late, 9_000, &late_key);
    let (join, bid_result) = tokio::join!(closer, racer);
    join.expect("closer task");

    // Consistency: ben either won (captured, settled, hold closed) with the late bid landing on
    // the NEXT round or rejected — but never both a settled winner and a live challenger hold
    // on the same round.
    let settled_rounds: i64 = {
        let mut conn = pool.acquire().await.expect("connection");
        sqlx::query("SELECT COUNT(*)::bigint AS n FROM p_auction.round WHERE seller = $1 AND status = 'settled'")
            .bind(&seller)
            .fetch_one(&mut *conn)
            .await
            .expect("count")
            .try_get("n")
            .expect("n")
    };
    assert!(settled_rounds >= 1, "the due round must have settled");
    assert_eq!(
        ledger_balance(&pool, &format!("holds:pending:{ben}")).await,
        0,
        "the winner's hold must be captured, not left dangling"
    );
    let late_hold = ledger_balance(&pool, &format!("holds:pending:{late}")).await;
    match bid_result["outcome"].as_str().unwrap() {
        // Landed on the next round: its hold stands there, correctly.
        "leading" => assert_eq!(late_hold, 9_450),
        "rejected" => assert_eq!(late_hold, 0, "a rejected bid holds nothing"),
        other => panic!("unexpected raced outcome {other}: {bid_result}"),
    }
}

// ── Spec 005: escrow against the real books ─────────────────────────────────────────────────

async fn apply_placed(pool: &PgPool, placed: &service::Placed) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
}

/// When a sold slot ends — the moment D79's refusal window opens.
async fn slot_end(pool: &PgPool, slot_id: &str) -> OffsetDateTime {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SELECT end_at FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_one(&mut *conn)
        .await
        .expect("slot")
        .try_get::<OffsetDateTime, _>("end_at")
        .expect("column")
}

async fn slot_capture_ref(pool: &PgPool, slot_id: &str) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_one(&mut *conn)
        .await
        .expect("slot")
        .try_get::<Option<String>, _>("capture_ref")
        .expect("column")
        .expect("stored")
}

/// Scenario 1 + 3: an escrow sale leaves the seller owed NOTHING until silence releases — then
/// the normal D32 split lands, dated at release. The control for scenario 1 is every non-escrow
/// test in this file: the same sale without escrow settles at once.
#[tokio::test]
async fn escrow_defers_the_settle_until_silence_releases() {
    let Some(pool) = pool().await else { return };
    let seller = unique("esc");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    assert_eq!(response["outcome"], "won", "{response}");
    assert_eq!(response["escrow"], true);
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;

    // Captured, not settled: the buyer obligation stands at the FULL charge; the seller is
    // owed nothing.
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        -6_300,
        "the charge sits as an undischarged buyer obligation"
    );
    assert_eq!(ledger_balance(&pool, &format!("seller:{seller}")).await, 0);

    // Silence runs the window out: call what the worker calls, once the window has closed by the
    // database's clock — the one the release decides by (spec 033).
    refusal_window_closed(&pool, &slot_id).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let released = service::release_due(&mut tx, &capture_ref)
        .await
        .expect("release")
        .into_placed()
        .expect("the gate was pending and due");
    tx.commit().await.expect("commit");
    apply_placed(&pool, &released).await;

    assert_eq!(ledger_balance(&pool, &format!("payable:{buyer}")).await, 0);
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -5_400,
        "the normal split lands at release"
    );

    // And a second firing of the job is a no-op — the gate has moved.
    let mut tx = conn.begin().await.expect("begin");
    let again = service::release_due(&mut tx, &capture_ref)
        .await
        .expect("release")
        .into_placed();
    tx.commit().await.expect("commit");
    assert!(again.is_none(), "a released gate releases nothing twice");
}

/// Scenario 2: the buyer confirms early — settled now; and the gate refuses anyone who is not
/// the slot buyer.
///
/// 🔑 **"Early" is before the silence window ELAPSES, not before the time exists.** Spec 015
/// FR032 says so in one sentence (*"the buyer confirmation/refusal control MUST be unavailable
/// before `end_at`"*), and its first acceptance scenario spells out the behaviour. So the fixture
/// confirms one minute after the slot ends, never at `now_utc()` with the slot still in the
/// future, and [`a_confirmation_before_the_slot_ends_is_refused`] holds the edge.
#[tokio::test]
async fn buyer_confirmation_releases_early() {
    let Some(pool) = pool().await else { return };
    let seller = unique("esc2");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    // After the slot ends and long before the window closes — the moment a buyer who got their
    // hour would actually answer.
    let answered = slot_end(&pool, &slot_id).await + Duration::minutes(1);

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let released = service::confirm_release(&mut tx, &slot_id, &buyer, answered)
        .await
        .expect("confirm");
    tx.commit().await.expect("commit");
    apply_placed(&pool, &released).await;

    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -5_400
    );

    // A non-buyer cannot hold this gate.
    let mut tx = conn.begin().await.expect("begin");
    let error = service::confirm_release(&mut tx, &slot_id, "impostor", answered)
        .await
        .expect_err("a non-buyer must be refused");
    assert!(error.to_string().contains("buyer"), "got: {error}");
}

/// 🔴 **A buyer cannot release the seller's money for work that has not happened, and spend their
/// own right to refuse doing it.**
///
/// `dispute_release` enforces D79's opening edge — *"time that has not happened cannot be
/// refused"*. `confirm_release` does too; otherwise the asymmetry would run the wrong way:
/// a refusal before the slot is an objection to nothing, while a confirmation before the slot
/// **releases the money AND is irreversible**, because `released` is an answer and every path
/// refuses to move a gate that has been answered. The question the gate asks is *"Did {handle} give
/// you the time you bought?"*, and before the slot ends there is no truthful yes.
///
/// The route is reachable by any buyer on an escrow listing from the moment they pay: `POST
/// /v1/slots/{id}/confirm` takes their own session and nothing else. Spec 015
/// FR032 and its first acceptance scenario both say it must not be, and D92's *"nothing pays ahead
/// of the buyer's right to refuse, at any tier"* is what the gate enforces.
///
/// The three controls matter as much as the assertion: the same call one minute LATER succeeds
/// (so the refusal is about the clock, not about a gate that stopped working), the ledger is
/// untouched while it is refused (so nothing half-committed), and the refusal's wording names the
/// end time (so a buyer reading it learns when they can answer).
#[tokio::test]
async fn a_confirmation_before_the_slot_ends_is_refused() {
    let Some(pool) = pool().await else { return };
    let seller = unique("esc2e");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let ends = slot_end(&pool, &slot_id).await;

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let early = service::confirm_release(&mut tx, &slot_id, &buyer, ends - Duration::minutes(1))
        .await
        .expect_err("time that has not happened cannot be confirmed");
    assert!(early.to_string().contains("has not ended"), "got: {early}");
    assert!(
        early.to_string().contains("right to refuse"),
        "the refusal must say what confirming would have cost them: {early}"
    );
    tx.rollback().await.expect("rollback");

    // Nothing moved while it was refused — the seller is uncredited and the gate is still open.
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        0,
        "a refused confirmation must create no decision and no money operation"
    );

    // The control: one minute the other side of the same edge, the same call succeeds. Without
    // this the assertion above would pass just as happily against a gate that refused everybody.
    let mut tx = conn.begin().await.expect("begin");
    let released = service::confirm_release(&mut tx, &slot_id, &buyer, ends + Duration::minutes(1))
        .await
        .expect("after the slot ends, the buyer may answer");
    tx.commit().await.expect("commit");
    apply_placed(&pool, &released).await;
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -5_400,
        "and the answer still releases the money it always did"
    );
}

/// Scenario 4 + 5: a dispute moves NO money and freezes silence; upholding it refunds the FULL
/// charge, fee included.
#[tokio::test]
async fn a_dispute_freezes_and_an_upheld_one_refunds_the_charge() {
    let Some(pool) = pool().await else { return };
    let seller = unique("esc3");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    // Inside D79's window: after the slot ends, before the window closes. Refusing outside it
    // is refused now, which is what `a_refusal_outside_the_window_is_refused` proves.
    let inside_window = slot_end(&pool, &slot_id).await + Duration::minutes(1);
    let disputed = service::dispute_release(
        &mut tx,
        &slot_id,
        &buyer,
        Some("nobody showed up"),
        inside_window,
    )
    .await
    .expect("dispute");
    tx.commit().await.expect("commit");
    apply_placed(&pool, &disputed).await;

    // Frozen: nothing moved.
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        -6_300
    );
    assert_eq!(ledger_balance(&pool, &format!("seller:{seller}")).await, 0);

    // A dispute also freezes silence: the release job must NOT pay a disputed slot.
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;
    let mut tx = conn.begin().await.expect("begin");
    refusal_window_closed(&pool, &slot_id).await;
    let frozen = service::release_due(&mut tx, &capture_ref)
        .await
        .expect("release check")
        .into_placed();
    tx.commit().await.expect("commit");
    assert!(frozen.is_none(), "silence must not release a disputed gate");

    // Upheld: the buyer gets the FULL charge back.
    let mut tx = conn.begin().await.expect("begin");
    let resolved = service::resolve_dispute(&mut tx, &slot_id, true, OffsetDateTime::now_utc())
        .await
        .expect("resolve");
    tx.commit().await.expect("commit");
    apply_placed(&pool, &resolved).await;

    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        0,
        "the refund discharges the whole obligation"
    );
    assert_eq!(ledger_balance(&pool, &format!("seller:{seller}")).await, 0);
    let state: String = {
        sqlx::query("SELECT release_state FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&mut *conn)
            .await
            .expect("slot")
            .try_get("release_state")
            .expect("column")
    };
    assert_eq!(state, "refunded");
}

/// A confirm racing the silence job settles EXACTLY once — the slot lock serialises the gate,
/// and the ledger idempotency claim (one key per slot) is the backstop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_confirm_racing_the_release_job_settles_once() {
    let Some(pool) = pool().await else { return };
    let seller = unique("esc4");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;
    // The window has closed by the database's clock, so the release job is due; the block has
    // ended, so the buyer's confirmation is admitted too — the two genuinely race.
    refusal_window_closed(&pool, &slot_id).await;

    let confirm_pool = pool.clone();
    let confirm_slot = slot_id.clone();
    let confirm_buyer = buyer.clone();
    let confirming = tokio::spawn(async move {
        let mut conn = confirm_pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let outcome = service::confirm_release(
            &mut tx,
            &confirm_slot,
            &confirm_buyer,
            OffsetDateTime::now_utc(),
        )
        .await;
        if let Ok(placed) = &outcome {
            apply(
                &mut tx,
                MANIFEST.id,
                MANIFEST.capabilities,
                &MoneyScope::launch_defaults(),
                &placed.effects,
            )
            .await
            .expect("apply");
        }
        tx.commit().await.expect("commit");
        outcome.is_ok()
    });
    let release_pool = pool.clone();
    let releasing = tokio::spawn(async move {
        let mut conn = release_pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let outcome = service::release_due(&mut tx, &capture_ref)
            .await
            .expect("release")
            .into_placed();
        if let Some(placed) = &outcome {
            apply(
                &mut tx,
                MANIFEST.id,
                MANIFEST.capabilities,
                &MoneyScope::launch_defaults(),
                &placed.effects,
            )
            .await
            .expect("apply");
        }
        tx.commit().await.expect("commit");
        outcome.is_some()
    });
    let (confirmed, silence_released) = tokio::join!(confirming, releasing);
    let (confirmed, silence_released) = (confirmed.expect("task"), silence_released.expect("task"));
    assert!(
        confirmed || silence_released,
        "one of the two paths must have released"
    );

    // Exactly one settle: the seller's owed balance is the net ONCE.
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -5_400,
        "a race must never settle twice"
    );
}

/// `seller_stats` counts SETTLED time: money that reached this seller and stayed there.
///
/// # Why the population is the settled one
///
/// A fixture at `status = 'done'` uses a value no production writer sets: `record_sale` writes the
/// literal `'scheduled'` and nothing advances it, so a test on that fixture passes on a state the
/// product cannot produce while the board column reads `—` for every real seller, beside an
/// `earned` figure taken from that very same sale. A test whose only passing input is one the
/// writer never writes proves nothing about the writer.
///
/// The rule it guards is D48's: a board column is a track record, not a promise. The stored fact
/// that says the sale is real is `settled_at`, the clock `earned_minor` beside it runs on.
#[tokio::test]
async fn seller_stats_counts_settled_slots_only() {
    let Some(pool) = pool().await else { return };
    let seller = unique("stats-seller");
    list_seller(&pool, &seller, 7_000).await;

    // Seeded directly: this test proves the READ; the write path (record_sale) has its own test
    // below, and the corpus seeder writes history the same way.
    //
    // Four rows, one seller, and only the first is this seller's money:
    //   1. settled immediate sale       — counts (one hour)
    //   2. escrow still pending         — must not count: the money is not theirs yet
    //   3. settled then refunded        — must not count: the money came back
    //   4. `status = 'done'`, unsettled — the control that convicts a `status` predicate. Under
    //      `status = 'done'` this row alone would carry the whole assertion; under the
    //      settled predicate it is correctly invisible, because no money ever moved for it.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, capture_ref, charged_minor, settled_at)
         VALUES
             ($1, $2, 'stats-buyer', 7000, 'USD', now() - interval '3 hours',
              now() - interval '2 hours', 'scheduled', 'none', $3, 7350, now()),
             ($4, $2, 'stats-buyer', 7000, 'USD', now() + interval '2 hours',
              now() + interval '3 hours', 'scheduled', 'pending', $5, 7350, NULL),
             ($6, $2, 'stats-buyer', 7000, 'USD', now() - interval '9 hours',
              now() - interval '8 hours', 'scheduled', 'refunded', $7, 7350, now()),
             ($8, $2, 'stats-buyer', 7000, 'USD', now() - interval '30 hours',
              now() - interval '29 hours', 'done', 'pending', $9, 7350, NULL)",
    )
    .bind(unique("slot-settled"))
    .bind(&seller)
    .bind(unique("cap-a"))
    .bind(unique("slot-pending"))
    .bind(unique("cap-b"))
    .bind(unique("slot-refunded"))
    .bind(unique("cap-c"))
    .bind(unique("slot-done-unsettled"))
    .bind(unique("cap-d"))
    .execute(&mut *conn)
    .await
    .expect("seed slots");

    let stats = store::seller_stats(&mut conn, &[seller.clone(), unique("stats-nobody")])
        .await
        .expect("seller_stats");
    assert_eq!(stats.len(), 1, "only sellers with a listing appear");
    assert_eq!(stats[0].seller, seller);
    assert_eq!(
        stats[0].seconds_sold, 3_600,
        "one settled hour; pending escrow, a refund and an unsettled 'done' row must not count"
    );
    assert_eq!(stats[0].block_nanos, 3_600_000_000_000);

    // The profile reads the same population through a second function, and the two must agree —
    // a board row and the profile it links to disagreeing about one seller is the defect this
    // whole change exists to close.
    let track = store::seller_track(&mut conn, &seller)
        .await
        .expect("seller_track")
        .expect("the seller is listed");
    assert_eq!(track.blocks_done, 1, "one settled block");
    assert_eq!(track.seconds_done, 3_600, "the same hour the board counts");
    assert_eq!(track.distinct_buyers, 1, "one buyer, counted once");
}

/// One sale, ready for `record_sale`: the same shape on both money lanes, differing only in
/// whether a release instant is set.
fn sale<'a>(
    id: &'a str,
    seller: &'a str,
    now: OffsetDateTime,
    release_at: Option<OffsetDateTime>,
) -> store::Sale<'a> {
    store::Sale {
        id,
        seller,
        round_id: None,
        buyer: "settle-buyer",
        amount: usd(5_000),
        slot: SlotCommitment {
            start: now + Duration::hours(2),
            end: now + Duration::hours(3),
        },
        pending_floor: None,
        money: store::SaleMoney {
            charged: usd(5_250),
            capture_ref: unique("cap"),
            release_at,
        },
        trial: None,
        pool: false,
    }
}

/// The settle stamp lands on BOTH money lanes, and only when the money is actually the seller's.
///
/// This is the write-side control for the test above. Without it the read could be perfectly
/// correct and every real seller could still show zero, because nothing would ever write the
/// column — which is exactly and only what went wrong with `status`.
#[tokio::test]
async fn settled_at_is_stamped_at_close_and_at_release() {
    let Some(pool) = pool().await else { return };
    let seller = unique("settle-seller");
    list_seller(&pool, &seller, 5_000).await;
    let mut conn = pool.acquire().await.expect("connection");

    let now = OffsetDateTime::now_utc();
    // Immediate lane: no release instant, so the money is the seller's at close.
    let immediate = store::new_slot_id();
    store::record_sale(&mut conn, &sale(&immediate, &seller, now, None))
        .await
        .expect("immediate sale");
    assert!(
        settled_at(&mut conn, &immediate).await.is_some(),
        "an immediate sale settles at close, which is when the ledger credits the seller"
    );

    // Escrow lane: a release instant, so the stamp waits for the release.
    let escrowed = store::new_slot_id();
    store::record_sale(
        &mut conn,
        &sale(&escrowed, &seller, now, Some(now + Duration::hours(9))),
    )
    .await
    .expect("escrowed sale");
    assert!(
        settled_at(&mut conn, &escrowed).await.is_none(),
        "escrowed money is not the seller's while the gate is pending"
    );

    // A dispute is not a settlement — the control that stops the stamp from degenerating into
    // "something happened to this slot".
    store::set_release_state(&mut conn, &escrowed, "disputed", None, now)
        .await
        .expect("dispute");
    assert!(
        settled_at(&mut conn, &escrowed).await.is_none(),
        "a dispute must not stamp a settle"
    );

    store::set_release_state(&mut conn, &escrowed, "released", None, now)
        .await
        .expect("release");
    let stamped = settled_at(&mut conn, &escrowed)
        .await
        .expect("a release stamps the settle");

    // Write-once: a second release cannot move the date the money landed.
    store::set_release_state(
        &mut conn,
        &escrowed,
        "released",
        None,
        now + Duration::hours(1),
    )
    .await
    .expect("re-release");
    assert_eq!(
        settled_at(&mut conn, &escrowed)
            .await
            .expect("still stamped"),
        stamped,
        "re-releasing must not move the date the money landed"
    );
}

/// `p_auction.slot.settled_at` for one slot.
async fn settled_at(conn: &mut sqlx::PgConnection, slot_id: &str) -> Option<OffsetDateTime> {
    sqlx::query_scalar::<_, Option<OffsetDateTime>>(
        "SELECT settled_at FROM p_auction.slot WHERE id = $1",
    )
    .bind(slot_id)
    .fetch_one(conn)
    .await
    .expect("read settled_at")
}

/// A seller cannot rewrite the terms of a round people are already bidding in.
///
/// The round table has stored `block_nanos` since the schema was written, and `open_round` never
/// read it — it took `block`, `escrow` and `lead_offset` from the seller's CURRENT listing every
/// time. A column that is written and never read is the strongest evidence available that a
/// snapshot was intended; this test is what makes it load-bearing.
///
/// What that gap buys a seller: bidders compete for "an hour, escrowed", and while they are bidding
/// the seller edits the listing down to five minutes with escrow off. The close then reads the new
/// listing, so the winner pays an hour's price for five minutes, and the money the escrow gate was
/// meant to hold settles immediately instead. Neither is visible to the bidder — they are bidding
/// on a page that showed the old terms.
///
/// The floor was always snapshotted correctly, which is worth stating: this is not "the round reads
/// the listing", it is three specific fields that were missed.
#[tokio::test]
async fn a_listing_edit_cannot_rewrite_a_round_already_open() {
    let Some(pool) = pool().await else { return };
    let seller = unique("termsfreeze");
    let buyer = unique("bidder");

    // Listed as an hour, escrowed. A buy-now opens the round for the NEXT slot on these terms.
    list_seller_with(&pool, &seller, 5_000, true).await;
    bid_and_apply(&pool, &seller, &buyer, 5_000, &unique("k")).await;

    // Somebody is bidding on the open round, on the terms the page showed them.
    let contender = unique("contender");
    bid_and_apply(&pool, &seller, &contender, 8_000, &unique("k")).await;

    // The seller now rewrites the listing mid-round: five minutes instead of an hour, escrow off.
    {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        store::upsert_listing(
            &mut tx,
            &seller,
            Duration::minutes(5),
            usd(5_000),
            Duration::ZERO,
            false,
        )
        .await
        .expect("the edit itself is allowed — it governs the NEXT round");
        tx.commit().await.expect("commit");
    }

    // Control: the edit really did land, so a green below is about the round holding its terms
    // rather than about the write having quietly failed.
    {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let listing = store::lock_listing(&mut tx, &seller)
            .await
            .expect("listing")
            .expect("exists");
        assert_eq!(listing.block, Duration::minutes(5), "the edit landed");
        assert!(!listing.escrow, "the edit landed");
        tx.commit().await.expect("commit");
    }

    // The round the contender is in must still be the round they entered.
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let listing = store::lock_listing(&mut tx, &seller)
        .await
        .expect("listing")
        .expect("exists");
    let round = store::open_round(&mut tx, &listing)
        .await
        .expect("round query")
        .expect("a round is open");
    assert_eq!(
        round.block,
        Duration::hours(1),
        "the open round must keep the block its bidders were shown, not the seller's newest one"
    );
    assert!(
        round.escrow,
        "the open round must keep the escrow its bidders were shown: turning it off mid-round \
         settles the winner's money instead of holding it until they confirm the time happened"
    );
    tx.commit().await.expect("commit");
}

/// Listing the seller with an explicit block, for the threshold tests below.
async fn list_seller_block(pool: &PgPool, seller: &str, floor_minor: i64, block: Duration) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        block,
        usd(floor_minor),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    tx.commit().await.expect("commit");
}

/// The CLOSE must pick its money lane from the round, not from the seller's current listing.
///
/// `Lane::for_duration` switches at eight hours: at or below it the winner's money is HELD and the
/// close settles the hold; above it the money was CAPTURED and the close settles a capture. The
/// round decides which lane its bids were taken in — and `close_due` was choosing from
/// `listing.block` while the auction it had already loaded sat right there.
///
/// So a seller could take bids on a one-hour block, whose money is held, then edit to nine hours
/// before the close. The close would then try to settle a capture that never happened against a
/// reference that is a hold. `6ff2928` froze the terms `open_round` returns and did not fix this
/// caller, which is why the freeze needed a second pass rather than a victory lap.
#[tokio::test]
async fn the_close_takes_its_money_lane_from_the_round_not_the_current_listing() {
    let Some(pool) = pool().await else { return };
    let seller = unique("laneseller");

    // One hour: under the threshold, so every bid below is taken in the HOLD lane.
    list_seller_block(&pool, &seller, 5_000, Duration::hours(1)).await;
    let opener = unique("opener");
    bid_and_apply(&pool, &seller, &opener, 5_000, &unique("k")).await;
    let winner = unique("winner");
    bid_and_apply(&pool, &seller, &winner, 8_000, &unique("k")).await;

    // The seller edits ACROSS the threshold while the round is open.
    list_seller_block(&pool, &seller, 5_000, Duration::hours(9)).await;

    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second'
         WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&mut *conn)
    .await
    .expect("rewind");

    let mut tx = conn.begin().await.expect("begin");
    let closed = service::close_due(&mut tx, &seller, None)
        .await
        .expect("the close must not error: its lane comes from the round, which never changed")
        .into_placed()
        .expect("the round was due");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &closed.effects,
    )
    .await
    .expect("the close's effects must apply: a hold settles as a hold");
    tx.commit().await.expect("commit");

    assert_eq!(closed.response["outcome"], "settled");
    assert_eq!(closed.response["winning_bid_minor"], 8_000);
    // The winner owes nothing once settled, and the seller is owed the net of the winning bid.
    assert_eq!(ledger_balance(&pool, &format!("payable:{winner}")).await, 0);
}

/// A pre-terms-freeze writer, inserting during a rolling deploy, still gets the seller's real terms.
///
/// `20260831090000` gives the new columns constant defaults so an older pod — still inserting
/// rounds without naming them — does not fail every write. A constant default alone would make a
/// round opened by an old binary mid-deploy record escrow = false, and that round is not
/// transient: it stays open, takes real bids, and settles the winner's money immediately instead
/// of holding it until they confirm the time happened, which is precisely what the freeze exists
/// to prevent.
///
/// The insert below names exactly the columns the pre-freeze `insert_round` named, so it is a real
/// old writer rather than an imitation of one.
#[tokio::test]
async fn a_round_opened_by_a_pre_freeze_writer_keeps_the_sellers_terms() {
    let Some(pool) = pool().await else { return };
    let seller = unique("oldwriter");

    // The seller sells escrowed time with a lead offset — both terms an old writer cannot express.
    {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        store::upsert_listing(
            &mut tx,
            &seller,
            Duration::hours(1),
            usd(5_000),
            Duration::minutes(30),
            true,
        )
        .await
        .expect("listing");
        tx.commit().await.expect("commit");
    }

    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, status, opened_at,
              scheduled_close, hard_cap)
         VALUES ($1, $2, $3, $4, 'USD', 'open', $5, $6, $7)",
    )
    .bind(Ulid::new().to_string())
    .bind(&seller)
    .bind(3_600_000_000_000_i64)
    .bind(5_000_i64)
    .bind(now)
    .bind(now + Duration::hours(1))
    .bind(now + Duration::hours(2))
    .execute(&mut *conn)
    .await
    .expect("an old writer's INSERT must still succeed, or a rolling deploy is an outage");

    let mut tx = conn.begin().await.expect("begin");
    let listing = store::lock_listing(&mut tx, &seller)
        .await
        .expect("listing")
        .expect("exists");
    let round = store::open_round(&mut tx, &listing)
        .await
        .expect("round query")
        .expect("the old writer's round is open");

    assert!(
        round.escrow,
        "a round opened without naming `escrow` must inherit the seller's, not default to false: \
         defaulting settles the winner's money instead of holding it until they confirm"
    );
    assert_eq!(
        round.lead_offset,
        Duration::minutes(30),
        "the lead offset must come from the listing too, or the slot starts at the wrong time"
    );
    tx.commit().await.expect("commit");
}

/// The shim fills only what was omitted — a writer that says `false` means `false`.
///
/// Without this, "inherit from the listing when NULL" could just as well have been written as
/// "always take the listing's value", which would pass the test above while quietly undoing the
/// entire freeze: every round would read its escrow from the seller's current listing again, which
/// is the bug `6ff2928` closed.
#[tokio::test]
async fn the_shim_does_not_override_a_writer_that_named_its_terms() {
    let Some(pool) = pool().await else { return };
    let seller = unique("newwriter");

    {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        store::upsert_listing(
            &mut tx,
            &seller,
            Duration::hours(1),
            usd(5_000),
            Duration::minutes(30),
            true,
        )
        .await
        .expect("listing");
        tx.commit().await.expect("commit");
    }

    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    sqlx::query(
        "INSERT INTO p_auction.round
             (id, seller, block_nanos, floor_minor, currency, escrow, lead_offset_nanos, status,
              opened_at, scheduled_close, hard_cap)
         VALUES ($1, $2, $3, $4, 'USD', FALSE, 0, 'open', $5, $6, $7)",
    )
    .bind(Ulid::new().to_string())
    .bind(&seller)
    .bind(3_600_000_000_000_i64)
    .bind(5_000_i64)
    .bind(now)
    .bind(now + Duration::hours(1))
    .bind(now + Duration::hours(2))
    .execute(&mut *conn)
    .await
    .expect("insert");

    let mut tx = conn.begin().await.expect("begin");
    let listing = store::lock_listing(&mut tx, &seller)
        .await
        .expect("listing")
        .expect("exists");
    let round = store::open_round(&mut tx, &listing)
        .await
        .expect("round query")
        .expect("open");
    assert!(
        !round.escrow,
        "the listing says escrow, this round said FALSE, and the round wins — otherwise the shim \
         has quietly restored the mid-round-edit bug it was added to survive"
    );
    assert_eq!(round.lead_offset, Duration::ZERO, "the round said zero");
    tx.commit().await.expect("commit");
}

/// Closes a due round for `seller` and applies its effects.
async fn force_close(pool: &PgPool, seller: &str) -> service::Placed {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second'
         WHERE seller = $1 AND status = 'open'",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("rewind");
    let mut tx = conn.begin().await.expect("begin");
    let closed = service::close_due(&mut tx, seller, None)
        .await
        .expect("close")
        .into_placed()
        .expect("the round was due");
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &closed.effects,
    )
    .await
    .expect("apply close effects");
    tx.commit().await.expect("commit");
    closed
}

/// The round opened by a close takes its extension policy from the NEW terms, not the closing ones.
///
/// The freeze has two halves and they point opposite ways. The closing round must keep the terms its
/// bidders were shown; the round that opens in the same transaction must take the seller's current
/// ones, because those are what its bidders will be shown. `close_due` had the first half right and
/// the second half wrong: it opened the next round from the current listing while handing it the
/// CLOSING round's `soft.max_extension`.
///
/// Both threshold directions, because a policy bug that only bites one way is a policy bug that gets
/// half-fixed. `SoftClose` gives ±15 min at or under eight hours and ±60 min above it.
#[tokio::test]
async fn the_next_round_gets_the_new_blocks_extension_policy_not_the_old_ones() {
    let Some(pool) = pool().await else { return };

    for (from, to, expected_extension, expected_quiet) in [
        (
            Duration::hours(1),
            Duration::hours(9),
            Duration::minutes(60),
            Duration::minutes(10),
        ),
        (
            Duration::hours(9),
            Duration::hours(1),
            Duration::minutes(15),
            Duration::minutes(5),
        ),
    ] {
        let seller = unique("nextsoft");
        list_seller_block(&pool, &seller, 5_000, from).await;
        bid_and_apply(&pool, &seller, &unique("opener"), 5_000, &unique("k")).await;
        bid_and_apply(&pool, &seller, &unique("winner"), 8_000, &unique("k")).await;

        // The seller edits across the threshold; the CLOSING round keeps `from`, the next takes `to`.
        list_seller_block(&pool, &seller, 5_000, to).await;
        let closed = force_close(&pool, &seller).await;
        assert_eq!(closed.response["outcome"], "settled");

        let mut conn = pool.acquire().await.expect("connection");
        let row = sqlx::query(
            "SELECT block_nanos, scheduled_close, hard_cap FROM p_auction.round
             WHERE seller = $1 AND status = 'open'",
        )
        .bind(&seller)
        .fetch_one(&mut *conn)
        .await
        .expect("the close opens the next round");

        let block: i64 = row.try_get("block_nanos").expect("block");
        assert_eq!(
            Duration::nanoseconds(block),
            to,
            "the NEW round is frozen at the seller's current block ({from} -> {to})"
        );
        let scheduled: OffsetDateTime = row.try_get("scheduled_close").expect("scheduled");
        let cap: OffsetDateTime = row.try_get("hard_cap").expect("cap");
        assert_eq!(
            cap - scheduled,
            expected_extension,
            "the new round's hard cap must come from ITS block ({to}), not from the closed round's \
             ({from}) — bidders on a {to} round cannot be held to a {from} extension window"
        );

        // ── And the cap is not the only thing the block decides ──────────────────────────────────
        //
        // A hard cap asserted alone says what the ceiling is without ever touching the mechanism it
        // is a ceiling ON. The soft close extends a round when a bid lands inside its QUIET PERIOD,
        // and that period comes from the same block: five minutes at or under eight hours, ten
        // minutes above. So a later bid in the new round is what distinguishes the two policies —
        // and if the round had kept the closing round’s block, this is where it would say so.
        //
        // The close is rewound to a minute out, which is inside either quiet period, so the bid
        // below is guaranteed to be a late one rather than merely an early one that proves nothing.
        //
        // And the listing is edited BACK first, which is the whole point. Without this the listing
        // and the round both say `to` by now, the two possible sources agree, and the assertion
        // cannot tell which one the engine read — I wrote it that way first and the control passed
        // with the bug restored, which is the only reason I know. Putting the listing back to
        // `from` makes the sources disagree, so the extension names its source.
        list_seller_block(&pool, &seller, 5_000, from).await;
        sqlx::query(
            "UPDATE p_auction.round SET scheduled_close = now() + interval '1 minute'
             WHERE seller = $1 AND status = 'open'",
        )
        .bind(&seller)
        .execute(&mut *conn)
        .await
        .expect("rewind the new round to just before its close");

        let before = OffsetDateTime::now_utc();
        bid_and_apply(&pool, &seller, &unique("late"), 9_000, &unique("k")).await;
        let extended: OffsetDateTime = sqlx::query(
            "SELECT scheduled_close FROM p_auction.round WHERE seller = $1 AND status = 'open'",
        )
        .bind(&seller)
        .fetch_one(&mut *conn)
        .await
        .expect("the round is still open")
        .try_get("scheduled_close")
        .expect("scheduled_close");

        // The engine extends to `now + quiet_period`, so the new close sits that far past the moment
        // the bid was taken. A window either side absorbs the few milliseconds between reading the
        // clock here and the engine reading it there; it is far tighter than the five-minute gap
        // between the two policies, which is the thing being told apart.
        let slack = Duration::seconds(30);
        assert!(
            extended >= before + expected_quiet - slack
                && extended <= before + expected_quiet + slack,
            "a late bid on a {to} round must extend the close by that block’s quiet period              ({expected_quiet}), not by the closed round’s ({from}): extended to {extended}, bid              taken at about {before}"
        );
    }
}

/// D43 rule 1, made visible: **pause never breaks a commitment**, so a pause placed while a round
/// is open takes effect at the next auction boundary — and until then the market's `mode` is still
/// `auction`. That is correct, and on its own it is silent: the seller presses "Pause selling",
/// the API answers 204, and every surface goes on saying "Live auction" with a bid form under it.
/// `mode` alone cannot distinguish "this seller is not pausing" from "this seller paused and it
/// has not taken effect yet", so no page could say the second thing.
///
/// So the projection carries `paused` beside `mode` in BOTH branches. The dashboard turns that
/// into "takes effect when the current auction closes" and the public page into a note under the
/// bid form; neither could exist without this field.
///
/// The control is the same seller before the pause: `paused: false` under the identical open round.
/// Without it, an assertion that the flag is `true` would pass just as happily against a field
/// hard-coded to `true`.
#[tokio::test]
async fn a_pause_mid_round_is_visible_on_the_market_while_the_round_keeps_running() {
    let Some(pool) = pool().await else { return };
    let seller = unique("paused-mid");
    let policy = AuctionPolicy::defaults();
    list_seller(&pool, &seller, 6_000).await;

    // Open a round the honest way: a buy-now purchase takes the idle slot and opens the next.
    let now = OffsetDateTime::now_utc();
    let placed = bid_and_apply(&pool, &seller, &unique("buyer-a"), 6_000, &unique("k-open")).await;
    assert_eq!(placed["outcome"], "won");

    let mut conn = pool.acquire().await.expect("connection");

    // ── The control: a live round, nobody paused ─────────────────────────────
    let before = service::market_state(&mut conn, &seller, now, &policy)
        .await
        .expect("market")
        .expect("a listed seller");
    assert_eq!(
        before["mode"], "auction",
        "the buy-now opened the next round, so the market is an auction"
    );
    assert_eq!(
        before["paused"], false,
        "CONTROL: an unpaused seller must report paused=false — if this ever reads true the \
         assertion below proves nothing"
    );

    // ── The pause, mid-round ─────────────────────────────────────────────────
    {
        let mut tx = conn.begin().await.expect("begin");
        store::set_paused(&mut tx, &seller, true)
            .await
            .expect("pause");
        tx.commit().await.expect("commit");
    }

    let after = service::market_state(&mut conn, &seller, now, &policy)
        .await
        .expect("market")
        .expect("a listed seller");
    assert_eq!(
        after["mode"], "auction",
        "D43.1: a pause may NOT cancel a live auction with standing bids — the round runs to its \
         close, and the mode says so"
    );
    assert_eq!(
        after["paused"], true,
        "the pause is real and pending; a surface that cannot read it cannot say so"
    );
    assert!(
        after["auction"].is_string(),
        "the same round, still identified — the pause changed the seller's intention, not the round"
    );
}

/// The idle half of the same contract: with no round open, a pause is immediate, and `mode` and
/// `paused` agree. Its control is the unpaused reading of the identical listing.
#[tokio::test]
async fn an_idle_pause_shows_in_both_the_mode_and_the_flag() {
    let Some(pool) = pool().await else { return };
    let seller = unique("paused-idle");
    let policy = AuctionPolicy::defaults();
    list_seller(&pool, &seller, 6_000).await;

    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");

    let before = service::market_state(&mut conn, &seller, now, &policy)
        .await
        .expect("market")
        .expect("a listed seller");
    assert_eq!(before["mode"], "buy_now", "CONTROL: an idle listing sells");
    assert_eq!(before["paused"], false, "CONTROL: and is not paused");

    {
        let mut tx = conn.begin().await.expect("begin");
        store::set_paused(&mut tx, &seller, true)
            .await
            .expect("pause");
        tx.commit().await.expect("commit");
    }

    let after = service::market_state(&mut conn, &seller, now, &policy)
        .await
        .expect("market")
        .expect("a listed seller");
    assert_eq!(
        after["mode"], "paused",
        "no round to wait for: it is immediate"
    );
    assert_eq!(
        after["paused"], true,
        "the flag is not an auction-only field — one field means one thing on every surface"
    );
}

/// What a refusal is refused FOR, asserted once so the two lanes hold the same contract.
///
/// Both callers are tests about a promise the checkout makes to every buyer regardless of escrow,
/// so the escrow and non-escrow cases must not be two hand-copied assertion lists that can drift
/// a clause apart. Each case rolls back, so the gate is untouched when this returns and the caller
/// can go on to make the refusal that should succeed.
async fn a_refusal_is_refused_outside_the_window_and_to_strangers(
    conn: &mut sqlx::pool::PoolConnection<sqlx::Postgres>,
    slot_id: &str,
    buyer: &str,
    ends: OffsetDateTime,
    closes: OffsetDateTime,
) {
    let mut tx = conn.begin().await.expect("begin");
    let early =
        service::dispute_release(&mut tx, slot_id, buyer, None, ends - Duration::minutes(1))
            .await
            .expect_err("time that has not happened cannot be refused");
    assert!(early.to_string().contains("has not ended"), "got: {early}");
    tx.rollback().await.expect("rollback");

    let mut tx = conn.begin().await.expect("begin");
    let late =
        service::dispute_release(&mut tx, slot_id, buyer, None, closes + Duration::minutes(1))
            .await
            .expect_err("the window closes");
    assert!(late.to_string().contains("closed"), "got: {late}");
    tx.rollback().await.expect("rollback");

    let mut tx = conn.begin().await.expect("begin");
    let impostor = service::dispute_release(
        &mut tx,
        slot_id,
        "impostor",
        None,
        ends + Duration::minutes(1),
    )
    .await
    .expect_err("a non-buyer must be refused");
    assert!(impostor.to_string().contains("buyer"), "got: {impostor}");
    tx.rollback().await.expect("rollback");
}

/// D79 + D76 consequence 1: the refusal window has two ends and BOTH are enforced.
///
/// The checkout tells the buyer, before they pay, "after the slot ends you have N hours". While
/// `dispute_release` took `now` and never read it against the slot, that sentence was decoration:
/// a buyer could refuse time that had not happened yet, and could keep refusing for as long as
/// the silence-release job had not run — which is a buyer freezing a seller's money on demand.
///
/// The last case is the control. Without it "the refusals are refused" would be satisfied by a
/// function that refused everything.
#[tokio::test]
async fn a_refusal_outside_the_window_is_refused_and_inside_it_is_not() {
    let Some(pool) = pool().await else { return };
    let seller = unique("esc4");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let ends = slot_end(&pool, &slot_id).await;
    // A one-hour block: D79 gives two hours.
    let closes = ends + Duration::hours(2);

    let mut conn = pool.acquire().await.expect("connection");
    a_refusal_is_refused_outside_the_window_and_to_strangers(
        &mut conn, &slot_id, &buyer, ends, closes,
    )
    .await;

    // The control: the SAME call, inside the window, is accepted.
    let mut tx = conn.begin().await.expect("begin");
    let inside = service::dispute_release(
        &mut tx,
        &slot_id,
        &buyer,
        Some("nobody showed up"),
        ends + Duration::minutes(1),
    )
    .await
    .expect("a refusal inside the window");
    tx.commit().await.expect("commit");
    assert_eq!(inside.response["outcome"], "disputed");
}

/// **D92: the DEFAULT sale is refusable too, and refusing it stops the seller being paid.**
///
/// This is the control the escrow tests above needed and never had. Escrow is a seller's opt-in
/// that defaults OFF — 36 of 40 seeded listings and 53 of 60 seeded slots are on the plain lane —
/// so every test that reached for `list_seller_with(..., true)` was exercising the minority path,
/// and the majority path diverged from it invisibly: `dispute_release` demanded
/// `release_state == "pending"` and answered the ordinary buyer *"the gate is `none`, not
/// pending"*, while the checkout had told that same buyer, at the moment of payment, "after the
/// slot ends you have 2 hours to tell us the time was not given" and "the seller is not paid".
///
/// It is deliberately paired with `a_refusal_outside_the_window_is_refused_and_inside_it_is_not`,
/// which runs the identical window assertions with escrow ON. Two lanes, the same promise, one
/// test each, so they cannot part again without a red run.
///
/// The known-dirty control is the second seller: the SAME sale, the same clock, no refusal — and
/// its transfer goes through. Without it, "the transfer was skipped" would also be satisfied by a
/// transfer job that never pays anybody.
#[tokio::test]
async fn a_non_escrow_sale_can_be_refused_and_the_refusal_freezes_the_transfer() {
    let Some(pool) = pool().await else { return };
    let seller = unique("plain");
    let buyer = unique("ben");
    // escrow = false: the lane the seeded corpus and the dashboard's default checkbox produce.
    list_seller_with(&pool, &seller, 6_000, false).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    assert_eq!(response["escrow"], false, "{response}");
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;

    // This lane settles at the moment of sale: the seller's ledger credit already exists. That is
    // what makes the refusal's only job freezing the TRANSFER rather than withholding a settle.
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -5_400,
        "the non-escrow lane settles at sale"
    );

    let mut conn = pool.acquire().await.expect("connection");

    // The API asks the question on this slot — it always did, which is what made refusing it
    // impossible AND dishonest at the same time.
    let state = service::slot_state(&mut conn, &slot_id)
        .await
        .expect("slot state")
        .expect("the slot exists");
    assert_eq!(state["release_state"], "none");
    assert_eq!(
        state["release_question"],
        serde_json::Value::String(format!("Did {seller} give you the time you bought?")),
        "the API asks the buyer a question it must then be willing to answer"
    );
    assert!(
        !state.to_string().contains(&buyer),
        "the public read names nobody's account: {state}"
    );

    let ends = slot_end(&pool, &slot_id).await;
    // A one-hour block: D79 gives two hours, computed from start and end because a non-escrow
    // slot carries no stored `release_at` at all.
    let closes = ends + Duration::hours(2);

    // Before the slot ends, after the window shuts, and by anyone who is not the buyer, the
    // refusal is still refused — widening the GATE must not have widened the WINDOW. Same helper
    // as the escrow test, so the two lanes cannot hold different versions of that clause.
    a_refusal_is_refused_outside_the_window_and_to_strangers(
        &mut conn, &slot_id, &buyer, ends, closes,
    )
    .await;

    // Inside the window, on the plain lane, the refusal is ACCEPTED. This is the assertion the
    // product's promise stands on.
    let mut tx = conn.begin().await.expect("begin");
    let refused = service::dispute_release(
        &mut tx,
        &slot_id,
        &buyer,
        Some("nobody showed up"),
        ends + Duration::minutes(1),
    )
    .await
    .expect("a refusal inside the window, on a sale with no escrow");
    tx.commit().await.expect("commit");
    assert_eq!(refused.response["outcome"], "disputed");

    // No money moved: a refusal is an objection with a consequence, not a payment.
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        -5_400,
        "the refusal itself moves nothing"
    );

    // The consequence. On this lane `transfer_due`'s "disputed" Skip arm is what stops the seller
    // being paid, which is the whole of what the checkout copy promises while
    // `REFUSAL_REFUND_IS_AUTOMATIC` is false.
    refusal_window_closed(&pool, &slot_id).await;
    let mut tx = conn.begin().await.expect("begin");
    let decision = service::transfer_due(&mut tx, &capture_ref, Some(usd(5_400)), 0)
        .await
        .expect("transfer decision");
    tx.commit().await.expect("commit");
    match decision {
        service::TransferDecision::Skip { why } => {
            assert!(why.contains("disputed"), "got: {why}");
        }
        other => panic!("a refused sale must not transfer to the seller: {other:?}"),
    }

    // ── The known-dirty control ───────────────────────────────────────────────────────────────
    // The same sale, the same block, the same clock — nobody refused it. Its transfer runs. So
    // the Skip above is caused by the refusal and not by a transfer lane that pays nobody.
    let control_seller = unique("plainctl");
    list_seller_with(&pool, &control_seller, 6_000, false).await;
    let control = bid_and_apply(&pool, &control_seller, &buyer, 6_000, &unique("k")).await;
    let control_slot = control["slot_id"].as_str().expect("slot id").to_owned();
    let control_capture = slot_capture_ref(&pool, &control_slot).await;
    // The same sale means the same charge: a control that differed from the case above by TWO
    // facts — no refusal and no capture — would not be a control at all.
    capture_succeeded(&pool, &control_capture).await;
    refusal_window_closed(&pool, &control_slot).await;
    let mut tx = conn.begin().await.expect("begin");
    let control_decision = service::transfer_due(&mut tx, &control_capture, Some(usd(5_400)), 0)
        .await
        .expect("transfer decision");
    tx.commit().await.expect("commit");
    assert!(
        matches!(control_decision, service::TransferDecision::Transfer(_)),
        "the control must transfer, or the Skip above proves nothing: {control_decision:?}"
    );
}

/// A gate that has already been ANSWERED still refuses a second answer — the terminal states are
/// what the widened condition keeps out.
///
/// Widening `dispute_release` from `== "pending"` to `"pending" | "none"` is one edit away from
/// widening it to everything, and "everything" would let a buyer re-open a sale that was already
/// released, disputed or refunded. This is the test that goes red if that happens.
///
/// It also holds the staff resolution of a refusal on a sale that SETTLED AT SALE, which the
/// widened gate makes reachable for the first time: dismissing must not settle a second time, and
/// upholding is refused while the reversal of the seller's credit is unbuilt.
///
/// # 🔴 What the `expect_err` below is actually protecting, in figures
///
/// That refusal reads like caution and is not. Upholding emits `Refund` and nothing else, and on
/// this lane the settle already sits between the capture and the refund. For a $60 bid charged
/// $63, with $6 seller fee and $3 buyer fee:
///
/// | | capture | settle | refund | result |
/// |---|---|---|---|---|
/// | `payable:{buyer}` | −6300 | **+6300** | +6300 | **+6300** |
/// | `seller:{handle}` | — | −5400 | — | **−5400** |
/// | `fees:ever_now:*` | — | −900 | — | **−900** |
///
/// A liability account carrying a **debit** balance is the books asserting that the refunded buyer
/// owes Ever Now the full charge, while the seller keeps the money and Ever Now keeps the fees. **The
/// ledger schema would not refuse that posting** — it enforces immutability, per-entry zero-sum and
/// one currency per entry, and no non-negative-balance constraint exists anywhere. The `Err` is the
/// only thing between staff and that state, so deleting it to "make the flow work" moves half of
/// somebody's money and leaves no error behind.
///
/// The fix is not a netting predicate and not a widened guard: there is **no `MoneyCommand` that
/// un-settles** — ten variants, none of them a reversal — so nothing a plugin can return produces
/// the `money.settle_reversed` entry that would take the sale back out of `earned`. Whether to add
/// one, or to stop settling at sale so the case cannot arise, is a product decision,
/// and the two are mutually exclusive.
#[tokio::test]
async fn an_answered_gate_cannot_be_refused_again() {
    let Some(pool) = pool().await else { return };
    let seller = unique("plain2");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, false).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let ends = slot_end(&pool, &slot_id).await;
    let inside = ends + Duration::minutes(1);

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    service::dispute_release(&mut tx, &slot_id, &buyer, Some("first"), inside)
        .await
        .expect("the first refusal");
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    let again = service::dispute_release(&mut tx, &slot_id, &buyer, Some("second"), inside)
        .await
        .expect_err("a disputed gate is an answered gate");
    tx.rollback().await.expect("rollback");
    assert!(
        again.to_string().contains("already been answered"),
        "got: {again}"
    );

    let mut tx = conn.begin().await.expect("begin");
    let upheld = service::resolve_dispute(&mut tx, &slot_id, true, inside)
        .await
        .expect_err("the settled-at-sale reversal is not built");
    tx.rollback().await.expect("rollback");
    assert!(
        upheld.to_string().contains("settled when it was made"),
        "got: {upheld}"
    );

    let before = ledger_balance(&pool, &format!("seller:{seller}")).await;
    let mut tx = conn.begin().await.expect("begin");
    let dismissed = service::resolve_dispute(&mut tx, &slot_id, false, inside)
        .await
        .expect("a dismissed refusal releases the gate");
    tx.commit().await.expect("commit");
    apply_placed(&pool, &dismissed).await;
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        before,
        "dismissing a refusal on a sale that settled at sale must not settle it twice"
    );

    // The sale really was charged — this assertion is about the GATE, so the capture must not be
    // the thing that stops the payout.
    capture_succeeded(&pool, &slot_capture_ref(&pool, &slot_id).await).await;

    // And the released gate now pays: the transfer the refusal froze runs once the dismissal has
    // moved the gate off `disputed`.
    refusal_window_closed(&pool, &slot_id).await;
    let mut tx = conn.begin().await.expect("begin");
    let decision = service::transfer_due(
        &mut tx,
        &slot_capture_ref(&pool, &slot_id).await,
        Some(usd(5_400)),
        0,
    )
    .await
    .expect("transfer decision");
    tx.commit().await.expect("commit");
    assert!(
        matches!(decision, service::TransferDecision::Transfer(_)),
        "a dismissed refusal must let the seller be paid: {decision:?}"
    );
}

/// `frozen_by_refusal` finds the sales whose money is the seller's and whose buyer has refused.
///
/// # What it is for
///
/// The wallet is derived from `ledger_posting` and a refusal deliberately writes nothing there
/// (`service::dispute_release`: the refusal freezes the gate and records why, and no money moves).
/// So the wallet cannot see a dispute, and it printed *"Earned $58.50 · Held $58.50 — becomes
/// payable 72 hours after it settles"* about the same money the buyer had just been told the
/// seller would not be paid. This query is the fact that closes that gap; the API composes it into
/// the wallet read, because `p_auction` is this plugin's alone (D21.1).
///
/// # Every row here is a control for the one that counts
///
/// A `disputed` slot that never settled is money the seller was never credited, so freezing it
/// would invent a figure the wallet does not hold. A settled `released` slot and a `refunded` one
/// are the two ways a sale STOPS being frozen, and both must be absent — a query that returned
/// either would put a permanent freeze on a wallet nobody has a dispute about.
#[tokio::test]
async fn frozen_by_refusal_finds_settled_disputes_and_nothing_else() {
    let Some(pool) = pool().await else { return };
    let seller = unique("frozen-seller");
    let neighbour = unique("frozen-neighbour");
    list_seller(&pool, &seller, 6_500).await;
    list_seller(&pool, &neighbour, 6_500).await;
    let mut conn = pool.acquire().await.expect("connection");

    // Five rows against one seller and one against somebody else. Only the first is frozen money.
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, capture_ref, charged_minor, settled_at)
         VALUES
             ($1, $2, 'frozen-buyer', 6500, 'USD', now() - interval '3 hours',
              now() - interval '2 hours', 'scheduled', 'disputed', $3, 6825, now()),
             ($4, $2, 'frozen-buyer', 6500, 'USD', now() - interval '3 hours',
              now() - interval '2 hours', 'scheduled', 'disputed', $5, 6825, NULL),
             ($6, $2, 'frozen-buyer', 6500, 'USD', now() - interval '9 hours',
              now() - interval '8 hours', 'scheduled', 'released', $7, 6825, now()),
             ($8, $2, 'frozen-buyer', 6500, 'USD', now() - interval '9 hours',
              now() - interval '8 hours', 'scheduled', 'refunded', $9, 6825, now()),
             ($10, $2, 'frozen-buyer', 6500, 'USD', now() - interval '9 hours',
              now() - interval '8 hours', 'scheduled', 'none', $11, 6825, now()),
             ($12, $13, 'frozen-buyer', 6500, 'USD', now() - interval '3 hours',
              now() - interval '2 hours', 'scheduled', 'disputed', $14, 6825, now())",
    )
    .bind(unique("frozen-disputed-settled"))
    .bind(&seller)
    .bind(unique("cap-f1"))
    .bind(unique("frozen-disputed-unsettled"))
    .bind(unique("cap-f2"))
    .bind(unique("frozen-released"))
    .bind(unique("cap-f3"))
    .bind(unique("frozen-refunded"))
    .bind(unique("cap-f4"))
    .bind(unique("frozen-plain"))
    .bind(unique("cap-f5"))
    .bind(unique("frozen-neighbour-slot"))
    .bind(&neighbour)
    .bind(unique("cap-f6"))
    .execute(&mut *conn)
    .await
    .expect("seed slots");

    let frozen = store::frozen_by_refusal(&mut conn, &seller)
        .await
        .expect("frozen_by_refusal");

    assert_eq!(
        frozen.len(),
        1,
        "one settled dispute; an unsettled dispute, a release, a refund, an untouched sale and \
         another seller's dispute must all be absent — {frozen:?}"
    );
    assert_eq!(
        frozen[0].bid,
        usd(6_500),
        "the BID, never `charged_minor`: the seller never receives the buyer fee, so quoting the \
         charge would freeze more than they were ever credited"
    );
    assert!(
        frozen[0].slot_id.contains("frozen-disputed-settled"),
        "the wrong row was returned: {:?}",
        frozen[0]
    );

    // The known-dirty control at the other end: the neighbour's own read finds their own dispute,
    // so an empty answer above would have been a query that matches nothing rather than a query
    // that correctly excluded five rows.
    let theirs = store::frozen_by_refusal(&mut conn, &neighbour)
        .await
        .expect("frozen_by_refusal");
    assert_eq!(theirs.len(), 1, "the neighbour has exactly their own");
}

/// **The two reads that feed one board row describe the SAME sales.**
///
/// `seller_stats` counts distinct buyers in SQL; `seller_hours_by_buyer` groups the same slots and
/// hands the composition a row per buyer. The board now derives its buyer count from the second,
/// so that the count and the counted hours come from one filtered list and a row can never say
/// "2 buyers" while counting one of them.
///
/// That only holds while the two queries select the same population. They are written separately,
/// in the same file, with the same three-clause filter — which is exactly the shape that drifts
/// when somebody edits one and not the other, and drifts silently: both numbers stay plausible.
///
/// The fixture is the one from the test above, deliberately: a settled sale, a pending escrow, a
/// refund and an unsettled `done` row. Each is a row the two queries must agree to ignore, and the
/// second buyer exists so the assertion is about a COUNT rather than about both answering one.
#[tokio::test]
async fn the_buyer_count_and_the_per_buyer_split_select_the_same_sales() {
    let Some(pool) = pool().await else { return };
    let seller = unique("population");
    list_seller(&pool, &seller, 7_000).await;
    let mut conn = pool.acquire().await.expect("connection");

    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, capture_ref, charged_minor, settled_at)
         VALUES
             ($1, $2, 'pop-buyer-one', 7000, 'USD', now() - interval '3 hours',
              now() - interval '2 hours', 'scheduled', 'none', $3, 7350, now()),
             ($4, $2, 'pop-buyer-two', 7000, 'USD', now() - interval '5 hours',
              now() - interval '4 hours', 'scheduled', 'none', $5, 7350, now()),
             ($6, $2, 'pop-buyer-three', 7000, 'USD', now() + interval '2 hours',
              now() + interval '3 hours', 'scheduled', 'pending', $7, 7350, NULL),
             ($8, $2, 'pop-buyer-four', 7000, 'USD', now() - interval '9 hours',
              now() - interval '8 hours', 'scheduled', 'refunded', $9, 7350, now()),
             ($10, $2, 'pop-buyer-five', 7000, 'USD', now() - interval '30 hours',
              now() - interval '29 hours', 'done', 'pending', $11, 7350, NULL)",
    )
    .bind(unique("pop-a"))
    .bind(&seller)
    .bind(unique("cap-pa"))
    .bind(unique("pop-b"))
    .bind(unique("cap-pb"))
    .bind(unique("pop-c"))
    .bind(unique("cap-pc"))
    .bind(unique("pop-d"))
    .bind(unique("cap-pd"))
    .bind(unique("pop-e"))
    .bind(unique("cap-pe"))
    .execute(&mut *conn)
    .await
    .expect("seed slots");

    let stats = store::seller_stats(&mut conn, std::slice::from_ref(&seller))
        .await
        .expect("seller_stats");
    let split = store::seller_hours_by_buyer(&mut conn, std::slice::from_ref(&seller))
        .await
        .expect("seller_hours_by_buyer");
    let rows = split.get(&seller).expect("the seller has settled sales");

    // The control first: both saw something. Two queries that both returned nothing would agree
    // perfectly and prove nothing at all.
    assert_eq!(
        stats[0].distinct_buyers, 2,
        "two settled buyers — the pending, refunded and unsettled rows belong to nobody's count"
    );
    assert_eq!(
        i64::try_from(rows.len()).unwrap_or(i64::MAX),
        stats[0].distinct_buyers,
        "the per-buyer split must have exactly one row per counted buyer; if these ever disagree, \
         a board row's buyer count and its counted hours are computed from different sales"
    );
    assert_eq!(
        rows.iter().map(|(_, seconds)| *seconds).sum::<i64>(),
        stats[0].seconds_sold,
        "and the same seconds, so the hours the cap allocates are the hours the row displays"
    );
}

/// Records the sale's capture as SUCCEEDED at the rail.
///
/// `transfer_due` will not pay out on a sale whose capture the rail did not confirm — a slot is
/// written at auction close, before the money moves, and nothing on the decline path touches it.
/// The tests below drive the auction directly rather than through the worker, so no dispatcher has
/// written this row for them; without it every transfer decision is `Later`, waiting for a capture
/// that in these fixtures nobody will ever run.
///
/// The columns are the dispatcher's own (`crates/db/src/rail_calls.rs`), and the key is composed by
/// `engine::capture_movement_key` — the single place that composition lives, so a fixture cannot
/// drift from the gate it is satisfying.
async fn capture_succeeded(pool: &PgPool, capture_ref: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key)
         VALUES ($1, 0, 'fixture', 'capture', 'fake', 'auction', '{}'::jsonb, 'succeeded', $1)
         ON CONFLICT (movement_key) DO UPDATE SET state = 'succeeded'",
    )
    .bind(engine::capture_movement_key(capture_ref))
    .execute(&mut *conn)
    .await
    .expect("record the capture as succeeded");
}

/// Moves a sold slot's window, the same SQL escape hatch the rest of this suite uses: a booked
/// hour cannot be waited through, and nothing else about the sale is faked.
async fn move_slot(pool: &PgPool, slot_id: &str, starts_in: Duration) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_auction.slot SET start_at = now() + $2, end_at = now() + $2 + interval '1 hour' \
         WHERE id = $1",
    )
    .bind(slot_id)
    .bind(starts_in)
    .execute(&mut *conn)
    .await
    .expect("move the slot");
}

/// Moves a sold block's whole window back — start, end and any stored release — so that its
/// refusal window closed a second ago by the DATABASE's clock, the only clock the release and the
/// transfer decide by (spec 033). A test does not hand a timed decision a
/// clock from the future; it moves the stored instants into the past.
async fn refusal_window_closed(pool: &PgPool, slot_id: &str) {
    let (start, end, release_at, now): (
        OffsetDateTime,
        OffsetDateTime,
        Option<OffsetDateTime>,
        OffsetDateTime,
    ) = sqlx::query_as(
        "SELECT start_at, end_at, release_at, now() FROM p_auction.slot WHERE id = $1",
    )
    .bind(slot_id)
    .fetch_one(pool)
    .await
    .expect("the slot");
    // The later of the two closes a test may have set apart: the stored release, and the window.
    let window = end + engine::release_window(end - start);
    let closes = release_at.map_or(window, |at| core::cmp::max(at, window));
    let shift = closes - now + Duration::seconds(1);
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = start_at - $2, end_at = end_at - $2, release_at = release_at - $2
          WHERE id = $1",
    )
    .bind(slot_id)
    .bind(shift)
    .execute(pool)
    .await
    .expect("close the window");
}

/// Calls the cancellation the way the route does, and applies whatever it decided.
async fn cancel(
    pool: &PgPool,
    slot_id: &str,
    buyer: &str,
) -> ever_now_core::Result<service::Placed> {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let outcome = service::cancel_before_start(&mut tx, slot_id, buyer).await;
    if outcome.is_ok() {
        tx.commit().await.expect("commit");
    } else {
        tx.rollback().await.expect("rollback");
    }
    if let Ok(placed) = &outcome {
        apply_placed(pool, placed).await;
    }
    outcome
}

/// D74 §2.10: free before slot start. Every cent comes back, including Ever Now's fee, and the seller
/// is owed nothing.
#[tokio::test]
async fn a_buyer_cancels_a_block_that_has_not_started_and_gets_every_cent_back() {
    let Some(pool) = pool().await else { return };
    let seller = unique("canc");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    // The block is half an hour away — the window the ruling is about.
    move_slot(&pool, &slot_id, Duration::minutes(30)).await;

    // The control: the charge IS standing against the buyer before the cancellation, so the zero
    // below is money returned rather than money that was never taken.
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        -6_300,
        "the buyer's charge must be standing before it can be given back"
    );

    let placed = cancel(&pool, &slot_id, &buyer).await.expect("cancellation");
    assert_eq!(
        placed.response["outcome"], "cancelled",
        "{:?}",
        placed.response
    );

    // 🔑 The whole charge, fee included. "Free" cannot mean a retained buyer fee: nothing was
    // delivered, so a fee kept here is revenue from a booking that never happened.
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        0,
        "the buyer must be square — the full $63.00, not the $60.00 bid"
    );
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        0,
        "a cancelled block owes the seller nothing"
    );

    // The event names the hour itself, as the row stores it: the mail to both sides has no other
    // place to read which hour is off.
    let event = placed
        .effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            ever_now_plugin_api::Effect::Event(event)
                if event.event_type == "time.slot_cancelled" =>
            {
                Some(event)
            }
            _ => None,
        })
        .expect("the cancellation is announced");
    let window: (OffsetDateTime, OffsetDateTime) =
        sqlx::query_as("SELECT start_at, end_at FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&pool)
            .await
            .expect("the slot");
    let rfc3339 = |at: OffsetDateTime| {
        at.format(&time::format_description::well_known::Rfc3339)
            .expect("an instant formats")
    };
    assert_eq!(
        event.data["slot_window"],
        serde_json::json!({ "start": rfc3339(window.0), "end": rfc3339(window.1) })
    );
}

/// The boundary, from the wrong side of it.
#[tokio::test]
async fn a_block_that_has_started_cannot_be_cancelled() {
    let Some(pool) = pool().await else { return };
    let seller = unique("canc2");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    // Started a minute ago. D74 §2.10: "free before slot start, none after."
    move_slot(&pool, &slot_id, Duration::minutes(-1)).await;

    let refused = cancel(&pool, &slot_id, &buyer).await;
    let message = refused
        .expect_err("a started block must not cancel")
        .to_string();
    assert!(
        message.contains("started"),
        "the refusal must say the block has started: {message}"
    );
    // It must also point at the exit that DOES exist, or a buyer whose seller no-shows is told
    // only what they cannot do.
    assert!(
        message.contains("refuse"),
        "the refusal must name the refusal window as the remaining path: {message}"
    );

    // Nothing moved. This is the assertion that would catch a refusal that returned an error
    // AFTER booking the money.
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{buyer}")).await,
        -6_300,
        "a refused cancellation must leave the charge exactly where it was"
    );
}

/// Cancelling supersedes the release job and the transfer, without either being withdrawn.
#[tokio::test]
async fn a_cancelled_block_never_pays_the_seller_however_long_the_jobs_run() {
    let Some(pool) = pool().await else { return };
    let seller = unique("canc3");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;
    move_slot(&pool, &slot_id, Duration::minutes(30)).await;

    cancel(&pool, &slot_id, &buyer).await.expect("cancellation");

    // The silence-release job fires later — long after the window would have closed — and must
    // find nothing to do. This is the supersession: the gate moved, so the job no-ops rather
    // than needing to be found and withdrawn.
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    refusal_window_closed(&pool, &slot_id).await;
    let released = service::release_due(&mut tx, &capture_ref)
        .await
        .expect("release")
        .into_placed();
    tx.commit().await.expect("commit");
    assert!(
        released.is_none(),
        "the release job must not settle a block the buyer cancelled"
    );

    // …and the seller is still owed nothing, which is the outcome that actually matters.
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        0,
        "no release path may credit the seller for a cancelled block"
    );
    assert_eq!(ledger_balance(&pool, &format!("payable:{buyer}")).await, 0);
}

/// Who may cancel, and what a sale that has already been answered does.
#[tokio::test]
async fn cancelling_belongs_to_the_buyer_and_only_before_the_sale_is_answered() {
    let Some(pool) = pool().await else { return };
    let seller = unique("canc4");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    move_slot(&pool, &slot_id, Duration::minutes(30)).await;

    // Somebody else trying it on.
    let stranger = cancel(&pool, &slot_id, &unique("nosy")).await;
    let message = stranger
        .expect_err("a stranger must not cancel")
        .to_string();
    assert!(
        message.contains("buyer who bought"),
        "the refusal must say whose block it is: {message}"
    );

    // The control: the SAME slot, the SAME moment, the real buyer — so the refusal above is about
    // identity and not about the slot being uncancellable for some other reason.
    cancel(&pool, &slot_id, &buyer)
        .await
        .expect("the buyer's own cancellation must succeed");

    // And now it is answered, so it cannot be cancelled again.
    let again = cancel(&pool, &slot_id, &buyer).await;
    let message = again
        .expect_err("an answered sale must not cancel")
        .to_string();
    assert!(
        message.contains("refunded"),
        "the refusal must name the state it is in: {message}"
    );
}

/// The settle-at-sale lane refuses, and names the mechanism that is missing.
#[tokio::test]
async fn cancelling_a_sale_that_already_paid_the_seller_refuses_rather_than_half_moving_money() {
    let Some(pool) = pool().await else { return };
    let seller = unique("canc5");
    let buyer = unique("ben");
    // escrow FALSE: the seller is credited the moment the sale is made.
    list_seller_with(&pool, &seller, 6_000, false).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    move_slot(&pool, &slot_id, Duration::minutes(30)).await;

    // The control: the seller really WAS credited at sale, so the refusal below is about that and
    // not about some other property of this listing.
    let credited = ledger_balance(&pool, &format!("seller:{seller}")).await;
    assert_ne!(
        credited, 0,
        "the non-escrow lane credits the seller at sale"
    );

    let refused = cancel(&pool, &slot_id, &buyer).await;
    let message = refused
        .expect_err("cancelling a settled sale must refuse until the reversal exists")
        .to_string();
    assert!(
        message.contains("that reversal is not built"),
        "the refusal must name the missing mechanism rather than being vague: {message}"
    );

    // Nothing moved on either side. Refunding the buyer here while leaving the seller credited
    // would pay both sides out of one payment.
    assert_eq!(
        ledger_balance(&pool, &format!("seller:{seller}")).await,
        credited,
        "a refused cancellation must not touch the seller's credit"
    );
}

/// The block-end job announces the fact, once the block has actually ended.
#[tokio::test]
async fn the_block_end_job_announces_the_window_that_just_opened() {
    let Some(pool) = pool().await else { return };
    let seller = unique("endj");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;
    // The end follows the capture, so it has landed here.
    capture_is(&pool, &capture_ref, "succeeded").await;

    // The control first: fired BEFORE the block ends, it must say nothing. Announcing an end that
    // has not happened is the same error `confirm_release` refuses at the other end of the window.
    move_slot(&pool, &slot_id, Duration::minutes(30)).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let early = service::ended_due(&mut tx, &capture_ref)
        .await
        .expect("ended");
    tx.commit().await.expect("commit");
    // Early is not "nothing, ever" — the job is put back to the block's end,
    // exactly: the instant the database holds, which is the clock the queue will claim it by.
    let end = slot_end(&pool, &slot_id).await;
    assert!(
        matches!(early, service::Timing::Later(at) if at == end),
        "a block that has not ended waits for its own end ({end}): {early:?}"
    );

    // Now it has ended — ninety minutes ago, so the two-hour window is open and not yet closed.
    move_slot(&pool, &slot_id, Duration::minutes(-150)).await;
    let mut tx = conn.begin().await.expect("begin");
    let service::Timing::Due(placed) = service::ended_due(&mut tx, &capture_ref)
        .await
        .expect("ended")
    else {
        panic!("a block that has ended announces it");
    };
    tx.commit().await.expect("commit");

    assert_eq!(placed.response["outcome"], "ended");
    // It moves NO money. This is an announcement, and an announcement that booked a movement
    // would be the most expensive kind of mistake in this file.
    assert!(
        placed
            .effects
            .as_slice()
            .iter()
            .all(|effect| !matches!(effect, ever_now_plugin_api::Effect::Money(_))),
        "the block-end announcement must move nothing: {:?}",
        placed.effects
    );
    // And it carries the deadline, which is the entire reason the mail is worth sending.
    let event = placed
        .effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            ever_now_plugin_api::Effect::Event(event) => Some(event),
            _ => None,
        })
        .expect("an event");
    assert_eq!(
        event.event_type,
        ever_now_plugin_auction::engine::SLOT_ENDED
    );
    assert!(
        event.data["refusal_closes"].is_string(),
        "the announcement must name when the right to refuse closes: {:?}",
        event.data
    );
    assert_eq!(
        event.data["buyer"], buyer,
        "it must name the buyer to reach"
    );
}

/// A block the buyer called off never ended, and nothing is announced about it.
#[tokio::test]
async fn a_cancelled_block_announces_no_ending() {
    let Some(pool) = pool().await else { return };
    let seller = unique("endc");
    let buyer = unique("ben");
    list_seller_with(&pool, &seller, 6_000, true).await;

    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;

    move_slot(&pool, &slot_id, Duration::minutes(30)).await;
    cancel(&pool, &slot_id, &buyer).await.expect("cancellation");

    // The job still fires — it was scheduled at the sale and nothing withdraws it. It must find
    // nothing to say: mailing "your block has ended" about a booking somebody cancelled is the
    // product failing to remember its own history.
    move_slot(&pool, &slot_id, Duration::minutes(-150)).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let announced = service::ended_due(&mut tx, &capture_ref)
        .await
        .expect("ended");
    tx.commit().await.expect("commit");
    assert!(
        matches!(announced, service::Timing::Never),
        "a cancelled block has no ending to announce: {announced:?}"
    );
}

/// The capture's rail call, in `state` (spec 033): the end and the start follow it.
async fn capture_is(pool: &PgPool, capture_ref: &str, state: &str) {
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key)
         VALUES ($1, 0, $2, 'capture', 'fake', 'auction', '{}'::jsonb, $3, $2)
         ON CONFLICT (movement_key) DO UPDATE SET state = $3",
    )
    .bind(engine::capture_movement_key(capture_ref))
    .bind(unique("rc"))
    .bind(state)
    .execute(pool)
    .await
    .expect("the capture's rail call");
}

/// The silence release decides "due" by the DATABASE's clock alone,
/// read after the slot's lock — the clock the queue claims the job by. Round 2 took the later of
/// the caller's clock and the database's, which mended a worker running behind and broke one
/// running ahead: it released before the window had closed. Now the decision takes no caller
/// clock at all. Ahead of the stored close by the database's clock — 20 seconds — the release is
/// put back to that close, exactly, with the gate still pending (any clock substituted that runs
/// ahead of the database's turns this red); a window closed a second ago by the database's clock
/// is released exactly once.
#[tokio::test]
async fn a_release_is_due_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let seller = unique("reldb");
    let buyer = unique("brel");
    list_seller_with(&pool, &seller, 6_000, true).await;
    let response = bid_and_apply(&pool, &seller, &buyer, 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;

    // The window closes 20 seconds from now by the database's clock: not yet.
    let release_at: OffsetDateTime = sqlx::query_scalar(
        "UPDATE p_auction.slot SET start_at = now() - interval '3 hours',
                end_at = now() - interval '2 hours', release_at = now() + interval '20 seconds'
          WHERE id = $1 RETURNING release_at",
    )
    .bind(&slot_id)
    .fetch_one(&pool)
    .await
    .expect("a close just ahead");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let early = service::release_due(&mut tx, &capture_ref)
        .await
        .expect("release");
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(early, service::Timing::Later(at) if at == release_at),
        "not yet due by the database's clock: put back to {release_at}: {early:?}"
    );

    // Closed a second ago by the database's clock: released, exactly once.
    refusal_window_closed(&pool, &slot_id).await;
    let mut tx = conn.begin().await.expect("begin");
    let released = service::release_due(&mut tx, &capture_ref)
        .await
        .expect("release")
        .into_placed()
        .expect("due by the database's clock");
    tx.commit().await.expect("commit");
    apply_placed(&pool, &released).await;
    let mut tx = conn.begin().await.expect("begin");
    let again = service::release_due(&mut tx, &capture_ref)
        .await
        .expect("release");
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(again, service::Timing::Never),
        "released exactly once: {again:?}"
    );
}

/// The auction close, likewise. A
/// close job claimed at the round's original close, moments after a bid moved that close later,
/// must not close the round early: by the database's clock the new close is 20 seconds ahead, so
/// the job is put back to it, exactly (a worker whose clock runs ahead would otherwise close
/// here). Due by
/// the database's clock, the round closes exactly once.
#[tokio::test]
async fn a_close_is_due_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let seller = unique("closedb");
    list_seller_with(&pool, &seller, 6_000, false).await;
    // A buy-now opens the round for the next slot.
    let opened = bid_and_apply(&pool, &seller, &unique("bopen"), 6_000, &unique("k")).await;
    assert_eq!(opened["outcome"], "won", "{opened}");

    let (round, scheduled): (String, OffsetDateTime) = sqlx::query_as(
        "UPDATE p_auction.round SET scheduled_close = now() + interval '20 seconds'
          WHERE seller = $1 AND status = 'open' RETURNING id, scheduled_close",
    )
    .bind(&seller)
    .fetch_one(&pool)
    .await
    .expect("an open round closing just ahead");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let early = service::close_due(&mut tx, &seller, Some(&round))
        .await
        .expect("close");
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(early, service::Timing::Later(at) if at == scheduled),
        "not yet due by the database's clock: put back to {scheduled}: {early:?}"
    );

    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second' WHERE id = $1",
    )
    .bind(&round)
    .execute(&pool)
    .await
    .expect("make the close due");
    let mut tx = conn.begin().await.expect("begin");
    let closed = service::close_due(&mut tx, &seller, Some(&round))
        .await
        .expect("close")
        .into_placed()
        .expect("due by the database's clock");
    tx.commit().await.expect("commit");
    assert_eq!(closed.response["outcome"], "lapsed", "{}", closed.response);
    apply_placed(&pool, &closed).await;
    let lapsed: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM p_auction.round WHERE seller = $1 AND status = 'lapsed'",
    )
    .bind(&seller)
    .fetch_one(&pool)
    .await
    .expect("rounds");
    assert_eq!(lapsed, 1, "the round closed exactly once");
    let mut tx = conn.begin().await.expect("begin");
    let again = service::close_due(&mut tx, &seller, Some(&round))
        .await
        .expect("close");
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(again, service::Timing::Never),
        "a closed round's job completes: {again:?}"
    );
}

/// The seller's transfer, likewise. Due 20 seconds from now by the
/// database's clock, it is put back to exactly that instant; due a second ago, it is booked.
#[tokio::test]
async fn a_transfer_is_due_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let seller = unique("xferdb");
    list_seller_with(&pool, &seller, 6_000, false).await;
    let response = bid_and_apply(&pool, &seller, &unique("bxfer"), 6_000, &unique("k")).await;
    let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
    let capture_ref = slot_capture_ref(&pool, &slot_id).await;
    capture_is(&pool, &capture_ref, "succeeded").await;
    let mut conn = pool.acquire().await.expect("connection");

    // The refusal window closes 20 seconds from now by the database's clock.
    let end: OffsetDateTime = sqlx::query_scalar(
        "UPDATE p_auction.slot SET start_at = now() - interval '2 hours 59 minutes 40 seconds',
                end_at = now() - interval '1 hour 59 minutes 40 seconds'
          WHERE id = $1 RETURNING end_at",
    )
    .bind(&slot_id)
    .fetch_one(&pool)
    .await
    .expect("a window closing just ahead");
    let due = end + engine::release_window(Duration::hours(1));
    let mut tx = conn.begin().await.expect("begin");
    let early = service::transfer_due(&mut tx, &capture_ref, Some(usd(5_400)), 0)
        .await
        .expect("transfer");
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(early, service::TransferDecision::Later { due: at } if at == due),
        "not yet due by the database's clock: put back to {due}: {early:?}"
    );

    refusal_window_closed(&pool, &slot_id).await;
    let mut tx = conn.begin().await.expect("begin");
    let booked = service::transfer_due(&mut tx, &capture_ref, Some(usd(5_400)), 0)
        .await
        .expect("transfer");
    tx.rollback().await.expect("rollback");
    assert!(
        matches!(booked, service::TransferDecision::Transfer(_)),
        "due by the database's clock: {booked:?}"
    );
}

/// The other half of the race: a bid into an open round is judged
/// closed or open by the DATABASE's clock, read after the listing lock — the clock the round's
/// close job is decided by — and not by the API server's. A server ten minutes BEHIND, bidding on
/// a round closed a second ago by the database's clock, is refused as closed rather than landing
/// the bid in a round its close job is about to close; a server ten minutes AHEAD, bidding on a
/// round still open for ten minutes by the database's clock, leads rather than being refused as
/// closed.
#[tokio::test]
async fn a_bid_is_judged_closed_by_the_database_clock_alone() {
    let Some(pool) = pool().await else { return };
    let seller = unique("biddb");
    list_seller_with(&pool, &seller, 6_000, false).await;
    let opened = bid_and_apply(&pool, &seller, &unique("bopen"), 6_000, &unique("k")).await;
    assert_eq!(opened["outcome"], "won", "{opened}");

    let bid_at = |seller: String, now: OffsetDateTime| {
        let pool = pool.clone();
        async move {
            let mut conn = pool.acquire().await.expect("connection");
            let mut tx = conn.begin().await.expect("begin");
            let placed = service::place_bid(
                &mut tx,
                &seller,
                &BidRequest {
                    bidder: unique("bidder"),
                    amount: usd(7_000),
                    idempotency_key: unique("k"),
                    rail_hold: None,
                    buyer_fee: None,
                },
                now,
                &AuctionPolicy::defaults(),
            )
            .await
            .expect("place_bid");
            tx.rollback().await.expect("rollback");
            placed.response
        }
    };

    // Closed a second ago by the database's clock; the API server's clock is ten minutes behind.
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 second'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&pool)
    .await
    .expect("close the round by the database's clock");
    let behind = bid_at(
        seller.clone(),
        OffsetDateTime::now_utc() - Duration::minutes(10),
    )
    .await;
    assert_eq!(behind["outcome"], "rejected", "{behind}");
    assert_eq!(behind["reason"], "the auction has closed", "{behind}");

    // Open for ten more minutes by the database's clock; the API server's clock is ten ahead.
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() + interval '10 minutes',
                hard_cap = now() + interval '1 hour'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&seller)
    .execute(&pool)
    .await
    .expect("reopen the round by the database's clock");
    let ahead = bid_at(
        seller.clone(),
        OffsetDateTime::now_utc() + Duration::minutes(10),
    )
    .await;
    assert_eq!(ahead["outcome"], "leading", "{ahead}");
}

/// On the ORDINARY lane — settled at the sale, so no
/// release job stands between the sale and the seller's transfer — a PARKED capture's transfer
/// waits (another guard period) rather than being skipped for good: a person may reconcile the
/// call as captured, and the seller is then owed it. The control: a DECLINED capture's transfer is
/// skipped, with the reason.
#[tokio::test]
async fn a_parked_capture_s_transfer_waits_on_the_ordinary_lane() {
    let Some(pool) = pool().await else { return };
    for state in ["parked", "declined"] {
        let seller = unique("xferpark");
        list_seller_with(&pool, &seller, 6_000, false).await;
        let response = bid_and_apply(&pool, &seller, &unique("bpark"), 6_000, &unique("k")).await;
        let slot_id = response["slot_id"].as_str().expect("slot id").to_owned();
        let capture_ref = slot_capture_ref(&pool, &slot_id).await;
        capture_is(&pool, &capture_ref, state).await;
        refusal_window_closed(&pool, &slot_id).await;
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let decision = service::transfer_due(&mut tx, &capture_ref, Some(usd(5_400)), 0)
            .await
            .expect("transfer");
        tx.rollback().await.expect("rollback");
        match (state, &decision) {
            ("parked", service::TransferDecision::Later { due }) => {
                assert!(*due > OffsetDateTime::now_utc(), "{due}");
            }
            ("declined", service::TransferDecision::Skip { why }) => {
                assert!(why.contains("`declined` at the rail"), "{why}");
            }
            _ => panic!("{state}: {decision:?}"),
        }
    }
}

/// The refusals of an action on an unpaid block read as sentences —
/// pinned word for word, so a lost line continuation (it left runs of fourteen spaces mid-sentence)
/// or the American "canceled" (the product spells it "cancelled") is caught here.
#[test]
fn the_unpaid_refusals_read_as_sentences() {
    use service::GateAction::{Cancel, Confirm, Refuse, Resolve};
    assert_eq!(
        service::never_paid_for(Cancel),
        "this block was never paid for: the payment's capture was declined, so there is nothing \
         to cancel and no money has moved"
    );
    assert_eq!(
        service::being_reconciled(Cancel),
        "this block's payment is being reconciled with the payment provider, so it cannot be \
         cancelled yet. Nothing has been changed; try again once it is settled"
    );
    for action in [Confirm, Refuse, Cancel, Resolve] {
        for sentence in [
            service::never_paid_for(action),
            service::being_reconciled(action),
        ] {
            assert!(!sentence.contains("  "), "{action:?}: {sentence}");
            assert!(!sentence.contains("canceled"), "{action:?}: {sentence}");
        }
    }
}
