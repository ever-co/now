// SPDX-License-Identifier: Apache-2.0
//! A rank claim is money that actually moves — proved at the rail, not at the board.
//!
//! # The defect this file exists for
//!
//! The rank lane is Ever Now's revenue line (D34): a claim buys a placement that is live from the
//! moment it is paid, and `/pricing` says so on a public page. A claim pays only
//! because `ClaimRequest` carries two identities; with one, the seller's HANDLE, the plugin would compose both
//! the `Capture` and the `Settle` from it — so the worker's rail dispatcher parked the movement
//! ("the payer on this movement is `audit-human`, which is not an account id — it is a
//! body-supplied guest name"), the compensation reversed both entries, and the claim's ledger net
//! came back to exactly zero.
//!
//! Nothing above the money noticed. The claim row was written, `/v1/stats` counted it, and
//! `/tag/<tag>` displayed the position as bought and paid for. **A claim that ranks with a
//! reversed ledger was the green state**, which is why the assertions below are about the rail
//! and the ledger rather than about the response body.
//!
//! # Why the control is not optional
//!
//! `a_claim_composed_from_a_guest_name_parks_and_is_reversed` runs the same claim shaped the way
//! the guest lane still shapes one — payer and seller the same free-text name — and asserts it
//! parks and nets to zero. Without it, the passing test above is indistinguishable from a run
//! where the rail was never reached at all: both would report "nothing parked".
//!
//! # Isolation on a shared database
//!
//! Every actor, key and tag carries a nanosecond stem, every job is selected by that stem, and
//! every balance is scoped to entries whose reference matches it. `ever_now_test` is shared with the
//! rest of the workspace and with whatever else is running on this machine.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;

use ever_now_core::{Currency, Money, MoneyCommand};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{PaymentRail, RailOutcomes};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_host::{MoneyScope, apply};
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, MIGRATIONS, RankPolicy, place_claim};
use ever_now_worker::{RailContext, run_one};
use sqlx::{Acquire, PgPool, Row};
use time::OffsetDateTime;
use ulid::Ulid;

const USD: Currency = Currency::Usd;

/// An $8.00 claim, which carries no fee (D115): charged $8.00, all of it Ever Now's rank revenue.
const CLAIM_MINOR: i64 = 800;
const CHARGED_MINOR: i64 = 800;
const RANK_REVENUE_MINOR: i64 = 800;

/// Where a rank claim's money lands: a platform charge's revenue account (D115, beside D93's
/// activation). Mirrored from the ranks plugin rather than imported so that a silent rename of the
/// destination account fails this test instead of following it.
const PLATFORM_RANKS: &str = "revenue:ever_now:ranks";

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof that the revenue lane's money reaches a rail, and it shipped for a week not \
             doing so while every surface said it had"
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

/// This test's own rail, so every entry it books names the rail that moved it.
fn scope_for(rail: &Arc<FakeRail>) -> MoneyScope {
    MoneyScope::from_parts(None, Some(rail.rail().as_str())).expect("a valid rail key")
}

fn rail_context(rail: &Arc<FakeRail>) -> RailContext {
    RailContext {
        rail: Arc::clone(rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(rail) as Arc<dyn RailOutcomes>],
        checkout: None,
    }
}

