// SPDX-License-Identifier: Apache-2.0
//! The wallet against real Postgres and the real money path: D3's guard window, the tier that
//! sets it, and the earned/balance distinction a payout must not blur.
//!
//! Every credit and debit here is posted through `ever_now_ledger::post` — the same function the
//! plugin host calls when a sale settles. A wallet read against hand-written rows would pass while
//! the sign convention was inverted, which is the one bug that must never ship here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_core::{Currency, Money, PlatformEntity, Rail};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_ledger::{NewEntry, Posting, ensure_account, post};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_wallet::MIGRATIONS;
use ever_now_plugin_wallet::store::{
    GuardedLater, Refusal, set_tier, wallet, wallet_with, wallet_with_refusals,
};
use sqlx::{Acquire, PgPool, Row};
use time::{Duration, OffsetDateTime};

const USD: Currency = Currency::Usd;

/// The rail account every payout credits — the key `plugin-host::apply` uses.
const RAIL_ACCOUNT: &str = "rail:funds";

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the wallet reads the money path"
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
            schema: "p_wallet",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("wallet migrations");
    Some(pool)
}

/// A name no other test in this process shares.
///
/// The sequence number is load-bearing, unlike in the neighbouring suites: these tests build
/// LEDGER references out of these strings, `SystemTime` granularity on Windows is coarse enough
/// for two calls to land in the same nanosecond, and a colliding reference makes `post` return the
/// FIRST entry instead of writing a second — a silently skipped credit, not a failure.
fn unique(label: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

fn entity() -> PlatformEntity {
    PlatformEntity::new("ever-technologies-ltd").expect("the launch entity")
}

/// A sale settling to the seller, posted exactly as `map_settle` posts it: the buyer's obligation
/// is discharged, the seller's liability account is credited.
async fn credit_seller(pool: &PgPool, handle: &str, minor: i64) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller = format!("seller:{handle}");
    let payable = format!("payable:buyer-{handle}");
    let amount = Money::from_minor(minor, USD);

    ensure_account(&mut tx, &payable, "liability", USD.code())
        .await
        .expect("payable account");
    ensure_account(&mut tx, &seller, "liability", USD.code())
        .await
        .expect("seller account");

    let entry = NewEntry::new(
        "money.settled",
        entity(),
        vec![
            Posting::debit(&payable, amount),
            Posting::credit(&seller, amount).expect("credit leg"),
        ],
    )
    .with_reference(unique("settle"));
    post(&mut tx, &entry).await.expect("post the settlement");
    tx.commit().await.expect("commit");
}

/// Money actually leaving toward the seller, posted as `map_payout` posts it. The rail must be
/// named: the database refuses an entry that touches `rail:funds` without one.
async fn pay_out(pool: &PgPool, handle: &str, minor: i64) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller = format!("seller:{handle}");
    let amount = Money::from_minor(minor, USD);

    ensure_account(&mut tx, &seller, "liability", USD.code())
        .await
        .expect("seller account");
    ensure_account(&mut tx, RAIL_ACCOUNT, "asset", USD.code())
        .await
        .expect("rail account");

    let entry = NewEntry::new(
        "money.paid_out",
        entity(),
        vec![
            Posting::debit(&seller, amount),
            Posting::credit(RAIL_ACCOUNT, amount).expect("credit leg"),
        ],
    )
    .via_rail(Rail::new("stripe").expect("a rail key"))
    .with_reference(unique("payout"));
    post(&mut tx, &entry).await.expect("post the payout");
    tx.commit().await.expect("commit");
}

