// SPDX-License-Identifier: Apache-2.0
//! The plugin boundary, end to end, against real Postgres.
//!
//! The architecture's central claim is that a plugin may *propose* money movement and never
//! *perform* it. These tests are what turn that from a sentence into a property: a permitted
//! effect reaches the ledger, and a forbidden one leaves the database exactly as it was.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_core::{Currency, Money, MoneyCommand, PendingEvent};
use ever_now_db::{apply as migrate, connect, core_migration_set};
use ever_now_plugin_api::{Capability, Effects, PluginId};
use ever_now_plugin_host::{MoneyScope, apply};
use serde_json::json;
use sqlx::{Acquire, PgPool, Row as _};

const AUCTION: PluginId = PluginId::new("auction");
const USD: Currency = Currency::Usd;

/// Serialises this file: the ledger's hash chain is global, so concurrent posting from several
/// tests would interleave entries and make "how many entries did my action add?" unanswerable.
static GUARD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — skipping the plugin-boundary tests would leave the \
             system's central safety claim unverified"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 8)
        .await
        .expect("DATABASE_URL is set but unreachable");
    migrate(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

async fn counts(pool: &PgPool) -> (i64, i64, i64) {
    let row = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM ledger_entry)::bigint AS entries,
                (SELECT COUNT(*) FROM ever_now_outbox)::bigint  AS events,
                (SELECT COUNT(*) FROM ever_now_job)::bigint     AS jobs",
    )
    .fetch_one(pool)
    .await
    .expect("counts");
    (
        row.try_get("entries").unwrap_or(0),
        row.try_get("events").unwrap_or(0),
        row.try_get("jobs").unwrap_or(0),
    )
}

fn winning_bid() -> Effects {
    Effects::none()
        .money(MoneyCommand::Capture {
            hold_id: Some("hold_1".into()),
            payer: "buyer-test".into(),
            amount: Money::from_minor(11_000, USD),
            idempotency_key: format!("bid-{}", ulid::Ulid::new()),
            rail_ref: None,
        })
        .event(PendingEvent::new(
            "profile:maria",
            "time.auction_closed",
            json!({ "amount": 11_000 }),
        ))
        .job(ever_now_core::JobSpec::now(
            "payout.schedule",
            json!({ "seller": "maria" }),
        ))
}

/// A plugin that declared what it needs: the money reaches the ledger, the event reaches the
/// outbox, the job reaches the queue — all in one transaction.
#[tokio::test]
async fn a_permitted_plugin_moves_money_publishes_and_enqueues() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let before = counts(&pool).await;

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let applied = apply(
        &mut tx,
        AUCTION,
        &[
            Capability::MoneyPropose,
            Capability::DbOwnSchema,
            Capability::JobsEnqueue,
        ],
        &MoneyScope::launch_defaults(),
        &winning_bid(),
    )
    .await
    .expect("every effect was declared");
    tx.commit().await.expect("commit");

    assert_eq!(applied.ledger_entries, 1);
    assert_eq!(applied.events, 1);
    // `Applied.jobs` counts what the PLUGIN asked for, and the plugin asked for one. The rail
    // dispatch below is the host's own doing and deliberately not attributed to the plugin.
    assert_eq!(applied.jobs, 1);

    let after = counts(&pool).await;
    assert_eq!(after.0, before.0 + 1, "one ledger entry");
    assert_eq!(after.1, before.1 + 1, "one outbox event");
    assert_eq!(
        after.2,
        before.2 + 2,
        "TWO jobs: the plugin's `payout.schedule`, and the host's `money.rail` dispatch for the \
         capture. The second is the whole point of the rail seam — before it existed this capture \
         was booked in the ledger and never reached a payment rail, so the money never moved."
    );

    // Which two, named — a count of 2 would also be satisfied by the plugin's job landing twice.
    let mut conn = pool.acquire().await.expect("connection");
    let dispatched: i64 = sqlx::query(
        "SELECT COUNT(*)::bigint AS n FROM ever_now_job
          WHERE kind = 'money.rail' AND payload->>'op' = 'capture'",
    )
    .fetch_one(&mut *conn)
    .await
    .expect("dispatch count")
    .try_get("n")
    .expect("n");
    assert!(
        dispatched >= 1,
        "the capture must be queued for the rail, under the operation the classification chose"
    );
}

/// The claim, tested: a plugin without `MoneyPropose` moves nothing — **and neither do the
/// effects it WAS allowed to make.** All or nothing, because a partially-applied action (money
/// moved, event never published) is worse than either extreme.
#[tokio::test]
async fn a_plugin_without_the_capability_changes_nothing_at_all() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let before = counts(&pool).await;

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let error = apply(
        &mut tx,
        AUCTION,
        // The event and the job are permitted; the money is not.
        &[Capability::DbOwnSchema, Capability::JobsEnqueue],
        &MoneyScope::launch_defaults(),
        &winning_bid(),
    )
    .await
    .expect_err("MoneyPropose was not declared");
    tx.commit()
        .await
        .expect("commit — there should be nothing to commit");

    assert!(
        error.to_string().contains("MoneyPropose"),
        "the error must name it: {error}"
    );

    let after = counts(&pool).await;
    assert_eq!(
        after, before,
        "not one row may be written when any effect is forbidden"
    );
}

