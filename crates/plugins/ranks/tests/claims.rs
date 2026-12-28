// SPDX-License-Identifier: Apache-2.0
//! The rank lane against real Postgres and the real money path (spec 006).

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
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_ranks::{
    ClaimRequest, MANIFEST, MIGRATIONS, RankPolicy, board, day_of, place_claim,
};
use sqlx::{Acquire, PgPool, Row};
use time::OffsetDateTime;

const USD: Currency = Currency::Usd;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the rank lane is a money path"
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
            schema: "p_ranks",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("ranks migrations");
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
    sqlx::query(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint AS total
         FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
         WHERE a.key = $1",
    )
    .bind(account)
    .fetch_one(&mut *conn)
    .await
    .expect("balance query")
    .try_get("total")
    .expect("total column")
}

async fn claim_and_apply(
    pool: &PgPool,
    seller: &str,
    tag: &str,
    locale: &str,
    minor: i64,
    key: &str,
) -> serde_json::Value {
    claim_with_policy(
        pool,
        seller,
        tag,
        locale,
        minor,
        key,
        &RankPolicy::defaults(),
    )
    .await
}

/// The same claim, under a policy the caller names.
///
/// It exists for D90's blind spot: while `entry_minor` and `top_up_minor` both hold 500, a branch
/// reading the wrong field is completely invisible — every assertion passes because the two
/// values are identical. Proving the separation therefore needs two DIFFERENT values, which needs
/// a policy that is not `defaults()`.
async fn claim_with_policy(
    pool: &PgPool,
    seller: &str,
    tag: &str,
    locale: &str,
    minor: i64,
    key: &str,
    policy: &RankPolicy,
) -> serde_json::Value {
    claim_in_market(pool, seller, tag, locale, "human", minor, key, policy).await
}

/// The same claim, onto `market`'s board (D54): the tag index counts one market at a time.
#[allow(
    clippy::too_many_arguments,
    reason = "a test helper spelling out every coordinate of a board, each one named at the call"
)]
async fn claim_in_market(
    pool: &PgPool,
    seller: &str,
    tag: &str,
    locale: &str,
    market: &str,
    minor: i64,
    key: &str,
    policy: &RankPolicy,
) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: seller.to_owned(),
            tag: tag.to_owned(),
            locale: locale.to_owned(),
            market: market.to_owned(),
            amount: Money::from_minor(minor, USD),
            idempotency_key: key.to_owned(),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        policy,
    )
    .await
    .expect("place_claim");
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
    claimed.response
}

/// Scenario 1: a $10 claim books the money and lists the seller on today's board.
#[tokio::test]
async fn a_claim_books_the_money_and_lists_on_the_board() {
    let Some(pool) = pool().await else { return };
    let seller = unique("ranker");
    let tag = unique("design");

    let response = claim_and_apply(&pool, &seller, &tag, "", 1_000, &unique("k")).await;
    assert_eq!(response["outcome"], "claimed", "{response}");
    assert_eq!(
        response["charged_minor"], 1_000,
        "D115: a rank claim carries no fee, so a $10 claim charges $10"
    );

    // The obligation is discharged and the money settled: the payer owes nothing, and the
    // platform is owed the net (rank revenue is Ever Now's — spec 006's flagged default).
    assert_eq!(ledger_balance(&pool, &format!("payable:{seller}")).await, 0);

    let mut conn = pool.acquire().await.expect("connection");
    let rows = board(
        &mut conn,
        &tag,
        "",
        "human",
        day_of(OffsetDateTime::now_utc()),
        100,
    )
    .await
    .expect("board");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].seller, seller);
    assert_eq!(rows[0].paid_minor, 1_000);
    assert_eq!(rows[0].rank, 1);
}

/// Scenario 2: a top-up is ADDITIVE — one row, summed (D95 Q16, correcting D74 §2.12).
///
/// The amount is exactly the D90 (amended) minimum, which makes this the CONTROL for the two
/// rejection tests below: the same shape of request, one cent higher, is accepted. Without it a
/// green there proves nothing — a `place_claim` that refused every second claim of the day would
/// pass a rejection test and break the product.
///
/// # Why the name says "at the top-up minimum"
///
/// D90 (as amended) puts the minimum climb at $5, so a top-up "under the entry price" is a rule
/// that does not exist, and a test whose NAME stated it would state the opposite of the
/// specification. The amount is the minimum and the name says so. What the test is for —
/// additivity, which D95 keeps — is what the assertions below check.
#[tokio::test]
async fn a_top_up_is_additive_at_the_top_up_minimum() {
    let Some(pool) = pool().await else { return };
    let seller = unique("climber");
    let tag = unique("design");

    claim_and_apply(&pool, &seller, &tag, "", 500, &unique("k1")).await;
    let topped = claim_and_apply(&pool, &seller, &tag, "", 500, &unique("k2")).await;
    assert_eq!(topped["outcome"], "claimed", "{topped}");
    assert_eq!(
        topped["total_today_minor"], 1_000,
        "D95: a re-claim ADDS to the standing claim; it is never a `top up to X`"
    );

    let mut conn = pool.acquire().await.expect("connection");
    let rows = board(
        &mut conn,
        &tag,
        "",
        "human",
        day_of(OffsetDateTime::now_utc()),
        100,
    )
    .await
    .expect("board");
    assert_eq!(rows.len(), 1, "additive means one row, never two");
    assert_eq!(rows[0].paid_minor, 1_000);
}

/// D90: the minimum rank top-up is **$5**, and a climb under it is
/// refused with the number in the refusal.
///
/// # The control, and why it is the one that matters here
///
/// The scenario above is the control: a $5 top-up on a standing claim SUCCEEDS. Without it a green
/// here proves nothing — a `place_claim` that refused every second claim of the day would pass this
/// test and break the product. The pair is "at the minimum, yes; a cent under it, no".
///
/// Red against code that accepts 1 minor unit silently — the third of D90's three options, and
/// the one nobody chose.
#[tokio::test]
async fn a_top_up_below_five_dollars_is_refused() {
    let Some(pool) = pool().await else { return };
    let seller = unique("nudger");
    let tag = unique("design");

    // A standing claim exists, so the ENTRY branch is not the one under test.
    claim_and_apply(&pool, &seller, &tag, "", 500, &unique("k1")).await;

    let nudge = claim_and_apply(&pool, &seller, &tag, "", 499, &unique("k2")).await;
    assert_eq!(
        nudge["outcome"], "rejected",
        "a sub-$5 climb is refused (D90 as amended): {nudge}"
    );
    let reason = nudge["reason"].as_str().unwrap_or_default();
    assert!(
        reason.contains("500"),
        "D90.4: a refusal that does not state the minimum makes the caller guess — got: {reason}"
    );

    // Nothing moved: not the board, not the money.
    let mut conn = pool.acquire().await.expect("connection");
    let rows = board(
        &mut conn,
        &tag,
        "",
        "human",
        day_of(OffsetDateTime::now_utc()),
        100,
    )
    .await
    .expect("board");
    assert_eq!(
        rows[0].paid_minor, 500,
        "a refused climb must not reach the board"
    );
    drop(conn);
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{seller}")).await,
        0,
        "a rejection books nothing"
    );
}

/// D90 §2: `entry_minor` and `top_up_minor` are two SEPARATE fields, and each
/// branch must read its own.
///
/// # This is the only test that can see the bug it is for
///
/// Both fields default to 500 today, so a wiring error — the top-up branch reading `entry_minor`,
/// or the entry branch reading `top_up_minor` — is completely invisible to every other test in
/// this file: each assertion passes because the two values are identical. It would surface on the
/// day someone sets one of them back to 100, which is precisely the day D90 §2 reserves.
///
/// So this test sets them to DIFFERENT values and drives each branch through the gap between them:
/// with entry $7 and top-up $2, a $5 amount must be REFUSED as a first claim and ACCEPTED as a
/// climb. A branch reading the wrong field gets exactly one of those two backwards.
#[tokio::test]
async fn the_entry_and_top_up_minima_are_separate_fields() {
    let Some(pool) = pool().await else { return };
    let tag = unique("design");
    let policy = RankPolicy {
        entry_minor: 700,
        top_up_minor: 200,
    };

    // The ENTRY branch reads `entry_minor`: $5 is under $7, so the day's first claim is refused.
    let low = unique("firsttimer");
    let refused = claim_with_policy(&pool, &low, &tag, "", 500, &unique("k1"), &policy).await;
    assert_eq!(
        refused["outcome"], "rejected",
        "the first claim is gated by entry_minor (700), not by top_up_minor (200): {refused}"
    );

    // Control: the same account at the entry price gets on the board, so the refusal above is
    // about the number and not about the lane being shut.
    let seated = claim_with_policy(&pool, &low, &tag, "", 700, &unique("k2"), &policy).await;
    assert_eq!(seated["outcome"], "claimed", "{seated}");

    // The TOP-UP branch reads `top_up_minor`: $5 is over $2, so the same amount now succeeds —
    // and a cent under $2 does not.
    let climbed = claim_with_policy(&pool, &low, &tag, "", 500, &unique("k3"), &policy).await;
    assert_eq!(
        climbed["outcome"], "claimed",
        "a climb is gated by top_up_minor (200), not by entry_minor (700): {climbed}"
    );
    assert_eq!(climbed["total_today_minor"], 1_200);
    let nudged = claim_with_policy(&pool, &low, &tag, "", 199, &unique("k4"), &policy).await;
    assert_eq!(
        nudged["outcome"], "rejected",
        "and the top-up branch really does have a floor of its own: {nudged}"
    );
}