/// Places one claim and applies its effects, exactly as `crates/api/src/claims.rs` does.
///
/// `payer` and `seller` are separate arguments because they are separate facts, and passing one
/// value for both is the defect this file covers.
async fn claim(
    pool: &PgPool,
    scope: &MoneyScope,
    payer: &str,
    seller: &str,
    tag: &str,
    key: &str,
) -> serde_json::Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = place_claim(
        &mut tx,
        &ClaimRequest {
            seller: seller.to_owned(),
            payer: payer.to_owned(),
            tag: tag.to_owned(),
            locale: String::new(),
            market: "human".to_owned(),
            amount: usd(CLAIM_MINOR),
            idempotency_key: key.to_owned(),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .expect("place_claim");
    // Every payer-bearing command must be an account id BEFORE anything is booked. Asserted here
    // rather than only at the rail because this is the seam that was wrong: the rail's refusal is
    // the symptom, and a test that only reads the symptom would pass again the moment somebody
    // made the worker lenient instead of making the caller correct.
    for effect in claimed.effects.as_slice() {
        let ever_now_plugin_api::Effect::Money(command) = effect else {
            continue;
        };
        if let Some(named) = payer_of(command) {
            assert_eq!(
                named, payer,
                "a claim's money must be composed from the paying ACCOUNT, never from the board \
                 handle — {command:?}"
            );
        }
    }
    apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        scope,
        &claimed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
    claimed.response
}

/// The payer a command names, for the two commands a claim composes.
///
/// `Refund` and `ReleaseHold` carry a payer that the rail never resolves to an account, and a
/// claim composes neither; they are matched anyway so that adding one later is a compile error
/// here rather than a silent hole.
fn payer_of(command: &MoneyCommand) -> Option<&str> {
    match command {
        MoneyCommand::Capture { payer, .. } | MoneyCommand::Settle { payer, .. } => {
            Some(payer.as_str())
        }
        _ => None,
    }
}

/// This claim's rail jobs, by the idempotency key every one of its movement keys is built from.
async fn rail_jobs(pool: &PgPool, key: &str) -> Vec<i64> {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT id FROM ever_now_job
          WHERE kind = 'money.rail' AND payload->>'movement_key' LIKE $1
          ORDER BY id",
    )
    .bind(format!("%{key}%"))
    .fetch_all(&mut *conn)
    .await
    .expect("rail job query")
    .iter()
    .map(|row| row.try_get("id").expect("id"))
    .collect()
}

/// Runs only this claim's rail jobs, through the real claim/complete/park policy.
async fn run_claim_jobs(
    pool: &PgPool,
    rail: &Arc<FakeRail>,
    key: &str,
) -> ever_now_worker::WorkReport {
    let mut total = ever_now_worker::WorkReport::default();
    for id in rail_jobs(pool, key).await {
        let report = run_one(pool, &scope_for(rail), &rail_context(rail), id)
            .await
            .expect("run one job");
        total.completed += report.completed;
        total.released += report.released;
        total.parked += report.parked;
    }
    total
}

/// One account's net across only the entries this claim's key minted.
async fn scoped_balance(pool: &PgPool, account_key: &str, claim_key: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint AS total
           FROM ledger_posting p
           JOIN ledger_account a ON a.id = p.account_id
           JOIN ledger_entry   e ON e.id = p.entry_id
          WHERE a.key = $1 AND e.reference LIKE $2",
    )
    .bind(account_key)
    .bind(format!("%{claim_key}%"))
    .fetch_one(&mut *conn)
    .await
    .expect("scoped balance query")
    .try_get("total")
    .expect("total column")
}

/// Every ledger kind this claim's key minted, in order — the shape of what happened to its money.
async fn kinds_for(pool: &PgPool, claim_key: &str) -> Vec<String> {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SELECT kind FROM ledger_entry WHERE reference LIKE $1 ORDER BY id")
        .bind(format!("%{claim_key}%"))
        .fetch_all(&mut *conn)
        .await
        .expect("kind query")
        .iter()
        .map(|row| row.try_get::<String, _>("kind").expect("kind"))
        .collect()
}