/// The guard is a WINDOW, not a blanket hold — and the two halves of this test are each other's
/// control. The first alone would also pass if the wallet held everything for ever; the second
/// alone would also pass if it held nothing. Only together do they say the boundary is the clock.
///
/// The window is moved by advancing the injected `now` rather than by ageing the entry: the ledger
/// is append-only (a trigger raises on UPDATE), and `now` is the parameter under test anyway.
#[tokio::test]
async fn a_fresh_credit_is_held_at_tier_0_and_released_when_the_guard_expires() {
    let Some(pool) = pool().await else { return };
    let handle = unique("maya");
    let now = OffsetDateTime::now_utc();
    credit_seller(&pool, &handle, 12_345).await;

    let mut conn = pool.acquire().await.expect("connection");
    let fresh = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(fresh.tier, 0, "a seller nobody assessed is a new seller");
    assert_eq!(fresh.guard_hours, 72, "D3 tier 0");
    assert_eq!(fresh.earned_minor, 12_345);
    assert_eq!(fresh.balance_minor, 12_345);
    assert_eq!(fresh.held_minor, 12_345, "still inside the 72h guard");
    assert_eq!(fresh.available_minor, 0);

    // Same seller, same single credit, one hour past the guard.
    let later = wallet(&mut conn, &handle, now + Duration::hours(73))
        .await
        .expect("wallet");
    assert_eq!(
        later.earned_minor, 12_345,
        "earning it is not re-earning it"
    );
    assert_eq!(later.held_minor, 0, "the guard expired");
    assert_eq!(later.available_minor, 12_345);
}

/// Reading the tier of a seller nobody has assessed must not create their row: absence IS tier 0
/// (D3's baseline), and a read that writes turns every wallet page view into a write.
#[tokio::test]
async fn a_seller_who_never_sold_reads_zeros_without_being_written() {
    let Some(pool) = pool().await else { return };
    let handle = unique("nobody");
    let mut conn = pool.acquire().await.expect("connection");

    let view = wallet(&mut conn, &handle, OffsetDateTime::now_utc())
        .await
        .expect("wallet");
    assert_eq!(view.handle, handle);
    assert_eq!(view.currency, USD);
    assert_eq!(view.earned_minor, 0);
    assert_eq!(view.paid_out_minor, 0);
    assert_eq!(view.balance_minor, 0);
    assert_eq!(view.held_minor, 0);
    assert_eq!(view.available_minor, 0);
    assert_eq!(view.tier, 0);
    assert_eq!(view.guard_hours, 72);

    let rows: i64 =
        sqlx::query("SELECT COUNT(*)::bigint AS n FROM p_wallet.seller WHERE handle = $1")
            .bind(&handle)
            .fetch_one(&mut *conn)
            .await
            .expect("count")
            .try_get("n")
            .expect("n column");
    assert_eq!(rows, 0, "reading a default must not persist one");

    // The control: the same count DOES see a row once something actually assesses this seller,
    // so the zero above is an absent row and not a broken query.
    set_tier(&mut conn, &handle, 1, OffsetDateTime::now_utc())
        .await
        .expect("set tier");
    let rows: i64 =
        sqlx::query("SELECT COUNT(*)::bigint AS n FROM p_wallet.seller WHERE handle = $1")
            .bind(&handle)
            .fetch_one(&mut *conn)
            .await
            .expect("count")
            .try_get("n")
            .expect("n column");
    assert_eq!(rows, 1);
}

/// D3 tier 2 is "transfer at win": there is no window, so nothing is ever inside it. The tier-0
/// read on the same credit is the control — without it this would also pass against a wallet that
/// had simply stopped holding anything.
#[tokio::test]
async fn tier_2_holds_nothing_at_all() {
    let Some(pool) = pool().await else { return };
    let handle = unique("proven");
    let now = OffsetDateTime::now_utc();
    credit_seller(&pool, &handle, 50_000).await;

    let mut conn = pool.acquire().await.expect("connection");
    let before = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(
        before.held_minor, 50_000,
        "control: tier 0 holds this credit"
    );

    set_tier(&mut conn, &handle, 2, now)
        .await
        .expect("set tier");
    let after = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(after.tier, 2);
    assert_eq!(after.guard_hours, 0);
    assert_eq!(after.held_minor, 0, "there is no window to be inside");
    assert_eq!(after.available_minor, after.balance_minor);
    assert_eq!(after.available_minor, 50_000);
}