/// D90 (amended): a top-up below the top-up minimum is rejected and moves nothing.
///
/// The blind spot D90 names: while `entry_minor` and `top_up_minor` both hold 500, a branch that
/// read the wrong field is invisible to every assertion. So the policy here sets the two fields to
/// DIFFERENT values and proves each branch reads its own — an entry of 700 refused at 600 and
/// accepted at 700 while a top-up of 300 is accepted, then a top-up of 299 refused.
#[tokio::test]
async fn a_sub_minimum_top_up_is_rejected_and_each_branch_reads_its_own_field() {
    let Some(pool) = pool().await else { return };
    let seller = unique("nudger");
    let tag = unique("design");
    let policy = RankPolicy {
        entry_minor: 700,
        top_up_minor: 300,
    };

    // The entry branch reads `entry_minor` (700), not `top_up_minor` (300): 600 is above the
    // top-up minimum and must still be refused as an entry.
    let entry = claim_with_policy(&pool, &seller, &tag, "", 600, &unique("e1"), &policy).await;
    assert_eq!(entry["outcome"], "rejected", "{entry}");
    assert!(
        entry["reason"].as_str().unwrap_or("").contains("700"),
        "the refusal states the minimum: {entry}"
    );
    let entry = claim_with_policy(&pool, &seller, &tag, "", 700, &unique("e2"), &policy).await;
    assert_eq!(entry["outcome"], "claimed", "{entry}");

    // The top-up branch reads `top_up_minor` (300), not `entry_minor` (700): 300 climbs.
    let climb = claim_with_policy(&pool, &seller, &tag, "", 300, &unique("t1"), &policy).await;
    assert_eq!(climb["outcome"], "claimed", "{climb}");
    assert_eq!(climb["total_today_minor"], 1_000);

    // And one cent under it is refused, naming the number, with nothing booked.
    let before = ledger_balance(&pool, &format!("payable:{seller}")).await;
    let nudge = claim_with_policy(&pool, &seller, &tag, "", 299, &unique("t2"), &policy).await;
    assert_eq!(nudge["outcome"], "rejected", "{nudge}");
    assert!(
        nudge["reason"].as_str().unwrap_or("").contains("300"),
        "the refusal states the minimum: {nudge}"
    );
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{seller}")).await,
        before,
        "a rejected top-up books nothing"
    );

    // Under the launch defaults (both 500) the same 1¢ top-up that D90 was written for is
    // refused too — the ruling's own case, run against the shipped numbers.
    let seller = unique("penny");
    claim_and_apply(&pool, &seller, &tag, "", 500, &unique("p1")).await;
    let penny = claim_and_apply(&pool, &seller, &tag, "", 1, &unique("p2")).await;
    assert_eq!(penny["outcome"], "rejected", "{penny}");
}

/// Scenario 3: a first claim below the $5 entry is rejected and no money moves. The control —
/// $5 exactly passing — is scenario 2's first claim.
#[tokio::test]
async fn a_first_claim_below_the_entry_price_moves_nothing() {
    let Some(pool) = pool().await else { return };
    let seller = unique("cheap");
    let tag = unique("design");

    let response = claim_and_apply(&pool, &seller, &tag, "", 400, &unique("k")).await;
    assert_eq!(response["outcome"], "rejected", "{response}");
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{seller}")).await,
        0,
        "a rejection books nothing"
    );
    let mut conn = pool.acquire().await.expect("connection");
    let rows = board(
        &mut conn,
        &tag,
        "",
        "human",
        day_of(OffsetDateTime::now_utc()),
        100,
    )
    .await
    .expect("board");
    assert!(rows.is_empty(), "a rejected claim must not rank");
}

/// Scenario 4: a locale-scoped claim ranks only on that locale's board (D19 Phase 3.1) — the
/// boards are disjoint, and none is a roll-up of any other.
///
/// # Why a SIBLING locale is here and not just the unscoped board
///
/// Holding `de-be` against `""` alone proves the read is scoped but not that it is scoped
/// EXACTLY.
///
/// A naive prefix — `locale LIKE $2 || '%'` — is NOT the gap: with `$2 = ''` it matches every row,
/// so the unscoped board becomes a roll-up and the assertion below catches it. Measured, not
/// assumed. The shape that slips through is a region collapsed to its LANGUAGE while the unscoped
/// board stays exact, which is what a locale "normalisation" does the day someone adds one:
///
/// ```sql
/// CASE WHEN $2 = '' THEN locale = '' ELSE locale LIKE left($2, 2) || '%' END
/// ```
///
/// Restored, that predicate leaves the unscoped assertion GREEN and turns "de-be must not absorb
/// its sibling de-de" red at 2 rows where 1 is required — so the sibling is the detector here and
/// the original pair would have reported success. It is also the case a regional rollout actually
/// meets: Berlin's plumbers must not appear on Düsseldorf's board because the first two letters
/// agree.
///
/// The predicate is `locale = $2` today and this test is not reporting a defect. It is closing the
/// hole through which the defect would arrive unnoticed.
#[tokio::test]
async fn locale_scoped_boards_are_disjoint() {
    let Some(pool) = pool().await else { return };
    let (global, berlin_seller, dusseldorf_seller) =
        (unique("global"), unique("berlin"), unique("dusseldorf"));
    let tag = unique("plumber");

    claim_and_apply(&pool, &global, &tag, "", 1_000, &unique("kg")).await;
    claim_and_apply(&pool, &berlin_seller, &tag, "de-be", 2_000, &unique("kl")).await;
    claim_and_apply(
        &pool,
        &dusseldorf_seller,
        &tag,
        "de-de",
        3_000,
        &unique("kd"),
    )
    .await;

    let mut conn = pool.acquire().await.expect("connection");
    let today = day_of(OffsetDateTime::now_utc());
    let unscoped = board(&mut conn, &tag, "", "human", today, 100)
        .await
        .expect("board");
    let berlin = board(&mut conn, &tag, "de-be", "human", today, 100)
        .await
        .expect("board");
    let dusseldorf = board(&mut conn, &tag, "de-de", "human", today, 100)
        .await
        .expect("board");

    // Each board holds exactly its own seller. The counts are asserted as well as the names
    // because "contains mine" is true of a board that also contains everyone else's.
    assert_eq!(unscoped.len(), 1, "the unscoped board is not a roll-up");
    assert_eq!(unscoped[0].seller, global);
    assert_eq!(berlin.len(), 1, "de-be must not absorb its sibling de-de");
    assert_eq!(berlin[0].seller, berlin_seller);
    assert_eq!(
        dusseldorf.len(),
        1,
        "de-de must not absorb its sibling de-be"
    );
    assert_eq!(dusseldorf[0].seller, dusseldorf_seller);
}

/// Scenario 5: a replayed key returns the original response and books one capture.
#[tokio::test]
async fn a_replayed_claim_returns_the_original_and_books_once() {
    let Some(pool) = pool().await else { return };
    let seller = unique("replayer");
    let tag = unique("design");
    let key = unique("same");

    let first = claim_and_apply(&pool, &seller, &tag, "", 1_000, &key).await;
    let payable_after_first = ledger_balance(&pool, &format!("payable:{seller}")).await;
    let second = claim_and_apply(&pool, &seller, &tag, "", 1_000, &key).await;

    assert_eq!(first, second);
    assert_eq!(
        ledger_balance(&pool, &format!("payable:{seller}")).await,
        payable_after_first,
        "a replay moves nothing"
    );
    let mut conn = pool.acquire().await.expect("connection");
    let rows = board(
        &mut conn,
        &tag,
        "",
        "human",
        day_of(OffsetDateTime::now_utc()),
        100,
    )
    .await
    .expect("board");
    assert_eq!(rows[0].paid_minor, 1_000, "not doubled by the replay");
}