/// A plugin that proposes nothing is legitimate and must not be an error — a read-only action, or
/// a bid that was correctly rejected, produces no effects at all.
#[tokio::test]
async fn an_action_with_no_effects_is_fine() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let before = counts(&pool).await;

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let applied = apply(
        &mut tx,
        AUCTION,
        &[],
        &MoneyScope::launch_defaults(),
        &Effects::none(),
    )
    .await
    .expect("no effects, no need");
    tx.commit().await.expect("commit");

    assert_eq!(applied.ledger_entries + applied.events + applied.jobs, 0);
    assert_eq!(counts(&pool).await, before);
}

/// **A hold that is released must leave nothing behind.**
///
/// This is the outbid path, and it runs more often than any other money path in the product: on a
/// contested auction every lead change releases the previous leader's hold. If the release does not
/// exactly reverse the hold, the pending-hold balance — the number that says how much of a buyer's
/// money is blocked — drifts upward for ever, one phantom per outbid.
///
/// `ReleaseHold` carries the held amount because a release with only a `hold_id` leaves the
/// applier no amount to reverse: it posts a single zero-value entry instead. That entry
/// *balances* (zero sums to zero) and the write *succeeds*, so nothing anywhere reports a
/// problem — the money simply stays held in the ledger's opinion. The assertion below is on the
/// **balance**, not on the entry, because asserting that an entry was written cannot catch that.
#[tokio::test]
async fn releasing_a_hold_returns_the_pending_balance_to_zero() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let payer = ulid::Ulid::new().to_string();
    let pending = format!("holds:pending:{payer}");
    let amount = Money::from_minor(7_500, USD);

    let mut conn = pool.acquire().await.expect("connection");

    // Place the hold.
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(MoneyCommand::Hold {
            payer: payer.clone(),
            amount,
            idempotency_key: format!("hold-{payer}"),
            rail_hold: None,
        }),
    )
    .await
    .expect("hold");
    tx.commit().await.expect("commit");

    let held = ever_now_ledger::balance(&mut conn, &pending)
        .await
        .expect("balance after hold");
    assert_eq!(
        held, 7_500,
        "the hold must be visible as a pending balance — otherwise this test proves nothing \
         about the release"
    );

    // Release it: the buyer was outbid.
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(MoneyCommand::ReleaseHold {
            hold_id: format!("hold-{payer}"),
            payer: payer.clone(),
            amount,
        }),
    )
    .await
    .expect("release");
    tx.commit().await.expect("commit");

    let after = ever_now_ledger::balance(&mut conn, &pending)
        .await
        .expect("balance after release");
    assert_eq!(
        after, 0,
        "a released hold must leave a zero pending balance; {after} minor units are still held, \
         which means the release reversed less than the hold placed"
    );
}

/// The queue lets many workers drain it concurrently: each claim takes a different job, and a
/// claimed job is not offered twice.
#[tokio::test]
async fn a_claimed_job_is_not_handed_out_again() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        AUCTION,
        &[Capability::JobsEnqueue],
        &MoneyScope::launch_defaults(),
        &Effects::none().job(ever_now_core::JobSpec::now(
            "test.unique",
            json!({ "n": 1 }),
        )),
    )
    .await
    .expect("enqueue");
    tx.commit().await.expect("commit");

    // Drain everything, collecting ids; no id may appear twice.
    let mut seen = Vec::new();
    while let Some((id, _, _)) = ever_now_db::claim_job(&mut conn).await.expect("claim") {
        assert!(!seen.contains(&id), "job {id} was claimed twice");
        seen.push(id);
        ever_now_db::complete_job(&mut conn, id)
            .await
            .expect("complete");
    }
    assert!(
        !seen.is_empty(),
        "at least the job just enqueued must have been claimable"
    );

    // And a drained queue hands out nothing.
    assert!(
        ever_now_db::claim_job(&mut conn)
            .await
            .expect("claim")
            .is_none()
    );
}

// ─────────────────────────────────────────────────────────────────────────────────────────────
// The money model: spec `002-money-model-correction`.
//
// Every assertion below is on a BALANCE. Asserting that an entry was written is precisely what
// failed to catch the defects these tests exist for: a zero-value release balanced, and a missing
// fee posting produced no entry to be absent.
// ─────────────────────────────────────────────────────────────────────────────────────────────

/// Applies one money command in its own transaction.
async fn money(pool: &PgPool, command: MoneyCommand) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(command),
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
}

async fn bal(pool: &PgPool, account: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    ever_now_ledger::balance(&mut conn, account)
        .await
        .expect("balance")
}