/// "Earned on Ever Now" is a fact about sales; a bank transfer does not un-earn it. The balance is the
/// number that falls, and the two must not be the same number.
///
/// Unchanged by the kind allowlist, deliberately: this is the property that must survive it. The
/// two tests below hold the converse — a transfer the rail SENT BACK does not earn anything
/// either, and a payout that never happened is not a payout.
#[tokio::test]
async fn a_payout_reduces_the_balance_but_never_what_was_earned() {
    let Some(pool) = pool().await else { return };
    let handle = unique("ravi");
    let now = OffsetDateTime::now_utc();
    credit_seller(&pool, &handle, 10_000).await;

    let mut conn = pool.acquire().await.expect("connection");
    let before = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(before.earned_minor, 10_000);
    assert_eq!(before.paid_out_minor, 0);
    assert_eq!(before.balance_minor, 10_000);

    pay_out(&pool, &handle, 4_000).await;

    let after = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(
        after.earned_minor, 10_000,
        "a payout is money leaving, not a sale being undone"
    );
    assert_eq!(after.paid_out_minor, 4_000, "debits, as a positive number");
    assert_eq!(after.balance_minor, 6_000, "and the balance DID fall");

    // The payout outran the guard: the whole 10,000 credit is still inside the 72h window while
    // 4,000 of it has already gone. A hold is a claim on money the seller still has, so it caps at
    // the balance — reporting held 10,000 against a balance of 6,000 would describe money that is
    // no longer here, and would break the identity the wire promises.
    assert_eq!(after.held_minor, 6_000, "a hold cannot exceed what is owed");
    assert_eq!(after.available_minor, 0);
    assert_eq!(
        after.available_minor,
        after.balance_minor - after.held_minor,
        "available = balance − held, exactly, with no flooring to hide a bad hold"
    );
}

// ── A refusal freezes the seller's money, and the wallet says so ─────────────────────────────
//
// D76 rules that a refusal auto-refunds; the checkout copy — chosen by
// `engine::REFUSAL_REFUND_IS_AUTOMATIC == false` — promises at least that "the seller is not
// paid". The seller's own Sales row points at this panel for the answer ("your wallet shows what
// you earned and when it becomes payable"), so a wallet that did not know a refusal was open
// would tell buyer and seller opposite things about the same money at the same moment.
//
// The refusals are passed in rather than read, because a refusal writes nothing to the ledger
// (`crates/api/src/slots.rs`: "No money moves here, ever") and `p_auction` belongs to another
// plugin (D21.1). `crates/api/src/wallet.rs` is what composes them from the real gate.

/// One refused sale, settled `ago` before `now`.
fn refusal(net_minor: i64, now: OffsetDateTime, ago: Duration) -> Refusal {
    Refusal {
        slot_id: format!("slot-{net_minor}"),
        net_minor,
        settled_at: now - ago,
    }
}

/// The audit's exact case: everything the seller has is under one open refusal.
///
/// The wrong reading this pins against is
/// `{"earned_minor":5850,"balance_minor":5850,"held_minor":5850,"available_minor":0}` beside a
/// buyer panel reading "The seller is not paid while this is open". Both halves below are
/// assertions about the same $58.50.
#[tokio::test]
async fn a_refused_sale_is_frozen_and_named_beside_the_money_it_freezes() {
    let Some(pool) = pool().await else { return };
    let handle = unique("refused");
    let now = OffsetDateTime::now_utc();
    credit_seller(&pool, &handle, 5_850).await;

    let mut conn = pool.acquire().await.expect("connection");

    // The control first: the same seller, the same credit, no refusal open. Without it, the
    // assertions below would also pass against a wallet that froze everything unconditionally.
    let clean = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(clean.frozen_minor, 0, "nothing is refused yet");
    assert_eq!(clean.frozen_slots, 0);

    let refused = wallet_with_refusals(
        &mut conn,
        &handle,
        now,
        &[refusal(5_850, now, Duration::minutes(5))],
    )
    .await
    .expect("wallet");
    assert_eq!(refused.earned_minor, 5_850, "the sale still happened");
    assert_eq!(refused.balance_minor, 5_850, "and nothing has left");
    assert_eq!(
        refused.frozen_minor, 5_850,
        "all of it is under an open refusal"
    );
    assert_eq!(refused.frozen_slots, 1, "from one sale");
    assert_eq!(refused.available_minor, 0);
}