/// Scenario 6: yesterday's claims do not appear on today's board — every day is a fresh board
/// (D34), by classification rather than by sweep (D74 §2.16).
#[tokio::test]
async fn yesterdays_claims_are_not_todays_board() {
    let Some(pool) = pool().await else { return };
    let seller = unique("yesterday");
    let tag = unique("design");

    claim_and_apply(&pool, &seller, &tag, "", 1_000, &unique("k")).await;
    // Reclassify the claim to yesterday, directly — the mechanism under test is the day key.
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("UPDATE p_ranks.claim SET day = day - 1 WHERE seller = $1 AND tag = $2")
        .bind(&seller)
        .bind(&tag)
        .execute(&mut *conn)
        .await
        .expect("reclassify");

    let rows = board(
        &mut conn,
        &tag,
        "",
        "human",
        day_of(OffsetDateTime::now_utc()),
        100,
    )
    .await
    .expect("board");
    assert!(rows.is_empty(), "a fresh day is a fresh board (D34)");
}

/// Scenario 6's known-good control: the reclassified claim IS on the day it moved to, and
/// [`days`] offers that day to the archive spine.
///
/// Without this, scenario 6 above passes for the wrong reason. A `global_board` that returned
/// nothing for any past day, or a `days` that only ever answered "today", would satisfy
/// "yesterday's claims are not today's board" perfectly — while making every `/daily/{date}` URL
/// a permanent 404 and the archive an empty promise.
///
/// It matters here rather than only at the page, because freezing is STRUCTURAL: there is no
/// sweep and no frozen copy of the board, just the day key (D74 §2.16). The day-scoped read being
/// able to see a closed day is the entire archive.
#[tokio::test]
async fn a_closed_days_board_still_serves_that_days_claims() {
    let Some(pool) = pool().await else { return };
    let seller = unique("archived");
    let tag = unique("archive");

    claim_and_apply(&pool, &seller, &tag, "", 1_000, &unique("k")).await;
    // The target day is computed FIRST and bound, rather than written as `day - 1`: the same
    // value then drives the write and the reads, so a run that straddles midnight cannot rewind
    // to one day and interrogate another.
    let yesterday = day_of(OffsetDateTime::now_utc())
        .previous_day()
        .expect("there is always a day before today");
    let mut conn = pool.acquire().await.expect("connection");
    let moved = sqlx::query("UPDATE p_ranks.claim SET day = $1 WHERE seller = $2 AND tag = $3")
        .bind(yesterday)
        .bind(&seller)
        .bind(&tag)
        .execute(&mut *conn)
        .await
        .expect("reclassify");
    assert_eq!(
        moved.rows_affected(),
        1,
        "the fixture must actually move a claim, or the assertions below prove nothing"
    );

    let rows = ever_now_plugin_ranks::global_board(&mut conn, "", "human", yesterday, 10_000)
        .await
        .expect("global board");
    let row = rows
        .iter()
        .find(|row| row.seller == seller)
        .expect("a closed day's board still carries the claim that bought it");
    assert_eq!(
        row.paid_minor, 1_000,
        "the archived figure is what was paid on the day — freezing changes no money"
    );

    let listed = ever_now_plugin_ranks::days(&mut conn, 90)
        .await
        .expect("day list");
    assert!(
        listed.contains(&yesterday),
        "the archive spine must offer a day that has a board"
    );
}

/// The cross-tag read paths (home boards, tag index, day archive) see what the claim lane
/// wrote — same day, correct ordering, sums across tags.
#[tokio::test]
async fn cross_tag_read_paths_see_todays_claims() {
    let Some(pool) = pool().await else { return };
    let seller_a = unique("crosstag-a");
    let seller_b = unique("crosstag-b");
    let tag_one = unique("index-tag-one");
    let tag_two = unique("index-tag-two");

    // Seller A pays on TWO tags; seller B pays more than A's larger single claim but less than
    // A's sum — the global board must rank by the cross-tag SUM or this ordering comes out wrong.
    claim_and_apply(&pool, &seller_a, &tag_one, "", 900, &unique("xa1")).await;
    claim_and_apply(&pool, &seller_a, &tag_two, "", 700, &unique("xa2")).await;
    claim_and_apply(&pool, &seller_b, &tag_one, "", 1_200, &unique("xb1")).await;

    let mut conn = pool.acquire().await.expect("connection");
    let today = day_of(OffsetDateTime::now_utc());

    let rows = ever_now_plugin_ranks::global_board(&mut conn, "", "human", today, 10_000)
        .await
        .expect("global board");
    let position = |seller: &str| rows.iter().position(|row| row.seller == *seller);
    let (a, b) = (position(&seller_a), position(&seller_b));
    assert!(a.is_some(), "seller A must be on today's global board");
    assert!(b.is_some(), "seller B must be on today's global board");
    assert!(
        a.unwrap() < b.unwrap(),
        "A paid 1600 across two tags and B paid 1200 on one — the sum must rank A above B"
    );
    let row_a = &rows[a.unwrap()];
    assert_eq!(
        row_a.paid_minor, 1_600,
        "the global figure is the cross-tag sum"
    );

    let tags = ever_now_plugin_ranks::tag_index(&mut conn, today, "human", 100_000)
        .await
        .expect("tag index");
    let entry = tags
        .iter()
        .find(|t| t.tag == tag_one)
        .expect("a tag claimed today appears on the index");
    assert_eq!(
        entry.claims_today, 2,
        "both sellers claimed on tag one today"
    );
    assert_eq!(
        entry.paid_today_minor, 2_100,
        "index money is the day's sum on that tag"
    );
    assert_eq!(
        entry.top_today_minor, 1_200,
        "the top figure is the biggest single standing (B's 1,200), never the market's 2,100"
    );

    let days = ever_now_plugin_ranks::days(&mut conn, 5)
        .await
        .expect("day list");
    assert_eq!(
        days.first(),
        Some(&today),
        "the newest day with claims is today"
    );
}

/// A tag index row is ONE board: the tag's unscoped board in one market, the board
/// `/tag/{tag}?market=…` shows (the A–Z grid once said "plumbing 3" beside a tag page
/// that listed two, because the index added both markets and every locale).
///
/// The fixture is built so a query over more than that board gets every column wrong. On one tag:
///
///  - **A** claims twice on the unscoped human board, 600 then 900. Those are not two rows: the
///    claim table is keyed `(seller, tag, locale, market, day)` and an additive re-claim updates
///    the sum (D95 Q16), so A holds ONE position of 1,500.
///  - **B** claims 1,200 on that same board.
///  - **C** claims 1,800 on the same tag's `de`-scoped human board: a different board (D98).
///  - **D** claims 2,500 on the same tag's unscoped AGENT board: a different market (D54).
///
/// So the human row must read 2 ranks, 2,700 paid and a top of 1,500 (A's standing, not A's 900
/// payment), while a query over every board would answer 4, 7,000 and 2,500. The agent row is D's
/// board alone.
#[tokio::test]
async fn a_tag_index_row_is_the_one_board_its_tag_page_shows() {
    let Some(pool) = pool().await else { return };
    let seller_a = unique("topstanding-a");
    let seller_b = unique("topstanding-b");
    let seller_c = unique("topstanding-c");
    let seller_d = unique("topstanding-d");
    let tag = unique("top-standing-tag");
    let policy = RankPolicy::defaults();

    claim_and_apply(&pool, &seller_a, &tag, "", 600, &unique("ts-a1")).await;
    claim_and_apply(&pool, &seller_a, &tag, "", 900, &unique("ts-a2")).await;
    claim_and_apply(&pool, &seller_b, &tag, "", 1_200, &unique("ts-b1")).await;
    claim_and_apply(&pool, &seller_c, &tag, "de", 1_800, &unique("ts-c1")).await;
    claim_in_market(
        &pool,
        &seller_d,
        &tag,
        "",
        "agent",
        2_500,
        &unique("ts-d1"),
        &policy,
    )
    .await;

    let mut conn = pool.acquire().await.expect("connection");
    let today = day_of(OffsetDateTime::now_utc());

    let index = ever_now_plugin_ranks::tag_index(&mut conn, today, "human", 1_000_000)
        .await
        .expect("tag index");
    let row = index
        .iter()
        .find(|t| t.tag == tag)
        .expect("a tag ranked on today is on the index");
    assert_eq!(
        row.claims_today, 2,
        "two ranks on the unscoped human board: A's second claim topped up the row it held, C is \
         on the de board and D on the agent board"
    );
    assert_eq!(
        row.paid_today_minor, 2_700,
        "the paid column is what was paid onto THIS board, not the tag's every board"
    );
    assert_eq!(
        row.top_today_minor, 1_500,
        "the top column is this board's leader's standing (A's 600 + 900), not a payment"
    );
    // The figures are the tag board's own: the same board, read the way the tag page reads it.
    let board = ever_now_plugin_ranks::board(&mut conn, &tag, "", "human", today, 100)
        .await
        .expect("the tag's board");
    assert_eq!(
        i64::try_from(board.len()).expect("fits"),
        row.claims_today,
        "the index row and the tag page count the same ranks"
    );

    // The agent market's row is D's board alone.
    let agents = ever_now_plugin_ranks::tag_index(&mut conn, today, "agent", 1_000_000)
        .await
        .expect("agent tag index");
    let agent_row = agents
        .iter()
        .find(|t| t.tag == tag)
        .expect("the agent board is on the agent index");
    assert_eq!(
        (
            agent_row.claims_today,
            agent_row.paid_today_minor,
            agent_row.top_today_minor
        ),
        (1, 2_500, 2_500)
    );

    // The A–Z page is the same three columns by construction (they share `tag_rows`), and it is
    // asserted rather than assumed: the two orderings are two queries, and a page whose figures
    // disagreed with the ranking above it would be the defect `tag_rows` exists to prevent.
    let before = tag[..tag.len() - 1].to_owned();
    let alphabetical = ever_now_plugin_ranks::tags_by_name(&mut conn, today, "human", &before, 50)
        .await
        .expect("alphabetical page");
    let same = alphabetical
        .iter()
        .find(|t| t.tag == tag)
        .expect("the cursor page carries the tag it starts just before");
    assert_eq!(
        (
            same.claims_today,
            same.paid_today_minor,
            same.top_today_minor
        ),
        (row.claims_today, row.paid_today_minor, row.top_today_minor),
        "the A-Z grid and the busiest ranking must state the same numbers for the same tag"
    );

    // The holders behind the row are the board's own sellers: A and B, never C or D.
    let mut holders: Vec<String> =
        ever_now_plugin_ranks::tag_holders(&mut conn, std::slice::from_ref(&tag), "human", today)
            .await
            .expect("tag holders")
            .into_iter()
            .map(|(held, seller)| {
                assert_eq!(held, tag);
                seller
            })
            .collect();
    holders.sort();
    let mut expected = vec![seller_a.clone(), seller_b.clone()];
    expected.sort();
    assert_eq!(holders, expected);
}