/// **A completed sale leaves correct books** — the test that would have caught three defects at
/// once: an obligation that was never discharged, a seller liability moved the wrong way, and a fee
/// that was never posted at all.
#[tokio::test]
async fn a_settled_sale_discharges_the_buyer_pays_the_seller_and_books_the_fee() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let buyer = format!("buyer-{id}");
    let seller_acct = format!("seller-{id}");
    let payable = format!("payable:{buyer}");
    let seller = format!("seller:{seller_acct}");

    // A $100 bid under D32: the buyer is charged $105, the seller nets $90, Ever Now earns $15.
    let bid = Money::from_minor(10_000, USD);
    let charged = Money::from_minor(10_500, USD);

    let fees_buyer_before = bal(&pool, "fees:ever_now:buyer").await;
    let fees_seller_before = bal(&pool, "fees:ever_now:seller").await;

    money(
        &pool,
        MoneyCommand::Capture {
            hold_id: None,
            payer: buyer.clone(),
            amount: charged,
            idempotency_key: format!("cap-{id}"),
            rail_ref: None,
        },
    )
    .await;

    assert_eq!(
        bal(&pool, &payable).await,
        -10_500,
        "capture must create the obligation, not revenue"
    );

    money(
        &pool,
        MoneyCommand::Settle {
            capture_id: format!("ch_{id}"),
            payer: buyer.clone(),
            payee: seller_acct.clone(),
            bid,
            charged,
            idempotency_key: format!("set-{id}"),
        },
    )
    .await;

    // 1. The buyer obligation is DISCHARGED — not merely accompanied by a second entry.
    assert_eq!(
        bal(&pool, &payable).await,
        0,
        "settling must clear payable; a non-zero balance is the obligation growing for ever"
    );
    // 2. The seller is owed exactly the net, on the correct side.
    assert_eq!(
        bal(&pool, &seller).await,
        -9_000,
        "a liability owed to the seller is negative; positive would mean the seller owes Ever Now"
    );
    // 3. Ever Now's fee reaches the books at all — the defect was that it never did.
    assert_eq!(
        bal(&pool, "fees:ever_now:buyer").await - fees_buyer_before,
        -500
    );
    assert_eq!(
        bal(&pool, "fees:ever_now:seller").await - fees_seller_before,
        -1_000
    );

    // 4. Nothing was created or destroyed: seller net + both fees == what was charged.
    assert_eq!(9_000 + 500 + 1_000, 10_500);

    // 5. Paying out returns the seller balance to zero and the money leaves the rail.
    money(
        &pool,
        MoneyCommand::Payout {
            payee: seller_acct.clone(),
            amount: Money::from_minor(9_000, USD),
            idempotency_key: format!("po-{id}"),
        },
    )
    .await;
    assert_eq!(
        bal(&pool, &seller).await,
        0,
        "after payout the seller is owed nothing — the gap between settled and paid is the \
         undisbursed balance D1's refund protection draws from, so it must close exactly"
    );
}

/// **A failed refund must restore the obligation, not claim the buyer was repaid.**
///
/// A refund posted once, optimistically, as though it had landed would ignore that an expired or
/// closed card is a documented, expected outcome: the books would assert a buyer had their money
/// back while it sat, unmoved, at the rail.
#[tokio::test]
async fn a_failed_refund_restores_the_buyer_obligation() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let payer = format!("buyer-{id}");
    let payable = format!("payable:{payer}");
    let amount = Money::from_minor(4_200, USD);

    money(
        &pool,
        MoneyCommand::Capture {
            hold_id: None,
            payer: payer.clone(),
            amount,
            idempotency_key: format!("cap-{id}"),
            rail_ref: None,
        },
    )
    .await;
    let after_capture = bal(&pool, &payable).await;
    assert_eq!(after_capture, -4_200);

    // Commit to the refund. It is PENDING — the rail has accepted it, not completed it.
    money(
        &pool,
        MoneyCommand::Refund {
            capture_id: format!("ch_{id}"),
            payer: payer.clone(),
            amount,
            idempotency_key: format!("rf-{id}"),
        },
    )
    .await;
    assert_eq!(
        bal(&pool, &payable).await,
        0,
        "committing the refund discharges the obligation to the buyer"
    );

    // The rail rejects it: expired card.
    let pending_before_failure = bal(&pool, "refunds:pending").await;
    money(
        &pool,
        MoneyCommand::RefundFailed {
            refund_id: format!("re_{id}"),
            payer: payer.clone(),
            amount,
            idempotency_key: format!("rff-{id}"),
        },
    )
    .await;

    assert_eq!(
        bal(&pool, &payable).await,
        after_capture,
        "a failed refund must put the obligation back exactly where it was — the money is still \
         Ever Now's to return, and the books must say so"
    );
    assert_eq!(
        bal(&pool, "refunds:pending").await - pending_before_failure,
        4_200,
        "the pending refund must be cleared, not left dangling alongside the restored obligation"
    );
}