/// The lane, end to end: a claim bought by an ACCOUNT reaches the rail and Ever Now keeps the money.
#[tokio::test]
async fn a_rank_claim_paid_by_an_account_settles_at_the_rail_and_is_not_reversed() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(FakeRail::new());
    let scope = scope_for(&rail);

    // The two identities a claim carries, and they are deliberately nothing like each other: the
    // board row is bought for a handle a reader sees, the money is charged to an account ULID.
    let payer = Ulid::new().to_string();
    let seller = unique("rank-payer-seller");
    let tag = unique("rank-payer-tag");
    let key = unique("rank-payer-key");

    let response = claim(&pool, &scope, &payer, &seller, &tag, &key).await;
    assert_eq!(response["outcome"], "claimed", "{response}");
    assert_eq!(
        response["charged_minor"], CHARGED_MINOR,
        "the claim amount alone, with no fee (D115): {response}"
    );

    let report = run_claim_jobs(&pool, &rail, &key).await;
    assert_eq!(
        report.parked, 0,
        "a claim's movements must reach the rail. A park here is the defect this file covers: \
         the board displays the position as paid and the compensation takes the money back out \
         of the ledger, so nothing above the money can tell"
    );
    assert!(
        report.completed > 0,
        "no movement was dispatched at all, so 'nothing parked' proves nothing"
    );

    let kinds = kinds_for(&pool, &key).await;
    assert!(
        !kinds.iter().any(|kind| kind.ends_with("_reversed")),
        "this claim's money was reversed — the ledger nets to zero while the board says paid: \
         {kinds:?}"
    );

    // Where the money ended up. `payable:{payer}` nets to zero because a capture and its settle
    // are equal and opposite on it — that is correct and is exactly why the assertion that
    // matters is on the REVENUE account, which only a settle that ran can have moved.
    //
    // Credits are negative postings (the ledger's convention), so Ever Now's rank revenue reads as
    // the negative of what it earned.
    assert_eq!(
        scoped_balance(&pool, PLATFORM_RANKS, &key).await,
        -RANK_REVENUE_MINOR,
        "an $8.00 claim leaves Ever Now $8.00 of rank revenue (D115: no fee, no seller side); a zero \
         here is the claim that ranked and paid nothing"
    );
    assert_eq!(
        scoped_balance(&pool, &format!("payable:{payer}"), &key).await,
        0,
        "the capture and the settle are equal and opposite on the payer's account"
    );
    assert_eq!(
        scoped_balance(&pool, &format!("payable:{seller}"), &key).await,
        0,
        "nothing may post against the HANDLE — that account should not exist for this claim"
    );
}

/// The control: the guest shape — payer and seller one free-text name — still parks and reverses.
///
/// An authenticated claim must never take this shape, and it must keep failing loudly on
/// the lane where it is still possible (`EVER_NOW_REQUIRE_AUTH=0`, the demo posture): a body-supplied
/// name cannot be turned into an account that carries real money, so refusing is the honest
/// answer and the compensation unwinding the optimistic entries is the correct consequence.
///
/// Without this test the one above cannot be trusted: a run in which no job was ever dispatched
/// would also report `parked == 0`.
#[tokio::test]
async fn a_claim_composed_from_a_guest_name_parks_and_is_reversed() {
    let Some(pool) = pool().await else { return };
    let rail = Arc::new(FakeRail::new());
    let scope = scope_for(&rail);

    let seller = unique("rank-guest-seller");
    let tag = unique("rank-guest-tag");
    let key = unique("rank-guest-key");

    // Payer and seller are the same string here, which is what the guest lane sends.
    let response = claim(&pool, &scope, &seller, &seller, &tag, &key).await;
    assert_eq!(response["outcome"], "claimed", "{response}");

    let report = run_claim_jobs(&pool, &rail, &key).await;
    assert!(
        report.parked > 0,
        "a movement payable to a name the rail cannot resolve must be parked for a human, never \
         attributed to an invented account"
    );

    let kinds = kinds_for(&pool, &key).await;
    assert!(
        kinds.iter().any(|kind| kind.ends_with("_reversed")),
        "a parked movement's optimistic entries must be compensated: {kinds:?}"
    );
    assert_eq!(
        scoped_balance(&pool, PLATFORM_RANKS, &key).await,
        0,
        "and the revenue nets back to zero — which is precisely the state the board used to \
         display as a paid rank"
    );
}