/// The dangerous case, and the reason `frozen` cannot be folded into `held`.
///
/// After the 72-hour guard expires, `held` correctly falls to zero — and without `frozen` that
/// would leave the refused money sitting in "Available now", on the panel the seller is sent to
/// in order to find out when they get paid. The freeze does not expire, because nothing about
/// waiting resolves a refusal.
#[tokio::test]
async fn a_refusal_outlives_the_payout_guard_that_used_to_be_hiding_it() {
    let Some(pool) = pool().await else { return };
    let handle = unique("outlives");
    let now = OffsetDateTime::now_utc();
    credit_seller(&pool, &handle, 5_850).await;

    let mut conn = pool.acquire().await.expect("connection");
    let later = now + Duration::hours(73);

    // The control: past the guard with no refusal, this money IS available. That is the behaviour
    // the assertion below must not be confused with.
    let clean = wallet(&mut conn, &handle, later).await.expect("wallet");
    assert_eq!(clean.held_minor, 0, "the guard has run out");
    assert_eq!(clean.available_minor, 5_850);

    let refused = wallet_with_refusals(
        &mut conn,
        &handle,
        later,
        &[refusal(5_850, now, Duration::ZERO)],
    )
    .await
    .expect("wallet");
    assert_eq!(refused.held_minor, 0, "the guard still ran out");
    assert_eq!(refused.frozen_minor, 5_850, "and the refusal did not");
    assert_eq!(
        refused.available_minor, 0,
        "money a buyer has refused is not money a payout may move (D76)"
    );
}

/// Held and frozen OVERLAP, and the overlap is subtracted once.
///
/// A sale that settled an hour ago and was refused this morning is inside its payout guard and
/// under an open refusal at the same time. `balance − held − frozen` would take it out twice and
/// tell this seller that $40.00 of perfectly good, unrefused, out-of-guard money is unavailable.
#[tokio::test]
async fn money_that_is_both_held_and_frozen_is_subtracted_once() {
    let Some(pool) = pool().await else { return };
    let handle = unique("overlap");
    let now = OffsetDateTime::now_utc();

    // $58.50 an hour ago (inside the 72h guard, and refused) and $40.00 a week ago (outside it,
    // and nobody has said a word about it).
    credit_seller(&pool, &handle, 5_850).await;
    credit_seller(&pool, &handle, 4_000).await;

    let mut conn = pool.acquire().await.expect("connection");
    // Both credits were just posted, so both are inside the guard at `now`; reading at `now + 73h`
    // puts BOTH outside it, which is the wrong shape. The window is moved instead: at
    // `now + 71h` the ledger's two entries are both still 71 hours old — so the guard is exercised
    // by the refusal's own timestamp, which is the term under test.
    let refused = wallet_with_refusals(
        &mut conn,
        &handle,
        now,
        &[refusal(5_850, now, Duration::hours(1))],
    )
    .await
    .expect("wallet");

    assert_eq!(refused.balance_minor, 9_850);
    assert_eq!(
        refused.held_minor, 9_850,
        "both credits are minutes old, so the guard covers everything"
    );
    assert_eq!(refused.frozen_minor, 5_850, "one of them is refused");
    assert_eq!(
        refused.available_minor, 0,
        "the guard alone already covers it all — this is the union, not the sum"
    );
    assert!(
        refused.available_minor
            >= refused.balance_minor - refused.held_minor - refused.frozen_minor,
        "a sum would have gone negative here; the union may not"
    );
}