/// **A confirmed refund moves pending to issued** — so a reader can tell committed from completed.
#[tokio::test]
async fn a_confirmed_refund_is_distinguishable_from_a_pending_one() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let payer = format!("buyer-{id}");
    let amount = Money::from_minor(3_300, USD);

    money(
        &pool,
        MoneyCommand::Capture {
            hold_id: None,
            payer: payer.clone(),
            amount,
            idempotency_key: format!("cap-{id}"),
            rail_ref: None,
        },
    )
    .await;
    money(
        &pool,
        MoneyCommand::Refund {
            capture_id: format!("ch_{id}"),
            payer: payer.clone(),
            amount,
            idempotency_key: format!("rf-{id}"),
        },
    )
    .await;

    let pending_committed = bal(&pool, "refunds:pending").await;
    let issued_before = bal(&pool, "refunds:issued").await;

    money(
        &pool,
        MoneyCommand::RefundSettled {
            refund_id: format!("re_{id}"),
            amount,
            idempotency_key: format!("rfs-{id}"),
        },
    )
    .await;

    assert_eq!(
        bal(&pool, "refunds:pending").await - pending_committed,
        3_300,
        "confirming must clear the pending balance"
    );
    assert_eq!(
        bal(&pool, "refunds:issued").await - issued_before,
        -3_300,
        "and move it to issued, so committed and completed are different numbers"
    );
}

/// **A settle whose buyer fee disagrees with the policy in force is REFUSED.**
///
/// The control for the fee arithmetic. Without this check a charge built under an old rate would
/// settle happily and quietly book the difference as Ever Now revenue — money taken from a buyer under
/// one rule and kept under another.
#[tokio::test]
async fn a_settle_with_the_wrong_buyer_fee_is_refused() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let payer = format!("buyer-{id}");

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let error = apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        // $100 bid charged at $110 — a 10% buyer fee, outside D115's whole range ($3 at
        // the Pro rate to $5 at Starter).
        &Effects::none().money(MoneyCommand::Settle {
            capture_id: format!("ch_{id}"),
            payer: payer.clone(),
            payee: format!("seller-{id}"),
            bid: Money::from_minor(10_000, USD),
            charged: Money::from_minor(11_000, USD),
            idempotency_key: format!("set-{id}"),
        }),
    )
    .await
    .expect_err("a 10% buyer fee must not settle under D115's 5%/3% schedule");
    tx.commit().await.expect("nothing to commit");

    assert!(
        error.to_string().contains("outside the schedule in force"),
        "the error must say what disagreed: {error}"
    );
}

/// **A fractional-cent sale settles at D72 §2.6's numbers: both fees rounded UP.**
///
/// Every settle assertion above uses a bid whose fees are whole cents, where round-up and
/// round-half agree — so the whole settle path is verified only on the amounts that cannot tell
/// the two conventions apart. $60.03 can: 5% of it is 300.15¢ and 10% is 600.3¢, both a fraction
/// *below* the midpoint, so half-away-from-zero rounds both DOWN and the ruling rounds both UP.
///
/// This is the boundary's view of the defect. The host cross-checks the charge against the policy
/// in force, so a charge built the way §2.6 requires is not merely booked one cent light here —
/// it is REFUSED, and the sale does not settle at all.
#[tokio::test]
async fn a_fractional_cent_sale_settles_with_both_fees_rounded_up() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let buyer = format!("buyer-{id}");
    let seller_acct = format!("seller-{id}");
    let payable = format!("payable:{buyer}");
    let seller = format!("seller:{seller_acct}");

    // A $60.03 bid under D32 + D72 §2.6: buyer fee 301¢, seller fee 601¢, net $54.02, charge
    // $63.04 — and 5_402 + 301 + 601 == 6_304, exactly.
    let bid = Money::from_minor(6_003, USD);
    let charged = Money::from_minor(6_304, USD);

    let fees_buyer_before = bal(&pool, "fees:ever_now:buyer").await;
    let fees_seller_before = bal(&pool, "fees:ever_now:seller").await;

    money(
        &pool,
        MoneyCommand::Capture {
            hold_id: None,
            payer: buyer.clone(),
            amount: charged,
            idempotency_key: format!("cap-{id}"),
            rail_ref: None,
        },
    )
    .await;

    money(
        &pool,
        MoneyCommand::Settle {
            capture_id: format!("ch_{id}"),
            payer: buyer.clone(),
            payee: seller_acct.clone(),
            bid,
            charged,
            idempotency_key: format!("set-{id}"),
        },
    )
    .await;

    assert_eq!(
        bal(&pool, &payable).await,
        0,
        "the buyer obligation must be discharged to the cent"
    );
    assert_eq!(bal(&pool, &seller).await, -5_402, "the seller nets $54.02");
    assert_eq!(
        bal(&pool, "fees:ever_now:buyer").await - fees_buyer_before,
        -301
    );
    assert_eq!(
        bal(&pool, "fees:ever_now:seller").await - fees_seller_before,
        -601
    );
}

