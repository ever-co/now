// SPDX-License-Identifier: Apache-2.0
//! The pure decision core, against spec 003's acceptance scenarios.
//!
//! No database anywhere in this file — that is the point of FR-1. Call the function, assert on
//! the effects.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point; a failed expect IS the test failing"
)]

use ever_now_core::{Currency, Money, MoneyCommand};
use ever_now_plugin_api::Effect;
use ever_now_plugin_auction::engine::{
    AuctionPolicy, BidOutcome, BidRequest, CloseOutcome, IdleListing, Lane, OpenAuction, SoftClose,
    Standing, decide_bid, decide_buy_now, decide_close, slot_commitment,
};
use time::{Duration, OffsetDateTime, macros::datetime};

const USD: Currency = Currency::Usd;

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, USD)
}

fn t0() -> OffsetDateTime {
    datetime!(2026-09-01 12:00 UTC)
}

fn idle_maria() -> IdleListing {
    IdleListing {
        seller: "maria".to_owned(),
        block: Duration::hours(1),
        floor: usd(6_000),
        paused: false,
        escrow: false,
        queue_until: t0(),
        lead_offset: Duration::ZERO,
        operator_start: false,
    }
}

fn open_auction(leader: Option<Standing>) -> OpenAuction {
    OpenAuction {
        id: "01ROUND".to_owned(),
        seller: "maria".to_owned(),
        block: Duration::hours(1),
        floor: usd(6_000),
        scheduled_close: t0() + Duration::hours(1),
        hard_cap: t0() + Duration::hours(1) + Duration::minutes(15),
        leader,
        escrow: false,
        queue_until: t0() + Duration::hours(1),
        lead_offset: Duration::ZERO,
        operator_start: false,
    }
}

fn bid(bidder: &str, minor: i64, key: &str) -> BidRequest {
    BidRequest {
        bidder: bidder.to_owned(),
        amount: usd(minor),
        idempotency_key: key.to_owned(),
        rail_hold: None,
        buyer_fee: None,
    }
}

fn money_commands(decision_effects: &ever_now_plugin_api::Effects) -> Vec<&MoneyCommand> {
    decision_effects
        .as_slice()
        .iter()
        .filter_map(|effect| match effect {
            Effect::Money(command) => Some(command),
            _ => None,
        })
        .collect()
}

// ── US1: buy-now on an idle seller ──────────────────────────────────────────────────────────

/// US1.1 — a bid at the floor wins immediately: Capture for bid + 5%, then Settle.
#[test]
fn buy_now_at_floor_wins_with_capture_and_settle() {
    let decision = decide_buy_now(
        &idle_maria(),
        &bid("ben", 6_000, "k1"),
        t0(),
        &AuctionPolicy::defaults(),
    )
    .unwrap();

    let BidOutcome::Won { slot, charged, .. } = &decision.outcome else {
        panic!("expected a win, got {:?}", decision.outcome);
    };
    // $60 bid + 5% buyer fee = $63 charged (spec 003 US1 scenario 1).
    assert_eq!(charged.minor(), 6_300);
    assert_eq!(slot.start, t0());
    assert_eq!(slot.end, t0() + Duration::hours(1));

    let money = money_commands(&decision.effects);
    assert_eq!(money.len(), 2, "capture then settle, nothing else");
    let MoneyCommand::Capture {
        amount, hold_id, ..
    } = money[0]
    else {
        panic!("first money effect must be the capture, got {:?}", money[0]);
    };
    assert_eq!(amount.minor(), 6_300);
    assert!(hold_id.is_none(), "buy-now charges outright — no hold");
    let MoneyCommand::Settle {
        bid: b, charged: c, ..
    } = money[1]
    else {
        panic!("second money effect must be the settle, got {:?}", money[1]);
    };
    assert_eq!(b.minor(), 6_000);
    assert_eq!(c.minor(), 6_300);
}

/// US1.2 — below the floor: rejected, and the effects are EMPTY. A rejected bid produces no
/// partial state; an effect on this path would half-happen somewhere.
#[test]
fn a_bid_below_floor_is_rejected_with_no_effects() {
    let decision = decide_buy_now(
        &idle_maria(),
        &bid("ben", 5_900, "k1"),
        t0(),
        &AuctionPolicy::defaults(),
    )
    .unwrap();
    assert!(matches!(decision.outcome, BidOutcome::Rejected { .. }));
    assert!(
        decision.effects.is_empty(),
        "a rejection must decide nothing: {:?}",
        decision.effects.as_slice()
    );
}

/// D43 — a paused seller sells nothing, whatever the price.
#[test]
fn a_paused_seller_rejects_buy_now() {
    let mut listing = idle_maria();
    listing.paused = true;
    let decision = decide_buy_now(
        &listing,
        &bid("ben", 100_000, "k1"),
        t0(),
        &AuctionPolicy::defaults(),
    )
    .unwrap();
    assert!(matches!(decision.outcome, BidOutcome::Rejected { .. }));
    assert!(decision.effects.is_empty());
}