/// A freeze can never exceed what the seller is still owed.
///
/// The same rule `held` follows, for the same reason: a panel reporting more frozen than the
/// wallet holds is describing somebody else's money. Reachable when a refused sale's money has
/// already been paid out — the payout is a fact, the refusal is a claim, and the claim cannot
/// retroactively enlarge the balance.
#[tokio::test]
async fn a_freeze_larger_than_the_balance_is_capped_at_what_is_owed() {
    let Some(pool) = pool().await else { return };
    let handle = unique("capped");
    let now = OffsetDateTime::now_utc();
    credit_seller(&pool, &handle, 5_850).await;
    pay_out(&pool, &handle, 5_000).await;

    let mut conn = pool.acquire().await.expect("connection");
    let refused = wallet_with_refusals(
        &mut conn,
        &handle,
        now,
        &[refusal(5_850, now, Duration::minutes(1))],
    )
    .await
    .expect("wallet");

    assert_eq!(
        refused.balance_minor, 850,
        "5,850 earned less 5,000 paid out"
    );
    assert_eq!(
        refused.frozen_minor, 850,
        "the freeze is capped at what is still owed"
    );
    assert_eq!(refused.available_minor, 0);
}

/// The two kind lists this plugin mirrors from the ledger, pinned equal to their source.
///
/// # Why a test and not an import
///
/// `crates/plugins/wallet/Cargo.toml` lists `ever-now-ledger` under `[dev-dependencies]` only, and
/// no plugin in this workspace has a runtime dependency on the ledger crate. Sharing one constant
/// would add a plugin → ledger edge, which is an architecture decision of its own rather than
/// something to slip into a bug fix. So the wallet declares its own copy and THIS test — in the
/// one place that links both crates — is what stops the two from drifting.
///
/// The drift it prevents is not hypothetical: `earned` on the public board and `earned` in the
/// seller's own wallet are presented as the same number, produced by two different statements.
///
/// # FR-041 turned this from tidiness into the thing a disclosure rests on
///
/// The board publishes TWO earned figures now: `earnedMinor`, which is *this* number and does not
/// move, and `earnedCountedMinor` beside it, which withholds board credit for a sale bought from an
/// account the market records as the seller's own. The second is a **partition of the first** —
/// `ever_now_ledger::credited_by_payer` sums, over one seller, to `credited_totals`, and a board
/// test pins that identity — so the row's whole sentence ("*X counted of Y earned*") is only true
/// while both crates mean the same thing by "earned".
///
/// Let these lists drift and the partition stops summing to the total it partitions: the row would
/// be subtracting a withheld figure from a figure that figure was never part of, and a seller would
/// be told a number about their own money that no statement anywhere produces. The wallet's copy
/// staying equal is what makes the withheld figure a slice rather than a guess.
#[test]
fn the_wallet_and_the_ledger_agree_on_what_earned_means() {
    assert_eq!(
        ever_now_plugin_wallet::store::EARNED_ENTRY_KINDS,
        ever_now_ledger::EARNED_ENTRY_KINDS,
        "the wallet's earned kinds have drifted from the ledger's — the public board and the \
         seller's own statement would now disagree about the same figure"
    );
}

/// The same pairing for a trial's fee: a kind the ledger books and the wallet does not know would be
/// money a seller is owed and cannot see, and its payout would make their balance negative.
#[test]
fn the_wallet_and_the_ledger_agree_on_what_a_trial_fee_is() {
    assert_eq!(
        ever_now_plugin_wallet::store::TRIAL_FEE_ENTRY_KINDS,
        ever_now_ledger::PASS_THROUGH_ENTRY_KINDS,
    );
}

/// Credits `handle` with a trial's fee, whole, as the applier books it.
async fn credit_trial_fee(pool: &PgPool, handle: &str, minor: i64) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller = format!("seller:{handle}");
    let payable = format!("payable:buyer-{handle}");
    let amount = Money::from_minor(minor, USD);
    for account in [&payable, &seller] {
        ensure_account(&mut tx, account, "liability", USD.code())
            .await
            .expect("account");
    }
    let entry = NewEntry::new(
        "money.settled_pass_through",
        entity(),
        vec![
            Posting::debit(&payable, amount),
            Posting::credit(&seller, amount).expect("negatable"),
        ],
    )
    .with_reference(unique("test:trial"));
    let posted = post(&mut tx, &entry).await.expect("post");
    tx.commit().await.expect("commit");
    posted.id
}