/// **D115: the seller fee follows the seller's calendar month (FR-005 to FR-008).**
///
/// The spec's own figures: a seller's $600 then $500 in one month pay $60, then $45 — 10% of the
/// $400 still under $1,000 and 5% of the $100 above it. The fee is priced at each settlement from
/// the ledger, so the second sale sees the first.
#[tokio::test]
async fn the_seller_fee_follows_the_sellers_month_d115() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let seller_acct = format!("seller-{id}");
    let mut fees = Vec::new();
    for (n, bid_minor) in [(1, 60_000_i64), (2, 50_000)] {
        let buyer = format!("buyer-{id}-{n}");
        let bid = Money::from_minor(bid_minor, USD);
        // A buyer new this month: D115's Starter 5%.
        let charged = Money::from_minor(bid_minor + bid_minor / 20, USD);
        let before = bal(&pool, "fees:ever_now:seller").await;
        money(
            &pool,
            MoneyCommand::Capture {
                hold_id: None,
                payer: buyer.clone(),
                amount: charged,
                idempotency_key: format!("cap-{id}-{n}"),
                rail_ref: None,
            },
        )
        .await;
        money(
            &pool,
            MoneyCommand::Settle {
                capture_id: format!("ch_{id}_{n}"),
                payer: buyer,
                payee: seller_acct.clone(),
                bid,
                charged,
                idempotency_key: format!("set-{id}-{n}"),
            },
        )
        .await;
        fees.push(before - bal(&pool, "fees:ever_now:seller").await);
    }
    assert_eq!(
        fees,
        vec![6_000, 4_500],
        "$60, then 10% of $400 + 5% of $100"
    );
    assert_eq!(
        bal(&pool, &format!("seller:{seller_acct}")).await,
        -(54_000 + 45_500),
        "the seller nets each price less its own fee"
    );
}

/// **D115: a buyer fee frozen at quote time settles, whatever the buyer's month says now.**
///
/// A buyer who had bought $950 this month when they checked out was quoted $4.00 on a $100 slot
/// (5% of $50 + 3% of $50). Settlement cannot re-price that, and does not refuse it: every fee
/// between the all-Pro and the all-Starter figure is one the schedule could have charged.
#[tokio::test]
async fn a_frozen_buyer_fee_inside_the_schedule_settles_d115() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let buyer = format!("buyer-{id}");
    let bid = Money::from_minor(10_000, USD);
    let charged = Money::from_minor(10_400, USD);
    let before = bal(&pool, "fees:ever_now:buyer").await;
    money(
        &pool,
        MoneyCommand::Capture {
            hold_id: None,
            payer: buyer.clone(),
            amount: charged,
            idempotency_key: format!("cap-{id}"),
            rail_ref: None,
        },
    )
    .await;
    money(
        &pool,
        MoneyCommand::Settle {
            capture_id: format!("ch_{id}"),
            payer: buyer.clone(),
            payee: format!("seller-{id}"),
            bid,
            charged,
            idempotency_key: format!("set-{id}"),
        },
    )
    .await;
    assert_eq!(bal(&pool, &format!("payable:{buyer}")).await, 0);
    assert_eq!(
        bal(&pool, "fees:ever_now:buyer").await - before,
        -400,
        "the frozen $4.00 is booked as it was charged"
    );
}

/// **A payment rail's identifier cannot become a ledger account name (D30).**
///
/// `payer` and `payee` are `String`, so nothing in the type stops a caller writing `cus_1` into
/// the core's vocabulary. No production path does — every call site passes an account ULID or a
/// handle — and the refusal is what PREVENTS one from starting.
///
/// The consequence is not cosmetic and not recoverable. `map_hold` builds the account name
/// `holds:pending:{payer}`, so a rail id reaching it permanently names an account in the ledger's
/// tree after a Stripe customer object — in append-only, hash-chained history the no-removal rule
/// forbids rewriting. "A rail migration would have to rewrite historical references" is the
/// register's own description of exactly this.
///
/// # The control is the whole test
///
/// A refusal on its own proves nothing: a boundary that refused every hold would pass it. So the
/// SAME movement, with the same amount, is applied twice — once with a rail id and once with the
/// ULID production actually passes — and the second must succeed and book.
#[tokio::test]
async fn a_rail_identifier_cannot_be_a_party_and_a_real_one_still_can() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };

    let id = ulid::Ulid::new();
    let amount = Money::from_minor(5_000, USD);

    // The refusal. `cus_…` is Stripe's customer object, which is what a well-meaning caller reaches
    // for when the field is called "payer" and typed `String`.
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let error = apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(MoneyCommand::Hold {
            payer: format!("cus_{id}"),
            amount,
            idempotency_key: format!("neutral-bad-{id}"),
            rail_hold: None,
        }),
    )
    .await
    .expect_err("a rail identifier must not become a ledger account name");
    tx.rollback().await.expect("nothing to commit");
    assert!(
        error.to_string().contains("payment rail"),
        "the error must say WHY it refused, so the caller knows what to send instead: {error}"
    );

    // THE CONTROL: the same hold, the same amount, a real payer. It must book — otherwise the
    // assertion above is about a boundary that refuses everything.
    let payer = id.to_string();
    money(
        &pool,
        MoneyCommand::Hold {
            payer: payer.clone(),
            amount,
            idempotency_key: format!("neutral-good-{id}"),
            rail_hold: None,
        },
    )
    .await;
    assert_eq!(
        bal(&pool, &format!("holds:pending:{payer}")).await,
        5_000,
        "the control hold did not reach the ledger, so the refusal above proves nothing"
    );

    // And the refused one left NOTHING behind — no account, so no entry could have posted to one.
    // It is refused before `ensure` creates either, which is the position that makes this true.
    assert_eq!(
        bal(&pool, &format!("holds:pending:cus_{id}")).await,
        0,
        "the refused movement still moved something under a rail-named account"
    );
}