// ── US2: the ascending auction ──────────────────────────────────────────────────────────────

fn ben_leads() -> Standing {
    Standing {
        bidder: "ben".to_owned(),
        amount: usd(6_000),
        charged: usd(6_300),
        money_ref: "k1:hold".to_owned(),
        placed_at: t0(),
    }
}

/// US2.1 — a higher bid displaces the leader; the old hold is released IN FULL, and the release
/// is byte-exact against what was held (US2.3).
#[test]
fn an_outbid_releases_the_previous_hold_exactly() {
    let auction = open_auction(Some(ben_leads()));
    // D80's $5 floor binds below $100, so the minimum to displace $60 is $65.
    let decision = decide_bid(
        &auction,
        &bid("chidi", 6_500, "k2"),
        t0() + Duration::minutes(5),
        SoftClose::for_duration(Duration::hours(1)),
        &AuctionPolicy::defaults(),
    )
    .unwrap();

    assert!(matches!(decision.outcome, BidOutcome::Leading { .. }));
    let money = money_commands(&decision.effects);
    assert_eq!(money.len(), 2, "hold the new leader, release the old");
    let MoneyCommand::Hold { amount, .. } = money[0] else {
        panic!("first: hold for the new leader, got {:?}", money[0]);
    };
    assert_eq!(amount.minor(), 6_825, "$65 + 5% fee, held in full");
    let MoneyCommand::ReleaseHold {
        amount,
        hold_id,
        payer,
    } = money[1]
    else {
        panic!("second: release the outbid leader, got {:?}", money[1]);
    };
    assert_eq!(
        amount.minor(),
        6_300,
        "exactly what was held — not a cent less"
    );
    assert_eq!(hold_id, "k1:hold");
    assert_eq!(payer, "ben");
}

/// US2.2 — a tie does not displace the incumbent: the earlier bid was committed first.
#[test]
fn a_tie_is_rejected_and_decides_nothing() {
    let auction = open_auction(Some(ben_leads()));
    let decision = decide_bid(
        &auction,
        &bid("chidi", 6_000, "k2"),
        t0() + Duration::minutes(5),
        SoftClose::for_duration(Duration::hours(1)),
        &AuctionPolicy::defaults(),
    )
    .unwrap();
    assert!(matches!(decision.outcome, BidOutcome::Rejected { .. }));
    assert!(decision.effects.is_empty());
}

/// D80's launch control: below $100 the $5 floor, not the percentage, sets the ladder.
#[test]
fn a_five_dollar_standing_bid_requires_ten_dollars_to_displace() {
    let minimum = AuctionPolicy::defaults()
        .minimum_to_displace(usd(500))
        .unwrap();

    assert_eq!(minimum, usd(1_000));
}

/// D80's $5 floor governs the launch ladder through $100; above it, D72's 5% rate governs.
#[test]
fn the_increment_scales_with_price_and_has_a_floor() {
    let policy = AuctionPolicy::defaults();
    // Money equality checks both the hand-derived minor-unit result and the standing currency.
    for (standing, expected) in [
        (0, 500),
        (1_000, 1_500),
        (2_000, 2_500),
        (6_000, 6_500),
        (10_000, 10_500),
        (1_000_000, 1_050_000),
    ] {
        assert_eq!(
            policy.minimum_to_displace(usd(standing)).unwrap(),
            usd(expected)
        );
    }
}

/// **The increment is D72 §2.7, not §2.6 — and it does not share a rounding default with the fee.**
///
/// [`AuctionPolicy::minimum_to_displace`] and the fee path both reach `Money::apply_rate`, which
/// would otherwise carry one implicit convention for both. §2.6 rules that a *fee* rounds up; nothing rules that
/// an increment does, and raising the bar to outbid is a different product question from what Ever Now
/// charges. Implementing §2.6 by changing that shared default would move this number too.
///
/// So the fee rule lives in `Money::fee_at_rate` and the increment names its own
/// rounding at the call site. This asserts the number on the one shape where the two conventions
/// diverge, so re-merging them is red here rather than a silent change to the auction.
#[test]
fn the_increment_rounds_at_the_midpoint_and_a_fee_fix_must_not_move_it() {
    let policy = AuctionPolicy::defaults();
    // $120.03 standing → 5% is exactly 600.15¢. Half-away-from-zero takes it to 600¢, clearing
    // D80's $5 floor, so the smallest displacing bid is $126.03. Round-up would make it $126.04.
    assert_eq!(
        policy.minimum_to_displace(usd(12_003)).unwrap().minor(),
        12_603
    );
}

// ── US4: the soft close ─────────────────────────────────────────────────────────────────────