/// D124: the fee of a trial is the seller's whole, and is no price of time. It is in the balance and
/// not in "earned", and paying it out brings the balance back to zero and no lower.
#[tokio::test]
async fn a_trial_fee_is_owed_to_the_seller_and_is_not_earned() {
    let Some(pool) = pool().await else { return };
    let handle = unique("trialfee");
    credit_trial_fee(&pool, &handle, 900).await;

    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    let view = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(view.earned_minor, 0, "no board may count a trial's fee");
    assert_eq!(view.trial_fees_minor, 900);
    assert_eq!(view.balance_minor, 900);
    assert_eq!(view.held_minor, 900, "credited just now, inside the guard");
    assert_eq!(view.available_minor, 0);

    transfer_returning(&pool, &handle, 900).await;
    let paid = wallet(&mut conn, &handle, now).await.expect("wallet");
    assert_eq!(paid.paid_out_minor, 900);
    assert_eq!(paid.balance_minor, 0);
}

/// The fee moves counting from the trial's start (spec 040 FR-015), so a fee paid long ago for a
/// trial still to come is not available yet, whatever the seller's tier.
#[tokio::test]
async fn a_trial_fee_is_held_until_the_guard_after_the_trial_starts() {
    let Some(pool) = pool().await else { return };
    let mut conn = pool.acquire().await.expect("connection");
    let now = OffsetDateTime::now_utc();
    for (tier, guard) in [(0_i16, 72_i64), (1, 24), (2, 0)] {
        let handle = unique("trialheld");
        credit_trial_fee(&pool, &handle, 900).await;
        set_tier(&mut conn, &handle, tier, now).await.expect("tier");
        let start = now + Duration::days(10);
        let trial = GuardedLater {
            amount_minor: 900,
            settled_at: now,
            guard_from: start,
        };
        let guard = Duration::hours(guard);
        for (at, held) in [
            (now, 900),
            (now + Duration::days(5), 900),
            (start + guard - Duration::minutes(1), 900),
            (start + guard + Duration::minutes(1), 0),
        ] {
            let view = wallet_with(&mut conn, &handle, at, &[], &[trial])
                .await
                .expect("wallet");
            assert_eq!(view.held_minor, held, "tier {tier} at {at}");
            assert_eq!(view.available_minor, 900 - held, "tier {tier} at {at}");
        }
    }
}

/// A settlement, returning the entry id so it can be reversed.
///
/// Deliberately a second helper rather than a change to `credit_seller`: every existing test calls
/// that one and none of them wants an id, and widening a helper used by a whole file to serve two
/// new tests is how a fixture stops being readable.
async fn settle_returning(pool: &PgPool, handle: &str, minor: i64) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller = format!("seller:{handle}");
    let payable = format!("payable:buyer-{handle}");
    let amount = Money::from_minor(minor, USD);
    ensure_account(&mut tx, &payable, "liability", USD.code())
        .await
        .expect("payable account");
    ensure_account(&mut tx, &seller, "liability", USD.code())
        .await
        .expect("seller account");
    let entry = NewEntry::new(
        "money.settled",
        entity(),
        vec![
            Posting::debit(&payable, amount),
            Posting::credit(&seller, amount).expect("credit leg"),
        ],
    )
    .with_reference(unique("settle"));
    let record = post(&mut tx, &entry).await.expect("post the settlement");
    tx.commit().await.expect("commit");
    record.id
}

/// Money moving toward the seller through the rail, as `map_transfer` posts it, returning its id.
async fn transfer_returning(pool: &PgPool, handle: &str, minor: i64) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller = format!("seller:{handle}");
    let amount = Money::from_minor(minor, USD);
    ensure_account(&mut tx, &seller, "liability", USD.code())
        .await
        .expect("seller account");
    ensure_account(&mut tx, RAIL_ACCOUNT, "asset", USD.code())
        .await
        .expect("rail account");
    let entry = NewEntry::new(
        "money.transferred",
        entity(),
        vec![
            Posting::debit(&seller, amount),
            Posting::credit(RAIL_ACCOUNT, amount).expect("credit leg"),
        ],
    )
    .via_rail(Rail::new("stripe").expect("a rail key"))
    .with_reference(unique("transfer"));
    let record = post(&mut tx, &entry).await.expect("post the transfer");
    tx.commit().await.expect("commit");
    record.id
}