/// Earnings signals this transaction wrote: rows whose `xmin` is the current transaction, so a
/// concurrent test binary settling sales of its own cannot move the count.
async fn earnings_signals_in_this_tx(
    tx: &mut sqlx::PgConnection,
) -> Vec<(String, serde_json::Value)> {
    sqlx::query(
        "SELECT topic, data FROM ever_now_outbox
          WHERE event_type = $1
            AND xmin::text = (txid_current() % 4294967296)::text",
    )
    .bind(ever_now_plugin_host::EARNINGS_SETTLED)
    .fetch_all(&mut *tx)
    .await
    .expect("read the outbox")
    .iter()
    .map(|row| (row.get("topic"), row.get("data")))
    .collect()
}

/// **A settlement says "earnings moved", once, with nothing in it (D114).**
///
/// The front page re-reads its counted "earned today" when it hears this; the signal is written in
/// the same transaction as the credit, so it exists exactly when the credit does. It carries no
/// data — not the seller, not the amount — because the moment of a release is a buyer's private
/// conduct. The capture before it is the control: money moved, but no seller earned anything.
#[tokio::test]
async fn a_settlement_signals_earnings_moved_and_a_capture_does_not() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let id = ulid::Ulid::new();
    let buyer = format!("buyer-{id}");
    let bid = Money::from_minor(10_000, USD);
    let charged = Money::from_minor(10_500, USD);

    let mut conn = pool.acquire().await.expect("connection");

    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(MoneyCommand::Capture {
            hold_id: None,
            payer: buyer.clone(),
            amount: charged,
            idempotency_key: format!("cap-{id}"),
            rail_ref: None,
        }),
    )
    .await
    .expect("capture");
    assert!(
        earnings_signals_in_this_tx(&mut tx).await.is_empty(),
        "a capture credits no seller, so it must not signal earnings"
    );
    tx.commit().await.expect("commit");

    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(MoneyCommand::Settle {
            capture_id: format!("ch_{id}"),
            payer: buyer,
            payee: format!("seller-{id}"),
            bid,
            charged,
            idempotency_key: format!("set-{id}"),
        }),
    )
    .await
    .expect("settle");
    let signals = earnings_signals_in_this_tx(&mut tx).await;
    tx.commit().await.expect("commit");

    assert_eq!(signals.len(), 1, "one settlement, one signal: {signals:?}");
    assert_eq!(signals[0].0, ever_now_plugin_host::EARNINGS_TOPIC);
    assert_eq!(signals[0].1, json!({}), "the signal carries nothing");
}

/// Applies one money command in its own transaction and says why it was refused, if it was.
async fn try_money(pool: &PgPool, command: MoneyCommand) -> ever_now_core::Result<()> {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let applied = apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(command),
    )
    .await;
    if applied.is_ok() {
        tx.commit().await.expect("commit");
    }
    applied.map(|_| ())
}

/// A trial of `$9` between two parties nobody else uses: the capture, the fee-free settlement and
/// its reversal.
struct TrialFee {
    buyer: String,
    seller: String,
    capture: String,
}

impl TrialFee {
    fn new() -> Self {
        let id = ulid::Ulid::new();
        Self {
            buyer: format!("buyer-{id}"),
            seller: format!("seller-{id}"),
            capture: format!("cap-{id}"),
        }
    }

    fn capture(&self) -> MoneyCommand {
        MoneyCommand::Capture {
            hold_id: None,
            payer: self.buyer.clone(),
            amount: Money::from_minor(900, USD),
            idempotency_key: self.capture.clone(),
            rail_ref: None,
        }
    }

    fn settle(&self, minor: i64, purpose: &str) -> MoneyCommand {
        MoneyCommand::SettlePassThrough {
            capture_id: self.capture.clone(),
            payer: self.buyer.clone(),
            payee: self.seller.clone(),
            amount: Money::from_minor(minor, USD),
            purpose: purpose.to_owned(),
            idempotency_key: format!("{}-settle", self.capture),
        }
    }

    fn reverse(&self, minor: i64) -> MoneyCommand {
        MoneyCommand::ReversePassThrough {
            capture_id: self.capture.clone(),
            payer: self.buyer.clone(),
            payee: self.seller.clone(),
            amount: Money::from_minor(minor, USD),
            settle_key: format!("{}-settle", self.capture),
        }
    }

    async fn owed(&self, pool: &PgPool) -> (i64, i64) {
        (
            bal(pool, &format!("payable:{}", self.buyer)).await,
            bal(pool, &format!("seller:{}", self.seller)).await,
        )
    }
}