/// US4.1 — a bid inside the quiet period moves the close to bid + Q.
#[test]
fn a_late_bid_extends_the_close_by_the_quiet_period() {
    let auction = open_auction(Some(ben_leads()));
    let soft = SoftClose::for_duration(Duration::hours(1));
    let late = auction.scheduled_close - Duration::seconds(30);
    let decision = decide_bid(
        &auction,
        &bid("chidi", 6_500, "k2"),
        late,
        soft,
        &AuctionPolicy::defaults(),
    )
    .unwrap();
    let BidOutcome::Leading {
        scheduled_close, ..
    } = decision.outcome
    else {
        panic!("must lead");
    };
    assert_eq!(scheduled_close, late + soft.quiet_period);
}

/// The extension is ANNOUNCED, and only when it happened.
///
/// `auction.bid_leading` already carries the new `scheduled_close` on every bid, which is the same
/// number and a different fact: most bids leave the deadline exactly where it was. An integrator
/// driving a countdown off the leading event cannot tell an extension from an ordinary bid without
/// remembering the previous close and comparing — state we can spare them, and state they would
/// have wrong the first time they missed a delivery.
///
/// # The control is the bid that must NOT announce one
///
/// A test that only checks "a late bid emits the event" passes just as well on an implementation
/// that emits it on EVERY bid — and that version makes a countdown flash and settle on every bid in
/// the last minutes of an auction, which is exactly when somebody is watching it. So the early bid
/// sits beside the late one, in the same test, with the same auction.
#[test]
fn a_late_bid_announces_the_extension_and_an_early_one_announces_nothing() {
    let soft = SoftClose::for_duration(Duration::hours(1));
    let policy = AuctionPolicy::defaults();
    let auction = open_auction(Some(ben_leads()));

    let extended_of = |decision: &ever_now_plugin_auction::engine::Decision| {
        decision
            .effects
            .as_slice()
            .iter()
            .filter_map(|effect| match effect {
                ever_now_plugin_api::Effect::Event(event)
                    if event.event_type == ever_now_plugin_auction::engine::AUCTION_EXTENDED =>
                {
                    Some(event.data.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };

    // Inside the quiet period: the deadline moves, so it is announced.
    let late = auction.scheduled_close - Duration::seconds(30);
    let moved = decide_bid(
        &auction,
        &bid("chidi", 6_500, "k-late"),
        late,
        soft,
        &policy,
    )
    .unwrap();
    let announced = extended_of(&moved);
    assert_eq!(announced.len(), 1, "a real extension was not announced");
    let event = &announced[0];
    // Both ends, because "it moved" is only actionable beside what it moved FROM.
    assert!(
        event["previous_close"].as_str().is_some(),
        "the announcement does not say what the deadline WAS: {event}"
    );
    assert!(
        event["scheduled_close"].as_str().is_some(),
        "the announcement does not say what the deadline IS: {event}"
    );
    // And the ceiling, disclosed rather than discovered: extensions end, and somebody watching a
    // bidding war needs to know that before they plan around one.
    assert!(
        event["hard_cap"].as_str().is_some(),
        "the announcement does not disclose the cap extensions stop at: {event}"
    );
    assert_ne!(
        event["previous_close"], event["scheduled_close"],
        "an extension was announced that moved nothing: {event}"
    );

    // THE CONTROL: a bid well outside the quiet period leaves the deadline alone, and must say
    // nothing. Same auction, same policy, one input different.
    let early = auction.scheduled_close - soft.quiet_period - Duration::minutes(5);
    let still = decide_bid(
        &auction,
        &bid("chidi", 7_000, "k-early"),
        early,
        soft,
        &policy,
    )
    .unwrap();
    assert!(
        extended_of(&still).is_empty(),
        "an ordinary bid announced an extension that did not happen"
    );
}

/// US4.2 — repeated late bids cannot push the close past the disclosed hard cap. The verification
/// plan's control: without the cap this loop would never converge, so the assertion IS the bound.
#[test]
fn repeated_late_bids_hard_close_at_e_max() {
    let policy = AuctionPolicy::defaults();
    let soft = SoftClose::for_duration(Duration::hours(1));
    let mut auction = open_auction(Some(ben_leads()));
    let mut amount = 6_500;
    for (key, round) in (2..).zip(0..1_000) {
        let now = auction.scheduled_close - Duration::seconds(1);
        let decision = decide_bid(
            &auction,
            &bid("chidi", amount, &format!("k{key}")),
            now,
            soft,
            &AuctionPolicy::defaults(),
        )
        .unwrap();
        let BidOutcome::Leading {
            scheduled_close,
            money_ref,
            charged,
            ..
        } = decision.outcome
        else {
            panic!("every bid here clears the increment");
        };
        assert!(
            scheduled_close <= auction.hard_cap,
            "round {round}: the close escaped the disclosed cap"
        );
        if scheduled_close == auction.hard_cap && auction.scheduled_close == auction.hard_cap {
            return; // converged: the cap held under sustained sniping
        }
        auction.scheduled_close = scheduled_close;
        auction.leader = Some(Standing {
            bidder: "chidi".to_owned(),
            amount: usd(amount),
            charged,
            money_ref,
            placed_at: now,
        });
        amount = policy.minimum_to_displace(usd(amount)).unwrap().minor();
    }
    panic!("1,000 snipes and the auction never hard-closed — E_max is not a bound");
}

// ── US3: the close ──────────────────────────────────────────────────────────────────────────

/// US3.1/US3.2 — a close with a standing bid captures the hold, settles, and reports the winning
/// bid so the store can ratchet the floor to it (D9).
#[test]
fn a_close_with_a_leader_captures_and_settles() {
    let auction = open_auction(Some(ben_leads()));
    let decision = decide_close(
        &auction,
        auction.scheduled_close,
        Lane::Hold,
        "close:01ROUND",
    )
    .unwrap();

    let CloseOutcome::Settled {
        winner,
        winning_bid,
        slot,
        ..
    } = &decision.outcome
    else {
        panic!("must settle, got {:?}", decision.outcome);
    };
    assert_eq!(winner, "ben");
    assert_eq!(winning_bid.minor(), 6_000, "the ratchet's next floor (D9)");
    assert_eq!(slot.start, auction.scheduled_close.max(auction.queue_until));

    let money = money_commands(&decision.effects);
    assert_eq!(money.len(), 2);
    let MoneyCommand::Capture {
        hold_id, amount, ..
    } = money[0]
    else {
        panic!("capture first, got {:?}", money[0]);
    };
    assert_eq!(hold_id.as_deref(), Some("k1:hold"));
    assert_eq!(amount.minor(), 6_300);
    assert!(matches!(money[1], MoneyCommand::Settle { .. }));
}

/// US3.3 — no bids: idle again, and NO money moves.
#[test]
fn a_close_with_no_bids_lapses_and_moves_no_money() {
    let auction = open_auction(None);
    let decision = decide_close(
        &auction,
        auction.scheduled_close,
        Lane::Hold,
        "close:01ROUND",
    )
    .unwrap();
    assert!(matches!(decision.outcome, CloseOutcome::Lapsed));
    assert!(
        money_commands(&decision.effects).is_empty(),
        "a lapse moves no money"
    );
}

/// A close called before its time is a no-op — the job that raced a soft-close extension must
/// not close the auction early.
#[test]
fn an_early_close_call_does_nothing() {
    let auction = open_auction(Some(ben_leads()));
    let decision = decide_close(
        &auction,
        auction.scheduled_close - Duration::seconds(1),
        Lane::Hold,
        "close:01ROUND",
    )
    .unwrap();
    assert!(matches!(decision.outcome, CloseOutcome::NotDue { .. }));
    assert!(decision.effects.is_empty());
}

// ── US0: the datetime commitment ────────────────────────────────────────────────────────────

/// US0.2 — the queue is accounted for, not only the lead time: with a queue tail an hour out,
/// the slot starts after the queue, whatever the close says.
#[test]
fn the_commitment_accounts_for_the_queue_not_only_lead_time() {
    let close = t0();
    let queue_until = t0() + Duration::hours(3);
    let commitment = slot_commitment(
        close,
        queue_until,
        Duration::minutes(30),
        Duration::hours(1),
    );
    assert_eq!(commitment.start, queue_until + Duration::minutes(30));
    assert_eq!(commitment.end, commitment.start + Duration::hours(1));
}

// ── The lanes and the soft-close table ──────────────────────────────────────────────────────

/// D1 — hour/day hold; week/month capture. Sub-hour rides the hold lane as the documented
/// engineering default (spec 003's open lane question).
#[test]
fn lanes_follow_d1() {
    assert_eq!(Lane::for_duration(Duration::minutes(15)), Lane::Hold);
    assert_eq!(Lane::for_duration(Duration::hours(1)), Lane::Hold);
    assert_eq!(Lane::for_duration(Duration::hours(8)), Lane::Hold);
    assert_eq!(Lane::for_duration(Duration::hours(40)), Lane::Capture);
    assert_eq!(Lane::for_duration(Duration::hours(176)), Lane::Capture);
}

/// Doc 03 §3.5 — the published table, and the downward formula reproducing its hour row.
#[test]
fn soft_close_matches_the_published_table() {
    let hour = SoftClose::for_duration(Duration::hours(1));
    assert_eq!(hour.quiet_period, Duration::minutes(5));
    assert_eq!(hour.max_extension, Duration::minutes(15));

    let day = SoftClose::for_duration(Duration::hours(8));
    assert_eq!(day.quiet_period, Duration::minutes(10));
    assert_eq!(day.max_extension, Duration::minutes(60));

    let month = SoftClose::for_duration(Duration::hours(176));
    assert_eq!(month.quiet_period, Duration::minutes(10));
    assert_eq!(month.max_extension, Duration::hours(6));

    // 15 minutes: Q = max(30 s, 900/12 s) = 75 s; E_max = 225 s.
    let quarter = SoftClose::for_duration(Duration::minutes(15));
    assert_eq!(quarter.quiet_period, Duration::seconds(75));
    assert_eq!(quarter.max_extension, Duration::seconds(225));

    // 6 minutes (T_min): the 30 s floor binds.
    let six = SoftClose::for_duration(Duration::minutes(6));
    assert_eq!(six.quiet_period, Duration::seconds(30));
}

// ── The property test: highest bid wins, always (D49) ───────────────────────────────────────

mod properties {
    use proptest::prelude::*;

    use super::*;

    proptest! {
        /// Over arbitrary bid sequences, the surviving leader is the highest bid that ever
        /// cleared its moment's minimum — and every displaced leader was released exactly what
        /// it was charged. Example tests only ever check the sequences someone thought of;
        /// this is the claim over all of them (spec 003's verification plan).
        #[test]
        fn highest_valid_bid_leads_and_releases_are_exact(
            amounts in proptest::collection::vec(5_000i64..1_000_000, 1..40)
        ) {
            let policy = AuctionPolicy::defaults();
            let soft = SoftClose::for_duration(Duration::hours(1));
            let mut auction = open_auction(None);
            let mut released: Vec<(String, i64)> = Vec::new();
            let mut held: Vec<(String, i64)> = Vec::new();
            let mut best_leading = 0i64;

            for (index, minor) in amounts.iter().enumerate() {
                let now = t0() + Duration::seconds(i64::try_from(index).unwrap());
                let request = bid(&format!("bidder{index}"), *minor, &format!("key{index}"));
                let decision = decide_bid(&auction, &request, now, soft, &policy).unwrap();
                match decision.outcome {
                    BidOutcome::Leading { charged, money_ref, scheduled_close, .. } => {
                        // Record the money trail.
                        for command in decision.effects.as_slice() {
                            match command {
                                ever_now_plugin_api::Effect::Money(MoneyCommand::Hold { amount, idempotency_key, .. }) =>
                                    held.push((idempotency_key.clone(), amount.minor())),
                                ever_now_plugin_api::Effect::Money(MoneyCommand::ReleaseHold { hold_id, amount, .. }) =>
                                    released.push((hold_id.clone(), amount.minor())),
                                _ => {}
                            }
                        }
                        prop_assert!(*minor > best_leading, "a bid led without beating the best: {} <= {}", minor, best_leading);
                        best_leading = *minor;
                        auction.scheduled_close = scheduled_close;
                        auction.leader = Some(Standing {
                            bidder: request.bidder.clone(),
                            amount: usd(*minor),
                            charged,
                            money_ref,
                            placed_at: now,
                        });
                    }
                    BidOutcome::Rejected { .. } => {
                        prop_assert!(decision.effects.is_empty());
                        if let Some(leader) = &auction.leader {
                            let minimum = policy.minimum_to_displace(leader.amount).unwrap().minor();
                            prop_assert!(*minor < minimum, "{minor} cleared {minimum} yet was rejected");
                        }
                    }
                    BidOutcome::Won { .. } => prop_assert!(false, "no buy-now on an open round"),
                }
            }

            // Every release matches its hold byte-for-byte; only the final leader's hold is open.
            for (hold_id, amount) in &released {
                prop_assert!(
                    held.iter().any(|(key, held_minor)| key == hold_id && held_minor == amount),
                    "release {hold_id} of {amount} matches no hold"
                );
            }
            prop_assert_eq!(held.len(), released.len() + usize::from(auction.leader.is_some()));
        }
    }
}

// ── Spec 005: escrow — the deferred settle ──────────────────────────────────────────────────

/// Scenario 1 — an escrow buy-now captures and does NOT settle; the silence-release job is
/// scheduled. The control is `buy_now_at_floor_wins_with_capture_and_settle` above: the same
/// close WITHOUT escrow must carry the settle.
#[test]
fn escrow_buy_now_captures_without_settling_and_schedules_release() {
    let mut listing = idle_maria();
    listing.escrow = true;
    let decision = decide_buy_now(
        &listing,
        &bid("ben", 6_000, "k1"),
        t0(),
        &AuctionPolicy::defaults(),
    )
    .unwrap();

    let BidOutcome::Won { release_at, .. } = &decision.outcome else {
        panic!("expected a win, got {:?}", decision.outcome);
    };
    // The window: 2 h past slot end for sub-day blocks (spec 005).
    assert_eq!(
        *release_at,
        Some(t0() + Duration::hours(1) + Duration::hours(2))
    );

    let money = money_commands(&decision.effects);
    assert_eq!(
        money.len(),
        1,
        "capture ONLY — the settle waits for release"
    );
    assert!(matches!(money[0], MoneyCommand::Capture { .. }));
    let has_release_job = decision.effects.as_slice().iter().any(|effect| {
        matches!(effect, ever_now_plugin_api::Effect::Job(job)
            if job.kind == ever_now_plugin_auction::engine::RELEASE_JOB)
    });
    assert!(
        has_release_job,
        "silence must have a scheduled voice (D40.1)"
    );
}

/// The same deferral on an auction close.
#[test]
fn escrow_close_captures_without_settling() {
    let mut auction = open_auction(Some(ben_leads()));
    auction.escrow = true;
    let decision = decide_close(
        &auction,
        auction.scheduled_close,
        Lane::Hold,
        "close:01ROUND",
    )
    .unwrap();
    let CloseOutcome::Settled { release_at, .. } = &decision.outcome else {
        panic!("must settle-shape, got {:?}", decision.outcome);
    };
    assert!(release_at.is_some());
    let money = money_commands(&decision.effects);
    assert_eq!(money.len(), 1, "capture only");
    assert!(matches!(money[0], MoneyCommand::Capture { .. }));
}

/// The release question is the ruled wording, verbatim (D40): DID THIS HAPPEN, never "are you
/// satisfied". Pinned so a copy edit anywhere upstream goes red here.
#[test]
fn the_release_question_is_the_ruled_wording() {
    assert_eq!(
        ever_now_plugin_auction::engine::release_question("maria"),
        "Did maria give you the time you bought?"
    );
}

/// An upheld dispute refunds the FULL charge — Ever Now's buyer fee included, because keeping a fee
/// on time never given is revenue from nothing (spec 005 scenario 5).
#[test]
fn an_upheld_dispute_refunds_the_full_charge() {
    let pending = ever_now_plugin_auction::engine::PendingRelease {
        slot_id: "S1".to_owned(),
        seller: "maria".to_owned(),
        buyer: "ben".to_owned(),
        amount: usd(6_000),
        charged: usd(6_300),
        capture_ref: "k1:capture".to_owned(),
        start_at: datetime!(2026-09-01 15:00 UTC),
        end_at: datetime!(2026-09-01 16:00 UTC),
    };
    let effects = ever_now_plugin_auction::engine::decide_resolution(&pending, true);
    let money: Vec<_> = effects
        .as_slice()
        .iter()
        .filter_map(|effect| match effect {
            ever_now_plugin_api::Effect::Money(command) => Some(command),
            _ => None,
        })
        .collect();
    assert_eq!(money.len(), 1);
    let MoneyCommand::Refund { amount, .. } = money[0] else {
        panic!("an upheld dispute refunds, got {:?}", money[0]);
    };
    assert_eq!(amount.minor(), 6_300, "the CHARGE, not the bid");
}

/// One pending escrow, for the resolution tests below.
fn pending_release() -> ever_now_plugin_auction::engine::PendingRelease {
    ever_now_plugin_auction::engine::PendingRelease {
        slot_id: "S1".to_owned(),
        seller: "maria".to_owned(),
        buyer: "ben".to_owned(),
        amount: usd(6_000),
        charged: usd(6_300),
        capture_ref: "k1:capture".to_owned(),
        start_at: datetime!(2026-09-01 15:00 UTC),
        end_at: datetime!(2026-09-01 16:00 UTC),
    }
}

/// The `escrow.resolved` payload of one decision.
fn resolved_payload(upheld: bool) -> serde_json::Value {
    let effects = ever_now_plugin_auction::engine::decide_resolution(&pending_release(), upheld);
    effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            Effect::Event(event) if event.event_type == "escrow.resolved" => {
                Some(event.data.clone())
            }
            _ => None,
        })
        .expect("a resolution publishes escrow.resolved")
}

/// 🛑 **N20 mails BOTH parties, so the ruling must name both.**
///
/// It named only the seller. The notify fan-out addresses the buyer by account id and `continue`s
/// without one, so the buyer's half of N20 was enabled in the catalogue, listed as built, and
/// could not fire at all — the plugin's own test passed because its fixture hand-wrote a `buyer`
/// into the payload that no emit site ever set. That is the same class as the buy-now sale that
/// mailed nobody: a lane whose only coverage was a fixture.
#[test]
fn a_resolution_names_the_buyer_so_their_half_of_n20_can_fire() {
    for upheld in [true, false] {
        let data = resolved_payload(upheld);
        assert_eq!(data["buyer"], "ben", "upheld={upheld}: {data}");
        assert_eq!(data["seller"], "maria", "upheld={upheld}: {data}");
        assert_eq!(
            data["charged_minor"], 6_300,
            "the mail states the CHARGE the buyer paid, fee included: {data}"
        );
        assert_eq!(data["currency"], "USD", "{data}");
    }
}

/// The refusal and every way it is ruled say which hours they are about. The mails are written from
/// these events alone, and without the window they could only print the slot's id.
#[test]
fn a_refusal_and_its_ruling_say_which_block_they_are_about() {
    use ever_now_plugin_auction::engine::{decide_dismissal_after_sale_settle, decide_dispute};
    let events = |effects: ever_now_plugin_api::Effects| -> Vec<serde_json::Value> {
        effects
            .as_slice()
            .iter()
            .filter_map(|effect| match effect {
                Effect::Event(event) if event.event_type.starts_with("escrow.") => {
                    Some(event.data.clone())
                }
                _ => None,
            })
            .filter(|data| data.get("outcome").is_some() || data.get("sale").is_some())
            .collect()
    };
    let mut told = events(decide_dispute(&pending_release()));
    told.extend(events(decide_dismissal_after_sale_settle(
        &pending_release(),
    )));
    told.extend([resolved_payload(true), resolved_payload(false)]);
    assert_eq!(told.len(), 4, "{told:?}");
    for data in told {
        assert_eq!(
            data["slot_window"],
            serde_json::json!({ "start": "2026-09-01T15:00:00Z", "end": "2026-09-01T16:00:00Z" }),
            "{data}"
        );
    }
}

/// The upheld branch carries the refund's `ever_now_rail_call` key, and the dismissed branch does not.
///
/// The key is what lets the mail say where the money IS rather than what the ruling decided
/// (D97 §2 / D76 c.3: the ruling is about the record). Its absence on the dismissed branch is just
/// as deliberate — nothing is refunded there, and a key that found no row would render as "the
/// refund has not been sent yet" about a refund nobody owes.
#[test]
fn only_the_branch_that_refunds_names_a_movement_to_read() {
    let upheld = resolved_payload(true);
    let key = upheld["movement_key"]
        .as_str()
        .expect("an upheld resolution names its refund's movement");
    assert_eq!(
        key,
        ever_now_plugin_auction::engine::resolution_refund_money(&pending_release()).movement_key(),
        "the key is composed beside the command, never re-derived by a consumer"
    );
    assert!(
        key.starts_with("money.refund_committed|"),
        "it is the refund's entry kind: {key}"
    );

    let dismissed = resolved_payload(false);
    assert!(
        dismissed.get("movement_key").is_none(),
        "a dismissed refusal books no refund, so it points at no movement: {dismissed}"
    );
}

/// **The control for the key composition**: it must match the refund command actually issued, so
/// the fan-out's lookup finds the row the host writes rather than silently finding none — which
/// reads exactly like "nothing has happened yet".
#[test]
fn the_resolution_refund_key_matches_the_command_it_describes() {
    let pending = pending_release();
    let effects = ever_now_plugin_auction::engine::decide_resolution(&pending, true);
    let issued = effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            Effect::Money(MoneyCommand::Refund {
                capture_id,
                idempotency_key,
                ..
            }) => Some((capture_id.clone(), idempotency_key.clone())),
            _ => None,
        })
        .expect("an upheld resolution refunds");
    assert_eq!(issued.0, pending.capture_ref);
    let expected = ever_now_plugin_auction::engine::DisplacedMoney::refund(&issued.0, &issued.1)
        .movement_key();
    assert_eq!(
        resolved_payload(true)["movement_key"],
        expected,
        "the published key is the one the issued command will be dispatched under"
    );
}