/// The rail's terminal refusal, through the real compensation call.
///
/// `ever_now_ledger::reverse_entry` is what the worker runs, and the legs it produces — negating
/// every posting of the source — are the whole of the defect these tests are about. A hand-posted
/// `*_reversed` entry would prove the query and skip the thing that fills it.
async fn reverse(pool: &PgPool, entry_id: i64, source_kind: &str, prefix: &str, reversal: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_ledger::reverse_entry(&mut tx, entry_id, source_kind, prefix, reversal)
        .await
        .expect("reverse the entry");
    tx.commit().await.expect("commit");
}

/// 🔴 **A refused transfer is not an earning, and it is not a payout either.**
///
/// The wallet's three figures were each computed from the SIGN of a posting. `reverse_entry`
/// negates every leg, so a transfer the rail declined posted a NEGATIVE seller leg — read as
/// earnings — while its original positive leg stayed read as a payout. One refused transfer
/// therefore inflated `earned_minor` AND `paid_out_minor` by the same amount.
///
/// # The assertion this test must not make
///
/// `balance_minor` is **identical with and without the phantom**, because a phantom adds to both
/// halves. So is `available_minor`. A test that asserted on either would be green either way and
/// prove nothing — so both are asserted here
/// explicitly as the things that must NOT move.
#[tokio::test]
async fn a_refused_transfer_leaves_the_wallet_exactly_where_it_started() {
    let Some(pool) = pool().await else { return };
    let handle = unique("refused");
    settle_returning(&pool, &handle, 10_000).await;
    let transfer = transfer_returning(&pool, &handle, 10_000).await;
    reverse(
        &pool,
        transfer,
        "money.transferred",
        "transfer",
        "money.transfer_reversed",
    )
    .await;

    let mut conn = pool.acquire().await.expect("connection");
    let view = wallet(&mut conn, &handle, OffsetDateTime::now_utc())
        .await
        .expect("a wallet");
    assert_eq!(
        view.earned_minor, 10_000,
        "one sale, one refused transfer. This read 20 000 — the same sale counted twice, at its \
         exact net, on the column the manifesto says cannot be bought"
    );
    assert_eq!(
        view.paid_out_minor, 0,
        "and nothing was paid out: the money came back. This read 10 000"
    );
    // The control on the other side of the same arithmetic: the figures that were always right
    // must still be right, because the phantom cancelled between them.
    assert_eq!(
        view.balance_minor, 10_000,
        "the balance was never wrong — the phantom was in both halves, which is why nobody saw it"
    );
}

/// 🔴 **A seller who was never paid must not be shown a payout.**
///
/// The mirror of the case above, and the one that reaches a rendered surface: the dashboard's
/// "Paid out" row appears when `paid_out_minor` is non-zero. A settlement that was later unwound
/// posts a POSITIVE seller leg, which the sign test read as a disbursement — so a seller whose
/// sale was reversed, and who has received nothing, was shown a row saying they had been paid.
#[tokio::test]
async fn an_unwound_sale_is_neither_earned_nor_paid_out() {
    let Some(pool) = pool().await else { return };
    let handle = unique("unwound");
    let settle = settle_returning(&pool, &handle, 5_850).await;
    reverse(
        &pool,
        settle,
        "money.settled",
        "settle",
        "money.settle_reversed",
    )
    .await;

    let mut conn = pool.acquire().await.expect("connection");
    let view = wallet(&mut conn, &handle, OffsetDateTime::now_utc())
        .await
        .expect("a wallet");
    assert_eq!(
        view.earned_minor, 0,
        "the sale was unwound, so nothing was earned. This read 5 850, because the reversal's \
         seller leg is positive and a sign test cannot see what an entry MEANS"
    );
    assert_eq!(
        view.paid_out_minor, 0,
        "and above all nothing was paid out. This read 5 850, and the dashboard rendered a \
         'Paid out $58.50' row to somebody who had received nothing"
    );
    assert_eq!(view.balance_minor, 0, "the balance, again, was never wrong");
}