/// The `/tags` A–Z grid: the alphabetical page walks the population by cursor, and the size the
/// page prints beside it counts TAGS, not the rows it happened to fetch.
#[tokio::test]
async fn the_alphabetical_page_walks_by_cursor_and_the_size_counts_tags() {
    let Some(pool) = pool().await else { return };
    // One shared stem, so the three tags are adjacent in the alphabetical order: this database is
    // shared and never reset, and a cursor walk starting anywhere else would be paging through
    // every other test's tags looking for these.
    let stem = unique("azgrid");
    let (a, b, c) = (
        format!("{stem}-alpha"),
        format!("{stem}-bravo"),
        format!("{stem}-charlie"),
    );
    let seller = unique("azgrid-seller");
    let rival = unique("azgrid-rival");

    // Claimed OUT of alphabetical order, and with money that would sort them in a THIRD order
    // (c, b, a) — so a page that came back in insertion order or in the busiest order fails here
    // rather than passing by coincidence.
    claim_and_apply(&pool, &seller, &c, "", 3_000, &unique("az1")).await;
    claim_and_apply(&pool, &seller, &a, "", 1_000, &unique("az2")).await;
    claim_and_apply(&pool, &seller, &b, "", 2_000, &unique("az3")).await;
    // A SECOND claim on one of the three: four claims, three tags. The size assertion below is
    // what turns that asymmetry into a detector — a count of claims would exceed a count of tags.
    claim_and_apply(&pool, &rival, &a, "", 1_500, &unique("az4")).await;

    let mut conn = pool.acquire().await.expect("connection");
    let today = day_of(OffsetDateTime::now_utc());

    // The stem itself is the cursor: a proper prefix sorts before its extensions, so this is the
    // position immediately below the first of the three, without naming it.
    let mut cursor = stem.clone();
    let mut seen: Vec<String> = Vec::new();
    for _ in 0..8 {
        let page = ever_now_plugin_ranks::tags_by_name(&mut conn, today, "human", &cursor, 2)
            .await
            .expect("alphabetical page");
        let Some(last) = page.last() else { break };
        cursor = last.tag.clone();
        // Only this test's tags are collected: the shared day holds thousands, and an assertion
        // that the pages contain NOTHING else would be a test about other tests.
        seen.extend(
            page.iter()
                .filter(|r| r.tag.starts_with(&stem))
                .map(|r| r.tag.clone()),
        );
        if seen.len() >= 3 {
            break;
        }
    }
    assert_eq!(
        seen,
        vec![a.clone(), b.clone(), c.clone()],
        "the grid pages alphabetically and the cursor is exclusive — a repeat here means a row is \
         served on two pages, and a different order means the grid is not an index"
    );

    // The page count and the population count must agree about what a tag is.
    let size = ever_now_plugin_ranks::tag_index_size(&mut conn, today, "human")
        .await
        .expect("tag index size");
    let everything = ever_now_plugin_ranks::tag_index(&mut conn, today, "human", 1_000_000)
        .await
        .expect("tag index");
    assert_eq!(
        size,
        i64::try_from(everything.len()).expect("tag count fits"),
        "the size is the number of TAGS with a claim today — four claims on three tags is three"
    );

    // The size is independent of the page: asking for one row must not shrink the population.
    let one_row = ever_now_plugin_ranks::tag_index(&mut conn, today, "human", 1)
        .await
        .expect("tag index");
    assert_eq!(one_row.len(), 1, "the limit still bounds the page");
    assert!(
        size >= 3,
        "this test alone minted three tags today, so the population cannot be smaller"
    );
}

#[tokio::test]
async fn seller_positions_mirror_the_board_ordering() {
    let Some(pool) = pool().await else { return };
    let tag = unique("pos-tag");
    let tag2 = unique("pos-tag2");
    let alice = unique("alice");
    let bob = unique("bob");

    // Alice claims $25, then Bob claims the SAME $25 — the board's tie-break gives the earlier
    // claim the higher rank, and the dashboard's numbers must say the same thing.
    claim_and_apply(&pool, &alice, &tag, "", 2_500, &unique("key")).await;
    claim_and_apply(&pool, &bob, &tag, "", 2_500, &unique("key")).await;
    // Bob also leads a second board outright.
    claim_and_apply(&pool, &bob, &tag2, "", 4_000, &unique("key")).await;

    let mut conn = pool.acquire().await.expect("connection");
    let day = ever_now_plugin_ranks::day_of(OffsetDateTime::now_utc());
    let bob_sees = ever_now_plugin_ranks::seller_positions(&mut conn, &bob, day)
        .await
        .expect("positions");
    assert_eq!(bob_sees.len(), 2, "one row per board Bob paid onto");
    // Biggest stake first: tag2 ($40, unchallenged #1).
    assert_eq!(bob_sees[0].tag, tag2);
    assert_eq!(bob_sees[0].rank, 1);
    assert_eq!(bob_sees[0].mine_minor, 4_000);
    assert_eq!(bob_sees[0].top_minor, 4_000);
    // On the tied board the EARLIER claim holds #1 — board()'s ordering, mirrored exactly.
    assert_eq!(bob_sees[1].tag, tag);
    assert_eq!(bob_sees[1].rank, 2);
    assert_eq!(bob_sees[1].top_minor, 2_500);

    let alice_sees = ever_now_plugin_ranks::seller_positions(&mut conn, &alice, day)
        .await
        .expect("positions");
    assert_eq!(
        alice_sees[0].rank, 1,
        "the earlier of two equal claims ranks first, exactly as board() orders the public page"
    );
}

// ── The home board's three additions: the quote, the counters, the feed ──────────────────────
//
// Every one of these reads a GLOBAL board, and the dev database is deliberately never reset — so
// each test claims under its OWN locale. A locale-scoped board is disjoint from the unscoped one
// every other test uses (D19 Phase 3.1), which turns a shared database into a private board
// without any resetting.

/// The claim widget's quote names the position an amount would actually take.
#[tokio::test]
async fn a_rank_quote_names_the_position_an_amount_would_take() {
    let Some(pool) = pool().await else { return };
    let locale = unique("q");
    let tag = unique("quote-tag");
    let day = day_of(OffsetDateTime::now_utc());

    // A board with two standings: $50 and $20.
    claim_and_apply(&pool, &unique("lead"), &tag, &locale, 5_000, &unique("k")).await;
    claim_and_apply(&pool, &unique("mid"), &tag, &locale, 2_000, &unique("k")).await;

    let mut conn = pool.acquire().await.expect("connection");
    // Above both: #1. Between them: #2. Below both: #3.
    let top = ever_now_plugin_ranks::rank_preview(&mut conn, &locale, "human", day, 9_000)
        .await
        .expect("quote");
    assert_eq!(top.rank, 1);
    assert_eq!(
        top.sellers, 2,
        "the board has two sellers whatever is quoted"
    );
    assert_eq!(top.top_minor, 5_000, "and one leader, at $50");

    let middle = ever_now_plugin_ranks::rank_preview(&mut conn, &locale, "human", day, 3_000)
        .await
        .expect("quote");
    assert_eq!(middle.rank, 2);

    let bottom = ever_now_plugin_ranks::rank_preview(&mut conn, &locale, "human", day, 500)
        .await
        .expect("quote");
    assert_eq!(bottom.rank, 3);
}