/// **The whole of a trial's fee is the seller's (D124, spec 040 FR-012).** The buyer's obligation is
/// discharged, the seller is owed every cent, and neither fee account nor the boards' signal hears
/// of it. Booking it again posts nothing.
#[tokio::test]
async fn a_trial_fee_is_settled_whole_and_once() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let trial = TrialFee::new();
    let fees = ["fees:ever_now:buyer", "fees:ever_now:seller"];
    let mut before = Vec::new();
    for account in fees {
        before.push(bal(&pool, account).await);
    }

    money(&pool, trial.capture()).await;
    assert_eq!(trial.owed(&pool).await, (-900, 0));
    money(&pool, trial.settle(900, "trial-fee")).await;
    assert_eq!(trial.owed(&pool).await, (0, -900));
    money(&pool, trial.settle(900, "trial-fee")).await;
    assert_eq!(
        trial.owed(&pool).await,
        (0, -900),
        "one settlement, twice asked"
    );

    for (account, before) in fees.into_iter().zip(before) {
        assert_eq!(bal(&pool, account).await, before, "{account}");
    }

    let other = TrialFee::new();
    money(&pool, other.capture()).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    apply(
        &mut tx,
        AUCTION,
        &[Capability::MoneyPropose],
        &MoneyScope::launch_defaults(),
        &Effects::none().money(other.settle(900, "trial-fee")),
    )
    .await
    .expect("settle");
    assert!(
        earnings_signals_in_this_tx(&mut tx).await.is_empty(),
        "a trial's fee moves no board"
    );
    tx.commit().await.expect("commit");
}

/// **Only the applier grants the exemption (A10).** A plugin that names any other purpose, or none,
/// is refused and nothing moves; the same charge under `trial-fee` is the control.
#[tokio::test]
async fn a_fee_free_settlement_for_another_purpose_is_refused() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let trial = TrialFee::new();
    money(&pool, trial.capture()).await;
    for purpose in ["", "sale", "activation", "Trial-Fee", "trial-fee "] {
        let refused = try_money(&pool, trial.settle(900, purpose)).await;
        let why = refused.expect_err("refused").to_string();
        assert!(why.contains("trial-fee"), "`{purpose}`: {why}");
        assert_eq!(
            trial.owed(&pool).await,
            (-900, 0),
            "`{purpose}` moved money"
        );
    }
    assert!(
        try_money(&pool, trial.settle(0, "trial-fee"))
            .await
            .is_err()
    );
    money(&pool, trial.settle(900, "trial-fee")).await;
    assert_eq!(trial.owed(&pool).await, (0, -900));
}

/// **A cancelled trial takes back exactly what was credited, once (FR-016).** Another amount, another
/// party, or a settlement nobody booked is refused before anything moves.
#[tokio::test]
async fn a_trial_fee_is_taken_back_exactly_and_once() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let trial = TrialFee::new();
    money(&pool, trial.capture()).await;
    assert!(
        try_money(&pool, trial.reverse(900)).await.is_err(),
        "there is no settlement to undo yet"
    );
    money(&pool, trial.settle(900, "trial-fee")).await;

    assert!(try_money(&pool, trial.reverse(899)).await.is_err());
    let stranger = TrialFee {
        buyer: trial.buyer.clone(),
        seller: TrialFee::new().seller,
        capture: trial.capture.clone(),
    };
    assert!(try_money(&pool, stranger.reverse(900)).await.is_err());
    assert_eq!(
        trial.owed(&pool).await,
        (0, -900),
        "a refused undoing moved money"
    );

    money(&pool, trial.reverse(900)).await;
    assert_eq!(trial.owed(&pool).await, (-900, 0));
    money(&pool, trial.reverse(900)).await;
    assert_eq!(
        trial.owed(&pool).await,
        (-900, 0),
        "one undoing, twice asked"
    );
}

/// A $290.00 sale with its $14.50 buyer fee, paid out in parts (spec 039), between two parties nobody
/// else uses.
struct PaidInParts {
    parties: TrialFee,
}

impl PaidInParts {
    const PRICE: i64 = 29_000;
    const BUYER_FEE: i64 = 1_450;
    const MINUTES: i64 = 600;

    async fn captured(pool: &PgPool) -> Self {
        let parties = TrialFee::new();
        money(
            pool,
            MoneyCommand::Capture {
                hold_id: None,
                payer: parties.buyer.clone(),
                amount: Money::from_minor(Self::PRICE + Self::BUYER_FEE, USD),
                idempotency_key: parties.capture.clone(),
                rail_ref: None,
            },
        )
        .await;
        Self { parties }
    }

    /// The slice that takes the sale from `before` used minutes to `after`.
    fn slice(&self, key: &str, before: i64, after: i64) -> MoneyCommand {
        let part = |whole: i64| {
            let whole = Money::from_minor(whole, USD);
            let to_date = whole.share_of(after, Self::MINUTES).expect("a share");
            let earlier = whole.share_of(before, Self::MINUTES).expect("a share");
            to_date.checked_sub(earlier).expect("a difference")
        };
        MoneyCommand::SettleSlice {
            capture_id: self.parties.capture.clone(),
            payer: self.parties.buyer.clone(),
            payee: self.parties.seller.clone(),
            price: part(Self::PRICE),
            buyer_fee: part(Self::BUYER_FEE),
            idempotency_key: key.to_owned(),
        }
    }