// ── The rule two browsers now apply, pinned to the one the ledger applies ────────────────────
//
// Two purchase surfaces state the total BEFORE the request that computes it: the dashboard's
// rank-claim form and this lane's bid form. Both compute it in the browser, from the rate the
// server sends as basis points — `apps/web/src/money-input.ts::buyerFeeMinor`, mirrored by hand
// into `apps/web/src/live/market.js`, which has no module system and a gzipped budget.
//
// That is three implementations of D72 §2.6 in two languages. This test is the anchor: it runs
// the CLIENT's integer algorithm against `AuctionPolicy::charged_for`, which is what the engine
// charges and what `map_settle` cross-checks the capture against. `money-input.test.ts` runs the
// same amounts against the two TypeScript copies. If the ruling's rounding ever moves, one of the
// two files goes red rather than a buyer being quoted a number that is not the one taken.

/// The browser's rule, transliterated: D115's marginal fee, quotient plus "was there a remainder
/// at all", exactly as `apps/web/src/live/market.js::feeOf` computes it.
///
/// Deliberately NOT `(n + 9_999) / 10_000` or anything else more idiomatic — the point is to run
/// what the client runs, character for character in meaning, so a divergence in the client shows
/// up here as a failure rather than as a passing test of a different algorithm.
fn client_fee(minor: i64, basis: i64, starter: i64, pro: i64, threshold: i64) -> i64 {
    let room = (threshold - basis).max(0);
    let low = room.min(minor);
    let n = low * starter + (minor - low) * pro;
    n / 10_000 + i64::from(n % 10_000 > 0)
}