/// The tie rule, and the direction it errs in.
///
/// `global_board` breaks ties alphabetically, so what a tie is worth depends on a handle the
/// visitor has not chosen yet. The quote therefore reports the WORST outcome — a visitor told #3
/// who lands on #2 is pleased; one told #2 who lands on #3 was sold something that did not
/// arrive. The control is the amount one cent above the tie, which is not a tie and must quote
/// the better rank; without it, a quote that always answered "one worse" would pass too.
#[tokio::test]
async fn a_quote_that_ties_reports_the_rank_it_loses_the_tie_at() {
    let Some(pool) = pool().await else { return };
    let locale = unique("tie");
    let tag = unique("tie-tag");
    let day = day_of(OffsetDateTime::now_utc());

    claim_and_apply(&pool, &unique("held"), &tag, &locale, 3_000, &unique("k")).await;

    let mut conn = pool.acquire().await.expect("connection");
    let tied = ever_now_plugin_ranks::rank_preview(&mut conn, &locale, "human", day, 3_000)
        .await
        .expect("quote");
    assert_eq!(tied.rank, 2, "an exact tie is quoted as the loser of it");

    let over = ever_now_plugin_ranks::rank_preview(&mut conn, &locale, "human", day, 3_001)
        .await
        .expect("quote");
    assert_eq!(over.rank, 1, "one cent more is not a tie, and quotes as #1");
}

/// The counter pair counts the whole board, not the page — and a top-up moves the money without
/// moving the claim count, because a top-up updates a row rather than opening one.
#[tokio::test]
async fn board_counters_count_the_whole_board_and_top_ups_do_not_add_claims() {
    let Some(pool) = pool().await else { return };
    let locale = unique("c");
    let tag = unique("count-tag");
    let seller = unique("counter");
    let day = day_of(OffsetDateTime::now_utc());

    claim_and_apply(&pool, &seller, &tag, &locale, 1_000, &unique("k")).await;
    claim_and_apply(&pool, &unique("other"), &tag, &locale, 700, &unique("k")).await;

    let mut conn = pool.acquire().await.expect("connection");
    let before = ever_now_plugin_ranks::board_totals(&mut conn, &locale, "human", day)
        .await
        .expect("totals");
    assert_eq!(before.claims, 2);
    assert_eq!(before.paid_minor, 1_700);

    // A top-up: more money, same number of claims. Exactly `top_up_minor` — $5, because D90 (as
    // amended) puts a floor under the climb and a fixture paying under it would be testing the
    // refusal path by accident. It is read from the
    // policy rather than written as a literal, so it cannot drift the day the minimum moves.
    claim_and_apply(
        &pool,
        &seller,
        &tag,
        &locale,
        RankPolicy::defaults().top_up_minor,
        &unique("k"),
    )
    .await;
    let after = ever_now_plugin_ranks::board_totals(&mut conn, &locale, "human", day)
        .await
        .expect("totals");
    assert_eq!(
        after.claims, 2,
        "a top-up updates a row; it does not open one"
    );
    assert_eq!(
        after.paid_minor,
        1_700 + RankPolicy::defaults().top_up_minor
    );
}

/// The all-time counters add up every day: yesterday's claim counts beside today's, and the
/// day-scoped pair still counts today only — the control that the two reads differ.
#[tokio::test]
async fn all_time_counters_count_every_day_and_the_day_pair_counts_one() {
    let Some(pool) = pool().await else { return };
    let locale = unique("a");
    let tag = unique("alltime-tag");
    let day = day_of(OffsetDateTime::now_utc());

    claim_and_apply(&pool, &unique("today"), &tag, &locale, 1_200, &unique("k")).await;
    // Yesterday's standing, written where the board reads it: the claim row for that day.
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency)
         VALUES ($1, $2, $3, 'human', $4, 800, 'USD')",
    )
    .bind(unique("yesterday"))
    .bind(&tag)
    .bind(&locale)
    .bind(day - time::Duration::DAY)
    .execute(&pool)
    .await
    .expect("yesterday's claim");

    let mut conn = pool.acquire().await.expect("connection");
    let all = ever_now_plugin_ranks::board_totals_all(&mut conn, &locale, "human")
        .await
        .expect("all-time totals");
    assert_eq!(all.claims, 2, "yesterday's claim counts beside today's");
    assert_eq!(all.paid_minor, 2_000);
    let today = ever_now_plugin_ranks::board_totals(&mut conn, &locale, "human", day)
        .await
        .expect("today's totals");
    assert_eq!(
        (today.claims, today.paid_minor),
        (1, 1_200),
        "the day pair counts today only"
    );
    let agents = ever_now_plugin_ranks::board_totals_all(&mut conn, &locale, "agent")
        .await
        .expect("agent totals");
    assert_eq!(
        (agents.claims, agents.paid_minor),
        (0, 0),
        "markets are never mixed (D54)"
    );
}

/// The feed reads the standing, once per board position, newest first.
#[tokio::test]
async fn the_activity_feed_shows_one_row_per_board_position_newest_first() {
    let Some(pool) = pool().await else { return };
    let locale = unique("f");
    let tag = unique("feed-tag");
    let seller = unique("feeder");

    // $9, then a climb at the D90 minimum: the feed must show the STANDING (the sum), not the
    // last payment, which is what the assertion below pins. D90 (as amended) makes $5 the floor,
    // and a fixture under it would be refused rather than summed.
    let top_up = RankPolicy::defaults().top_up_minor;
    claim_and_apply(&pool, &seller, &tag, &locale, 900, &unique("k")).await;
    claim_and_apply(&pool, &seller, &tag, &locale, top_up, &unique("k")).await;

    let mut conn = pool.acquire().await.expect("connection");
    // Generous limit: this table is shared with every other test in the run, so the assertion is
    // about what is present and in what ORDER, never about which row happens to be first.
    let recent = ever_now_plugin_ranks::recent_claims(&mut conn, 200)
        .await
        .expect("recent");

    let mine: Vec<_> = recent.iter().filter(|item| item.seller == seller).collect();
    assert_eq!(
        mine.len(),
        1,
        "a top-up updates the claim row, so a seller appears once per board — not once per payment"
    );
    assert_eq!(
        mine[0].amount_minor,
        900 + top_up,
        "and carries the standing, not the last payment"
    );
    assert_eq!(mine[0].tag, tag);

    // Newest first, as a property of the whole result rather than of one row.
    //
    // Compared as INSTANTS, never as strings. RFC3339 fractional seconds are variable-width, so
    // `…:35.083892Z` and `…:35.08389Z` — the same instant to five digits, differing in the sixth —
    // sort the wrong way round lexically, because `Z` outranks a digit. The feed was correctly
    // ordered and this assertion said otherwise; a string sort here was testing the formatter.
    let stamps: Vec<OffsetDateTime> = recent
        .iter()
        .map(|item| {
            OffsetDateTime::parse(&item.at, &time::format_description::well_known::Rfc3339)
                .expect("the feed's stamps are RFC3339")
        })
        .collect();
    let mut sorted = stamps.clone();
    sorted.sort_unstable_by(|left, right| right.cmp(left));
    assert_eq!(stamps, sorted, "recent_claims must be ordered newest first");
}

/// The published fact carries what a live counter needs and cannot derive.
///
/// A running "paid today" total can only be maintained by adding the DELTA (the standing would
/// count the seller's whole day again on every top-up), and a claim count must move only when a
/// claim opens a row. Both facts have to be on the event or the counters cannot be live at all.
#[tokio::test]
async fn a_claim_publishes_its_delta_and_whether_it_opened_a_row() {
    let Some(pool) = pool().await else { return };
    let locale = unique("e");
    let tag = unique("event-tag");
    let seller = unique("publisher");

    let first = claim_events_of(&pool, &seller, &tag, &locale, 800, &unique("k")).await;

    // THREE audiences, asserted by TOPIC rather than by count. A count says a number changed; the
    // topics say who was told, which is the actual property — and the third one is the reason this
    // assertion is worth writing down.
    let topics: Vec<&str> = first.iter().map(|(topic, _)| topic.as_str()).collect();
    assert!(
        topics.iter().any(|topic| topic.starts_with("board/")),
        "the tag board was not told: {topics:?}"
    );
    assert!(
        topics.iter().any(|topic| topic.starts_with("boards/")),
        "the global board was not told: {topics:?}"
    );
    // 🔑 The seller who PAID. Both board topics belong to nobody — they are places — and the
    // outbound webhook fan-out only addresses an endpoint events on topics its account owns.
    // Without this the one party who spent money was the only one no machine could tell.
    assert!(
        topics.contains(&format!("seller/{seller}").as_str()),
        "the seller who paid for the claim was not told: {topics:?}"
    );
    assert_eq!(first.len(), 3, "one event per audience, and no more");

    for (_, event) in &first {
        assert_eq!(event["amount_minor"], 800, "the delta paid now");
        assert_eq!(event["total_today_minor"], 800);
        assert_eq!(event["first_claim"], true, "this claim opened the row");
    }

    let second = claim_events_of(&pool, &seller, &tag, &locale, 200, &unique("k")).await;
    for (_, event) in &second {
        assert_eq!(
            event["amount_minor"], 200,
            "the top-up alone, not the standing"
        );
        assert_eq!(
            event["total_today_minor"], 1_000,
            "and the standing beside it"
        );
        assert_eq!(
            event["first_claim"], false,
            "a top-up must not increment a claims counter"
        );
    }
}