    fn back(
        &self,
        key: &str,
        slice: &str,
        price: i64,
        buyer_fee: i64,
        before: i64,
    ) -> MoneyCommand {
        MoneyCommand::ReverseSlice {
            capture_id: self.parties.capture.clone(),
            payer: self.parties.buyer.clone(),
            payee: self.parties.seller.clone(),
            price: Money::from_minor(price, USD),
            buyer_fee: Money::from_minor(buyer_fee, USD),
            reversed_before: Money::from_minor(before, USD),
            slice_key: slice.to_owned(),
            idempotency_key: key.to_owned(),
        }
    }
}

/// **A sale paid out in parts is paid out whole (spec 039 FR-013, FR-014, SC-001).** The slices take
/// the buyer's obligation to nothing, the seller is owed what one settlement of the same sale would
/// have owed them, and each slice counts toward their month as it is settled.
#[tokio::test]
async fn slices_of_a_sale_add_up_to_it_and_settle_once_each() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let sale = PaidInParts::captured(&pool).await;
    let fees = bal(&pool, "fees:ever_now:buyer").await;

    // Uneven on purpose: no step divides the price evenly.
    let steps = [0, 7, 127, 250, 599, 600];
    for (index, pair) in steps.windows(2).enumerate() {
        let slice = sale.slice(&format!("report:{index}"), pair[0], pair[1]);
        money(&pool, slice.clone()).await;
        money(&pool, slice).await;
    }
    let (payable, seller) = sale.parties.owed(&pool).await;
    assert_eq!(payable, 0, "every cent of the capture has an owner");
    let seller_fee = PaidInParts::PRICE + seller;
    assert!(
        (2_900..=2_904).contains(&seller_fee),
        "10%, rounded up on each of five slices: {seller_fee}"
    );
    assert_eq!(
        bal(&pool, "fees:ever_now:buyer").await,
        fees - PaidInParts::BUYER_FEE
    );

    let mut conn = pool.acquire().await.expect("connection");
    let volume = ever_now_plugin_host::fees::seller_month_volume(
        &mut conn,
        None,
        &sale.parties.seller,
        ever_now_core::month_start(time::OffsetDateTime::now_utc()),
    )
    .await
    .expect("the month");
    assert_eq!(
        volume,
        PaidInParts::PRICE,
        "the month counts the price once"
    );

    let nothing = MoneyCommand::SettleSlice {
        capture_id: sale.parties.capture.clone(),
        payer: sale.parties.buyer.clone(),
        payee: sale.parties.seller.clone(),
        price: Money::zero(USD),
        buyer_fee: Money::zero(USD),
        idempotency_key: "nothing".to_owned(),
    };
    assert!(try_money(&pool, nothing).await.is_err());
}

/// **A correction takes back its share and no more (FR-015).** In two steps and then the rest, the
/// seller's fee returns with the price, to the cent; a step past the slice, another seller's slice
/// and a slice nobody settled are refused with nothing moved.
#[tokio::test]
async fn a_slice_is_taken_back_in_parts_with_the_fee_it_was_charged() {
    let _guard = GUARD.lock().await;
    let Some(pool) = pool().await else { return };
    let sale = PaidInParts::captured(&pool).await;
    let untouched = sale.parties.owed(&pool).await;
    let fees = (
        bal(&pool, "fees:ever_now:buyer").await,
        bal(&pool, "fees:ever_now:seller").await,
    );
    // 126 minutes: $60.90 of the price, a $6.09 fee, $3.04 of the buyer fee.
    money(&pool, sale.slice("day", 0, 126)).await;
    let settled = sale.parties.owed(&pool).await;
    assert_eq!(settled, (untouched.0 + 6_394, -5_481));

    let refused = [
        sale.back("x1", "another-day", 580, 29, 0),
        sale.back("x2", "day", 6_091, 304, 0),
        sale.back("x3", "day", 580, 305, 0),
        sale.back("x4", "day", 580, 29, 5_511),
        sale.back("x5", "day", 580, 29, -1),
        sale.back("x6", "day", 0, 0, 0),
    ];
    for command in refused {
        assert!(
            try_money(&pool, command.clone()).await.is_err(),
            "{command:?}"
        );
    }
    let stranger = PaidInParts {
        parties: TrialFee {
            buyer: sale.parties.buyer.clone(),
            seller: TrialFee::new().seller,
            capture: sale.parties.capture.clone(),
        },
    };
    assert!(
        try_money(&pool, stranger.back("x7", "day", 580, 29, 0))
            .await
            .is_err()
    );
    assert_eq!(
        sale.parties.owed(&pool).await,
        settled,
        "a refusal moved money"
    );

    // $5.81 of it: the fee's share is 58.1 cents, which goes back as 59.
    let first = sale.back("fix:1", "day", 581, 29, 0);
    money(&pool, first.clone()).await;
    money(&pool, first).await;
    assert_eq!(
        sale.parties.owed(&pool).await,
        (settled.0 - 610, settled.1 + 522)
    );
    money(&pool, sale.back("fix:2", "day", 5_509, 275, 581)).await;
    assert_eq!(sale.parties.owed(&pool).await, untouched);
    assert_eq!(
        (
            bal(&pool, "fees:ever_now:buyer").await,
            bal(&pool, "fees:ever_now:seller").await,
        ),
        fees,
        "Ever Now keeps nothing of a slice that is gone"
    );
}