#[test]
fn the_clients_integer_fee_rule_matches_charged_for() {
    let policy = AuctionPolicy::defaults();
    // D115's buyer schedule, restated here as literals so that a bug in what the server sends
    // cannot make this test agree with itself: 5% to $1,000 a month, 3% above.
    let (starter, pro, threshold) = (500, 300, 100_000);

    // The boundaries, not a sweep: a whole number of cents (2,000 → 100), the fractional-cent
    // case the round-up exists for (4,999 → 249.95 ⇒ 250), D55's minimum sale, a 1¢ amount where
    // the round-up is a 100% surcharge, a price that straddles the threshold, and the two figures
    // the audit measured live — each at a new buyer, one close to the threshold, and one past it.
    for basis in [0, 95_000, 120_000] {
        for amount in [
            1, 100, 500, 800, 2_000, 4_000, 4_001, 4_999, 6_500, 7_000, 7_560, 10_000, 1_234_567,
        ] {
            let server = policy
                .charged_at(usd(amount), basis)
                .expect("charged_at")
                .minor();
            let client = amount + client_fee(amount, basis, starter, pro, threshold);
            assert_eq!(
                server, client,
                "the browser would quote {client} for a {amount} bid at {basis} this month and                  the ledger would take {server}"
            );
        }
    }
    // `charged_for` is the new buyer's figure every surface shows before it knows who is buying.
    assert_eq!(
        policy
            .charged_for(usd(10_000))
            .expect("charged_for")
            .minor(),
        10_500
    );
}