/// Places a claim and returns its `rank.claimed` publications as (topic, payload), in order.
///
/// The topic is kept here, because a test that cannot see where a fact went cannot tell a third
/// audience from a duplicate, and the claimant is one: two of these
/// topics are BOARDS, which belong to nobody, and the third is the seller's own — the only one the
/// outbound webhook fan-out will deliver, because it addresses an endpoint only events on topics
/// its own account owns.
async fn claim_events_of(
    pool: &PgPool,
    seller: &str,
    tag: &str,
    locale: &str,
    minor: i64,
    key: &str,
) -> Vec<(String, serde_json::Value)> {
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
            amount: Money::from_minor(minor, USD),
            idempotency_key: key.to_owned(),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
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
    claimed
        .effects
        .as_slice()
        .iter()
        .filter_map(|effect| match effect {
            ever_now_plugin_api::Effect::Event(event) => {
                Some((event.topic.clone(), event.data.clone()))
            }
            _ => None,
        })
        .collect()
}

// ── WHEN a seller was ranked ─────────────────────────────────────────────────────────────────
//
// The claim row could never answer this: it is one row per DAY, and its `updated_at` moves on
// every top-up. `p_ranks.tenure` states the two moments once per (seller, board) — the first
// appearance and the latest claim — and these tests hold the properties the surfaces above rely
// on: the first appearance never moves once set, the latest claim always does, and a claim row
// with no tenure behind it still ranks.
//
// Every one of these places its claims at a NAMED instant rather than "now", because the whole
// subject is the difference between two moments. `place_claim` already takes `now` — the same
// reading that decides the claim's day — so a test can state a history without waiting for one.

/// Places a claim as of `now`, so a test can write a seller's history rather than wait for it.
///
/// The claim lands on `now`'s UTC day, exactly as it would have on the day itself: this is the
/// real writer on the real money path, not a fixture inserted behind it. That is what makes
/// "ranked since the 1st, claimed today" a fact these tests can construct AND the product can
/// produce.
async fn claim_at(
    pool: &PgPool,
    seller: &str,
    tag: &str,
    locale: &str,
    minor: i64,
    key: &str,
    now: OffsetDateTime,
) -> serde_json::Value {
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
            amount: Money::from_minor(minor, USD),
            idempotency_key: key.to_owned(),
            rail_ref: None,
        },
        now,
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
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
    claimed.response
}

/// RFC3339 as the crate emits it, so a test compares the strings the wire actually carries.
fn rfc3339_utc(at: OffsetDateTime) -> String {
    at.format(&time::format_description::well_known::Rfc3339)
        .expect("rfc3339")
}

/// A moment as Postgres can hold it: `TIMESTAMPTZ` keeps only microseconds, and this machine's clock
/// hands out hundreds of nanoseconds, so a value read back is not bit-identical to the one
/// written.
///
/// Every test below starts its clock here rather than loosening its assertions to a tolerance,
/// and the difference matters: the point of these tests is that ONE instant reaches the claim
/// row, both tenure columns and the published event, so every comparison has to be an exact
/// equality. A `within(1ms)` assertion would pass just as happily if `place_claim` had read the
/// clock four separate times, which is the bug the shape exists to prevent.
fn as_stored(at: OffsetDateTime) -> OffsetDateTime {
    at.replace_nanosecond((at.nanosecond() / 1_000) * 1_000)
        .expect("truncating to microseconds is always in range")
}

/// The tenure row for one board, as the table holds it.
async fn tenure_of(
    pool: &PgPool,
    seller: &str,
    tag: &str,
    locale: &str,
) -> Option<(OffsetDateTime, OffsetDateTime)> {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT ranked_since, last_claimed_at FROM p_ranks.tenure
         WHERE seller = $1 AND tag = $2 AND locale = $3 AND market = 'human'",
    )
    .bind(seller)
    .bind(tag)
    .bind(locale)
    .fetch_optional(&mut *conn)
    .await
    .expect("tenure query")
    .map(|row| {
        (
            row.try_get("ranked_since").expect("ranked_since"),
            row.try_get("last_claimed_at").expect("last_claimed_at"),
        )
    })
}

/// A claim row exactly as a pod that predates `p_ranks.tenure` wrote one: the day row and its
/// `updated_at`, and NO tenure row behind it.
///
/// This is the shape the backfill exists for, and the shape the board's LEFT JOIN exists for. It
/// is written with raw SQL on purpose — `place_claim` cannot produce it any more, which is
/// precisely why a test that used `place_claim` here would prove nothing about the old rows.
async fn old_pod_claim(pool: &PgPool, seller: &str, tag: &str, minor: i64, at: OffsetDateTime) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency,
                                    updated_at)
         VALUES ($1, $2, '', 'human', ($3::timestamptz)::date, $4, 'USD', $3)",
    )
    .bind(seller)
    .bind(tag)
    .bind(at)
    .bind(minor)
    .execute(&mut *conn)
    .await
    .expect("old-pod claim row");
}

/// Runs the backfill migration's exact bytes — not a copy of them that could drift.
async fn run_backfill(pool: &PgPool) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::raw_sql(ever_now_plugin_ranks::TENURE_BACKFILL_SQL)
        .execute(&mut *conn)
        .await
        .expect("backfill");
}

/// The first appearance is set once and never moves; the latest claim moves on every claim.
#[tokio::test]
async fn tenure_holds_the_first_appearance_still_and_the_latest_claim_current() {
    let Some(pool) = pool().await else { return };
    let seller = unique("tenured");
    let tag = unique("tenure-tag");
    let now = as_stored(OffsetDateTime::now_utc());
    let first = now - time::Duration::days(3);

    claim_at(&pool, &seller, &tag, "", 1_000, &unique("k"), first).await;
    let (since, last) = tenure_of(&pool, &seller, &tag, "")
        .await
        .expect("a claim writes a tenure row");
    assert_eq!(since, first, "the first claim IS the first appearance");
    assert_eq!(last, first, "and it is also the latest claim, for now");

    // A second claim, three days later — a different day, so a different claim ROW. The claim
    // table cannot say the seller was here on the first day any more; the tenure row can.
    claim_at(&pool, &seller, &tag, "", 500, &unique("k"), now).await;
    let (since_after, last_after) = tenure_of(&pool, &seller, &tag, "")
        .await
        .expect("tenure row");
    assert_eq!(
        since_after, first,
        "a later claim must never re-date a seller's history"
    );
    assert_eq!(last_after, now, "the latest claim is the latest claim");

    // And the board — the surface a reader sees — states the same two moments.
    let mut conn = pool.acquire().await.expect("connection");
    let rows = board(&mut conn, &tag, "", "human", day_of(now), 10)
        .await
        .expect("board");
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].ranked_since.as_deref(),
        Some(rfc3339_utc(first).as_str()),
        "the row states when this seller FIRST appeared, not when today's row opened"
    );
    assert_eq!(rows[0].last_claimed_at, rfc3339_utc(now));
}

/// A pod running behind cannot drag either moment backwards — and cannot trip the table's CHECK.
///
/// This is the failure the LEAST/GREATEST in `record_tenure` exists to prevent, and it is on the
/// money path: a claim refused because two API pods disagree by 300 ms is a paid placement that
/// did not happen. The skew here is minutes rather than milliseconds so the assertion is about
/// the rule and not about how fast the test ran.
#[tokio::test]
async fn a_pod_with_a_slow_clock_cannot_move_the_tenure_backwards() {
    let Some(pool) = pool().await else { return };
    let seller = unique("skewed");
    let tag = unique("skew-tag");
    let now = as_stored(OffsetDateTime::now_utc());
    let behind = now - time::Duration::minutes(5);

    claim_at(&pool, &seller, &tag, "", 1_000, &unique("k"), now).await;
    // The same board, the same UTC day, from a pod five minutes behind. It must be ACCEPTED.
    let response = claim_at(&pool, &seller, &tag, "", 500, &unique("k"), behind).await;
    assert_eq!(
        response["outcome"], "claimed",
        "clock skew must never refuse a claim: {response}"
    );

    let (since, last) = tenure_of(&pool, &seller, &tag, "").await.expect("tenure");
    assert_eq!(since, behind, "a first appearance only ever gets EARLIER");
    assert_eq!(last, now, "a latest claim only ever gets LATER");
}