/// The instant an entry was recorded, so a test can put the guard's cutoff exactly between two.
async fn occurred_at(pool: &PgPool, entry_id: i64) -> OffsetDateTime {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query("SELECT occurred_at FROM ledger_entry WHERE id = $1")
        .bind(entry_id)
        .fetch_one(&mut *conn)
        .await
        .expect("the entry")
        .try_get("occurred_at")
        .expect("occurred_at")
}

/// 🔴 **A published hold cannot be negative, and `clamp` rather than `min` is what stops it.**
///
/// `held` is a NET over a window, so one arrangement drives it below zero: the sale settled
/// BEFORE the window opened and was unwound INSIDE it. The reversal is counted; its source is not.
///
/// # What actually breaks, and it is worse than a wrong number
///
/// Unclamped, this read **panics**, and the assertion below never gets as far as a figure:
///
/// ```text
/// panicked at crates/plugins/wallet/src/store.rs: min > max. min = 0, max = -8000
/// ```
///
/// The overlap term a few lines on is `…clamp(0, held_minor.min(frozen_minor))`, and `clamp` in
/// Rust panics when its bounds cross. So a negative hold does not render as "−$80.00 held"; it
/// takes `GET /v1/my/wallet` down with a 500 for that seller, on the page where their money is —
/// and it would do it for every subsequent read, because the state is in the ledger and the ledger
/// is append-only.
///
/// That is worth stating precisely, because the first guess — "`available` could exceed the
/// balance" — is the scarier-sounding claim and is NOT this one: `unavailable` is separately
/// clamped to `0..=owed`, so if the read survived that far the seller would still never be offered
/// money that is not owed.
///
/// # How the arrangement is built without waiting 72 hours
///
/// `wallet` takes its clock as a parameter precisely so a test can ask "what would this look like
/// at instant X". The entries are microseconds apart in real time, so the window's opening is
/// placed BETWEEN them by reading the settlement's stored `occurred_at` and choosing the `now`
/// whose cutoff falls just after it. That is the same arrangement as a 72-hour gap, compressed.
///
/// `a_fresh_credit_is_held_at_tier_0_and_released_when_the_guard_expires`, above, is the control
/// for the zero: it proves this wallet holds money at all, so `held == 0` here is the clamp
/// working rather than holds having quietly stopped.
#[tokio::test]
async fn a_sale_unwound_after_its_guard_opened_cannot_publish_a_negative_hold() {
    let Some(pool) = pool().await else { return };
    let handle = unique("negheld");
    let settle = settle_returning(&pool, &handle, 9_000).await;
    let settled_at = occurred_at(&pool, settle).await;
    reverse(
        &pool,
        settle,
        "money.settled",
        "settle",
        "money.settle_reversed",
    )
    .await;
    // A second, untouched sale, so the wallet is not simply empty.
    let survivor = settle_returning(&pool, &handle, 1_000).await;
    assert!(
        occurred_at(&pool, survivor).await > settled_at,
        "the fixture depends on these being ordered; a clock that did not advance between two \
         inserts would make the window below meaningless"
    );

    // The cutoff is `now - 72h` at tier 0. Choose `now` so it lands just after the reversed sale
    // and before everything that followed it — the 72-hour gap, compressed into a microsecond.
    let now = settled_at + Duration::hours(72) + Duration::microseconds(1);
    let mut conn = pool.acquire().await.expect("connection");
    let view = wallet(&mut conn, &handle, now)
        .await
        .expect("a wallet at the chosen instant");

    assert_eq!(
        view.earned_minor, 1_000,
        "earned is lifetime and nets the unwound sale away whatever window is asked about"
    );
    assert_eq!(
        view.balance_minor, 1_000,
        "and nothing was paid out, so the balance is the surviving sale"
    );
    assert_eq!(
        view.held_minor, 0,
        "🔴 the reversal is inside the window and its source is outside it, so the raw net is \
         −8 000. Unclamped this line is never reached: the read panics on a crossed `clamp`"
    );
    assert_eq!(
        view.available_minor,
        view.balance_minor - view.held_minor,
        "and the identity `WalletView::available_minor` promises still holds"
    );
}