/// The control: the client rule is capable of disagreeing, so the test above is not vacuous.
///
/// A test that only ever compares two expressions which happen to be equal for every input proves
/// nothing about either. Run the same algorithm at a DIFFERENT rate and it must part company with
/// the policy's — otherwise the assertion above would pass against a `client_fee` that ignored its
/// arguments entirely.
#[test]
fn the_client_rule_is_rate_sensitive_which_is_what_makes_the_pin_meaningful() {
    let policy = AuctionPolicy::defaults();
    let at_five = policy.charged_for(usd(2_000)).expect("charged_for").minor();
    assert_eq!(at_five, 2_000 + client_fee(2_000, 0, 500, 300, 100_000));
    assert_ne!(
        at_five,
        2_000 + client_fee(2_000, 0, 750, 300, 100_000),
        "a rate the client read wrongly must produce a different number, or nothing here is pinned"
    );
}

/// Every sold block gets a clock on its own END, on both money lanes.
///
/// # The instant nothing was watching
///
/// `escrow.release` and `payout.transfer` are both due at `slot.end + release_window(block)` — the
/// moment the buyer's refusal window CLOSES. Nothing was scheduled for the moment it OPENS, so the
/// right D79 gives the buyer was disclosed once at checkout and then never again until it had
/// already converted, silently, into a release of the seller's money.
///
/// Asserted on BOTH lanes because the right exists on both (D92): escrow decides whether the
/// seller is paid before or after the buyer answers, never whether the buyer may answer.
#[test]
fn a_sold_block_schedules_its_own_ending_on_either_lane() {
    let ended_at = |effects: &ever_now_plugin_api::Effects| -> Option<OffsetDateTime> {
        effects.as_slice().iter().find_map(|effect| match effect {
            Effect::Job(job) if job.kind == ever_now_plugin_auction::engine::ENDED_JOB => {
                job.run_at
            }
            _ => None,
        })
    };

    // The ordinary lane: settled at the sale.
    let plain = decide_buy_now(
        &idle_maria(),
        &bid("ben", 6_000, "k-end-plain"),
        t0(),
        &AuctionPolicy::defaults(),
    )
    .unwrap();
    let BidOutcome::Won { slot, .. } = &plain.outcome else {
        panic!("expected a win");
    };
    assert_eq!(
        ended_at(&plain.effects),
        Some(slot.end),
        "an ordinary sale must announce its own end, at the end"
    );

    // The escrow lane: settled at the gate.
    let mut escrowed = idle_maria();
    escrowed.escrow = true;
    let held = decide_buy_now(
        &escrowed,
        &bid("ben", 6_000, "k-end-escrow"),
        t0(),
        &AuctionPolicy::defaults(),
    )
    .unwrap();
    let BidOutcome::Won { slot, .. } = &held.outcome else {
        panic!("expected a win");
    };
    assert_eq!(
        ended_at(&held.effects),
        Some(slot.end),
        "an escrowed sale must announce its own end too — the buyer's right exists on both lanes"
    );

    // 🔑 And it is NOT the same instant as the release job, which is the whole point. A clock set
    // for the window's close cannot tell anybody it has opened.
    let release_at = held
        .effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            Effect::Job(job) if job.kind == ever_now_plugin_auction::engine::RELEASE_JOB => {
                job.run_at
            }
            _ => None,
        });
    assert!(
        release_at.is_some(),
        "the control: the release job must exist, or the comparison below is against nothing"
    );
    assert_ne!(
        ended_at(&held.effects),
        release_at,
        "the end and the window's close are different instants and need different clocks"
    );
}