/// A claim row written before the tenure table existed still ranks — and the backfill dates it.
#[tokio::test]
async fn an_old_pods_claim_still_ranks_and_the_backfill_dates_it() {
    let Some(pool) = pool().await else { return };
    let seller = unique("legacy");
    let tag = unique("legacy-tag");
    let today = as_stored(OffsetDateTime::now_utc());

    old_pod_claim(&pool, &seller, &tag, 2_000, today).await;
    assert!(
        tenure_of(&pool, &seller, &tag, "").await.is_none(),
        "the control: this row has no tenure behind it, which is the whole point"
    );

    // The board must still list them. A seller who PAID is never delisted by missing history.
    let mut conn = pool.acquire().await.expect("connection");
    let rows = board(&mut conn, &tag, "", "human", day_of(today), 10)
        .await
        .expect("board");
    assert_eq!(
        rows.len(),
        1,
        "the money fact ranks with or without a tenure"
    );
    assert_eq!(rows[0].paid_minor, 2_000);
    assert_eq!(
        rows[0].ranked_since, None,
        "and it says nothing rather than inventing a date"
    );
    drop(conn);

    run_backfill(&pool).await;
    let (since, last) = tenure_of(&pool, &seller, &tag, "")
        .await
        .expect("the backfill dates a pre-existing seller");
    assert_eq!(since, today, "MIN(updated_at) of the rows that existed");
    assert_eq!(last, today, "and MAX of the same");
}

/// Re-running the backfill is safe, and it never overwrites the better fact.
///
/// A rolling deploy can leave one gap — an old pod writing a claim row after the migration ran.
/// The operator's repair is to run these bytes again, which is only safe if a tenure row that
/// already exists survives it. It must, because an existing row can be EARLIER than any aggregate
/// of the day rows.
#[tokio::test]
async fn the_backfill_is_idempotent_and_never_overwrites_a_standing_row() {
    let Some(pool) = pool().await else { return };
    let seller = unique("healed");
    let tag = unique("heal-tag");
    let now = as_stored(OffsetDateTime::now_utc());
    let long_ago = now - time::Duration::days(30);

    // A real claim today, so the tenure row says "ranked since today"...
    claim_at(&pool, &seller, &tag, "", 1_000, &unique("k"), now).await;
    // ...and an OLDER claim row appears behind it, as an old pod on a rolling deploy would write
    // one: same board, an earlier day, no tenure write.
    old_pod_claim(&pool, &seller, &tag, 1_000, long_ago).await;

    run_backfill(&pool).await;
    let (since, last) = tenure_of(&pool, &seller, &tag, "").await.expect("tenure");
    assert_eq!(
        since, now,
        "ON CONFLICT DO NOTHING: the standing row is never replaced by an aggregate"
    );
    assert_eq!(last, now);

    // Twice more, to prove the bytes are re-runnable rather than merely run-once.
    run_backfill(&pool).await;
    run_backfill(&pool).await;
    let (since_again, _) = tenure_of(&pool, &seller, &tag, "").await.expect("tenure");
    assert_eq!(since_again, since, "running it again changes nothing");

    // The healing path the operator actually has: the seller's NEXT claim recomputes the first
    // appearance from their own claim rows, and finds the 30-day-old one.
    claim_at(&pool, &seller, &tag, "", 500, &unique("k"), now).await;
    let (healed, _) = tenure_of(&pool, &seller, &tag, "").await.expect("tenure");
    assert_eq!(
        healed, long_ago,
        "place_claim reads the claim rows, so the next claim closes the gap the backfill could not"
    );
}

/// The profile's per-tag rank list: every board the seller ever paid onto, with today's standing
/// where they hold one — including the boards they are NOT on today, which is the fact
/// `seller_positions` (today only) cannot state.
#[tokio::test]
async fn seller_boards_lists_every_board_ever_paid_onto_with_todays_standing() {
    let Some(pool) = pool().await else { return };
    let seller = unique("many-boards");
    let rival = unique("rival");
    let locale = unique("sb");
    let held = unique("held-tag");
    let lapsed = unique("lapsed-tag");
    let now = as_stored(OffsetDateTime::now_utc());
    let week = now - time::Duration::days(7);

    // A board they hold today, behind a rival who paid more.
    claim_at(&pool, &rival, &held, &locale, 5_000, &unique("k"), now).await;
    claim_at(&pool, &seller, &held, &locale, 2_000, &unique("k"), now).await;
    // A board they were ranked on a week ago and have not returned to.
    claim_at(&pool, &seller, &lapsed, &locale, 3_000, &unique("k"), week).await;

    let mut conn = pool.acquire().await.expect("connection");
    let boards = ever_now_plugin_ranks::seller_boards(&mut conn, &seller, day_of(now), 20)
        .await
        .expect("seller_boards");
    assert_eq!(boards.len(), 2, "one row per board ever paid onto");

    // Today's stake orders first.
    assert_eq!(boards[0].tag, held);
    assert_eq!(boards[0].ranked_since, rfc3339_utc(now));
    let today = boards[0].today.as_ref().expect("a standing held today");
    assert_eq!(today.rank, 2, "the rival paid more");
    assert_eq!(today.paid_minor, 2_000);
    assert_eq!(today.top_minor, 5_000, "and the row says what #1 paid");

    // The lapsed board is still listed, with no standing — the fact only tenure can carry.
    assert_eq!(boards[1].tag, lapsed);
    assert_eq!(
        boards[1].ranked_since,
        rfc3339_utc(week),
        "ranked since the day they were here"
    );
    assert_eq!(boards[1].last_claimed_at, rfc3339_utc(week));
    assert!(
        boards[1].today.is_none(),
        "they hold no position today, and the profile must say so rather than imply one"
    );
}

/// A cross-tag board aggregates the two moments the way their meanings do.
#[tokio::test]
async fn the_all_time_board_reports_the_earliest_appearance_and_the_latest_claim() {
    let Some(pool) = pool().await else { return };
    let seller = unique("across");
    let locale = unique("ag");
    let early = unique("early-tag");
    let late = unique("late-tag");
    let now = as_stored(OffsetDateTime::now_utc());
    let old = now - time::Duration::days(10);

    claim_at(&pool, &seller, &early, &locale, 1_000, &unique("k"), old).await;
    claim_at(&pool, &seller, &late, &locale, 1_000, &unique("k"), now).await;

    let mut conn = pool.acquire().await.expect("connection");
    let rows = ever_now_plugin_ranks::all_time_board(&mut conn, &locale, "human", 10)
        .await
        .expect("all-time board");
    let row = rows
        .iter()
        .find(|row| row.seller == seller)
        .expect("the seller is on the all-time board");
    assert_eq!(
        row.ranked_since.as_deref(),
        Some(rfc3339_utc(old).as_str()),
        "the EARLIEST of their boards' first appearances"
    );
    assert_eq!(
        row.last_claimed_at,
        rfc3339_utc(now),
        "and the LATEST claim among the rows summed"
    );
    assert_eq!(row.paid_minor, 2_000, "the sum is untouched by the join");
}

/// The `rank.claimed` event carries the server's reading of WHEN, so a live-patched row can say
/// it without consulting the browser's clock — the one clock in the exchange nobody verified.
#[tokio::test]
async fn a_claim_event_carries_the_moment_the_server_stamped_it() {
    let Some(pool) = pool().await else { return };
    let seller = unique("stamped");
    let tag = unique("stamp-tag");
    let locale = unique("st");

    let events = claim_events_of(&pool, &seller, &tag, &locale, 1_000, &unique("k")).await;
    assert!(!events.is_empty(), "a claim publishes at least one event");
    for (_, event) in &events {
        let at = event["at"].as_str().expect("the event states when");
        let parsed = OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339)
            .expect("the event's `at` is RFC3339 a client can parse");
        let drift = (OffsetDateTime::now_utc() - parsed).abs();
        assert!(
            drift < time::Duration::minutes(5),
            "the stamp is this claim's own moment, not an epoch default: {at}"
        );
    }
}

/// **The string-sort trap, pinned so the feed's own test cannot fall into it.**
///
/// `recent_claims` orders correctly, and an assertion that compared RFC3339 strings would disagree
/// with it. Fractional seconds are VARIABLE width — `time` trims a trailing zero —
/// so two stamps that are the same instant to five digits and differ in the sixth compare the wrong
/// way round: `Z` (0x5A) outranks any digit, so the SHORTER string sorts higher.
///
/// This needs no database and no timing. It is two real values that sort wrongly as
/// strings, asserted both ways: the lexical comparison is wrong, the temporal one is right. A
/// future reader who "simplifies" the assertion to a string sort turns this test red first.
#[test]
fn rfc3339_stamps_must_be_compared_as_instants_and_not_as_strings() {
    let later = "2026-09-14T04:52:35.083892Z";
    let earlier = "2026-09-14T04:52:35.08389Z";

    assert!(
        earlier > later,
        "the trap itself: lexically the SHORTER stamp sorts higher, because `Z` outranks a digit \
         — so a string sort reports the earlier instant as the later one"
    );

    let rfc = &time::format_description::well_known::Rfc3339;
    let later = OffsetDateTime::parse(later, rfc).expect("rfc3339");
    let earlier = OffsetDateTime::parse(earlier, rfc).expect("rfc3339");
    assert!(
        later > earlier,
        "parsed, the order is the true one — which is what the feed's assertion must use"
    );
}

/// `tag_totals`: every unscoped board a seller ever paid onto in one market, biggest total stake
/// first and capped — and, given a day, only the boards they had paid onto by then, which is what
/// keeps a closed day's tags line from growing after the day closed.
#[tokio::test]
async fn tag_totals_order_a_sellers_boards_by_everything_paid_onto_each() {
    let Some(pool) = pool().await else { return };
    let seller = unique("totals");
    let (steady, old, fresh) = (unique("tts"), unique("tto"), unique("ttf"));
    let now = OffsetDateTime::now_utc();
    let yesterday = now - time::Duration::days(1);

    // `steady` is 9 + 5 across two days and outranks `old`'s single 10 only as a SUM; `fresh` is
    // today's 6.
    claim_at(
        &pool,
        &seller,
        &steady,
        "",
        900,
        &unique("k"),
        now - time::Duration::days(3),
    )
    .await;
    claim_at(&pool, &seller, &steady, "", 500, &unique("k"), now).await;
    claim_at(&pool, &seller, &old, "", 1_000, &unique("k"), yesterday).await;
    claim_at(&pool, &seller, &fresh, "", 600, &unique("k"), now).await;
    // Bigger than any of them and still not listed: a locale-scoped board, and the agent market.
    claim_at(
        &pool,
        &seller,
        &unique("ttl"),
        "de-be",
        9_000,
        &unique("k"),
        now,
    )
    .await;
    let agent = unique("tta");
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency)
         VALUES ($1, $2, '', 'agent', $3, 9000, 'USD')",
    )
    .bind(&seller)
    .bind(&agent)
    .bind(day_of(now))
    .execute(&mut *conn)
    .await
    .expect("an agent-market claim");

    let sellers = std::slice::from_ref(&seller);
    let every = ever_now_plugin_ranks::tag_totals(&mut conn, sellers, "human", None, 6)
        .await
        .expect("tag_totals");
    assert_eq!(
        every.get(&seller),
        Some(&vec![steady.clone(), old.clone(), fresh.clone()]),
        "by the sum across days, the unscoped human boards only: {every:?}"
    );

    let by_yesterday =
        ever_now_plugin_ranks::tag_totals(&mut conn, sellers, "human", Some(yesterday.date()), 6)
            .await
            .expect("tag_totals");
    assert_eq!(
        by_yesterday.get(&seller),
        Some(&vec![old.clone(), steady.clone()]),
        "through yesterday: today's stake on `steady` and today's `fresh` are not counted yet"
    );

    let capped = ever_now_plugin_ranks::tag_totals(&mut conn, sellers, "human", None, 2)
        .await
        .expect("tag_totals");
    assert_eq!(
        capped.get(&seller),
        Some(&vec![steady, old]),
        "capped per seller"
    );

    // The control for the two exclusions: those claims are real, and list where they belong.
    let agents = ever_now_plugin_ranks::tag_totals(&mut conn, sellers, "agent", None, 6)
        .await
        .expect("tag_totals");
    assert_eq!(agents.get(&seller), Some(&vec![agent]));
    assert!(
        ever_now_plugin_ranks::tag_totals(&mut conn, &[], "human", None, 6)
            .await
            .expect("tag_totals")
            .is_empty(),
        "no sellers, no query and no rows"
    );
}

/// **The Teams board is the third segment, and nothing else is** (spec 032 FR-001, FR-002, D118).
///
/// A claim naming `team` lands on `(tag, locale, team, day)` with its tenure, and is on that board
/// only; a market that is not one of the three is refused naming all three, before anything is
/// written; and the two widened CHECKs carry their explicit names and still refuse a value the
/// plugin would never write. The `team` row inserted raw beside it is the control: the CHECK
/// refuses the word, not the insert.
#[tokio::test]
async fn the_teams_board_is_a_third_segment_and_nothing_else_is() {
    let Some(pool) = pool().await else { return };
    let team = unique("crew");
    let tag = unique("teamtag");
    let policy = RankPolicy::defaults();

    let response =
        claim_in_market(&pool, &team, &tag, "", "team", 500, &unique("k"), &policy).await;
    assert_eq!(response["outcome"], "claimed", "{response}");
    assert_eq!(response["market"], "team", "{response}");
    assert_eq!(
        response["charged_minor"], 500,
        "D115: a team's $5 claim charges $5"
    );

    let mut conn = pool.acquire().await.expect("connection");
    let today = day_of(OffsetDateTime::now_utc());
    let on_teams = board(&mut conn, &tag, "", "team", today, 100)
        .await
        .expect("board");
    assert_eq!(
        on_teams
            .iter()
            .map(|row| row.seller.as_str())
            .collect::<Vec<_>>(),
        vec![team.as_str()]
    );
    for other in ["human", "agent"] {
        assert!(
            board(&mut conn, &tag, "", other, today, 100)
                .await
                .expect("board")
                .is_empty(),
            "a team's claim is on the Teams board only, not on `{other}`"
        );
    }
    let tenure: Vec<String> =
        sqlx::query_scalar("SELECT market FROM p_ranks.tenure WHERE seller = $1 AND tag = $2")
            .bind(&team)
            .bind(&tag)
            .fetch_all(&mut *conn)
            .await
            .expect("tenure");
    assert_eq!(tenure, vec!["team".to_owned()]);

    // A market that is not a board is refused, in words naming the three that are.
    let mut tx = conn.begin().await.expect("begin");
    let refused = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: team.clone(),
            payer: team.clone(),
            tag: tag.clone(),
            locale: String::new(),
            market: "robot".to_owned(),
            amount: Money::from_minor(500, USD),
            idempotency_key: unique("k"),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &policy,
    )
    .await
    .expect_err("`robot` is not a board");
    let words = refused.to_string();
    for market in ever_now_plugin_ranks::MARKETS {
        assert!(
            words.contains(market),
            "the refusal names `{market}`: {words}"
        );
    }
    drop(tx);

    // The constraints, by the names the migration gave them.
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT conname::text FROM pg_constraint
          WHERE conrelid IN ('p_ranks.claim'::regclass, 'p_ranks.tenure'::regclass)
            AND conname IN ('claim_market', 'tenure_market', 'claim_market_check',
                            'tenure_market_check')
          ORDER BY conname",
    )
    .fetch_all(&mut *conn)
    .await
    .expect("constraint names");
    assert_eq!(names, vec!["claim_market", "tenure_market"]);
    // And what each admits and refuses, on a raw insert into each table: the names alone would
    // pass over a CHECK that had kept the old two values.
    let claim = |market: &str| {
        format!(
            "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency)
             VALUES ('{}', '{}', '', '{market}', CURRENT_DATE, 500, 'USD')",
            unique("raw"),
            unique("rawtag")
        )
    };
    admits_team_and_refuses_robot(&mut conn, claim, "claim_market").await;
    let tenure = |market: &str| {
        format!(
            "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
             VALUES ('{}', '{}', '', '{market}', now(), now())",
            unique("rawten"),
            unique("rawtentag")
        )
    };
    admits_team_and_refuses_robot(&mut conn, tenure, "tenure_market").await;
}

/// One raw insert per market into one table, on a transaction of its own (a refused insert aborts
/// the one it ran in): `team` is admitted — the control — and `robot` is refused by `constraint`,
/// the name the migration gave the CHECK. Rolled back: the rows are a probe, not data.
async fn admits_team_and_refuses_robot(
    conn: &mut sqlx::PgConnection,
    insert: impl Fn(&str) -> String,
    constraint: &str,
) {
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("begin");
    if let Err(error) = sqlx::raw_sql(sqlx::AssertSqlSafe(insert("team")))
        .execute(&mut *tx)
        .await
    {
        panic!("the control: `team` is a value `{constraint}` admits: {error}");
    }
    let error = sqlx::raw_sql(sqlx::AssertSqlSafe(insert("robot")))
        .execute(&mut *tx)
        .await
        .expect_err("`robot` is not a value the CHECK admits");
    assert!(error.to_string().contains(constraint), "{error}");
    drop(tx);
}
