// SPDX-License-Identifier: Apache-2.0
//! Orchestration: lock, decide, persist — inside the caller's transaction.
//!
//! The composition root (the API, the worker) calls these, then hands the returned effects to
//! `ever-now-plugin-host`'s applier **in the same transaction**. The split keeps the boundary real:
//! this plugin decides and records its own state; only the host moves money.

use ever_now_core::{
    EverNowError, Money, ReplayConflict, RequestFingerprint, Result, check_replay, key_label,
};
use ever_now_plugin_api::Effects;
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive as _;
use serde_json::json;
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

use crate::engine::{
    self, AuctionPolicy, BidOutcome, BidRequest, CloseOutcome, IdleListing, Lane, OpenAuction,
    SoftClose, Standing,
};
use crate::fixed::{Offer, PricedOffer};
use crate::operator::{self, Holder, StartRule, Window};
use crate::{floor, pool, store};

/// The version of the field set a bid's fingerprint covers.
///
/// Bump it ONLY together with a migration that decides what happens to keys fingerprinted under
/// the old set — every one of them stops replaying the moment this number moves. The version is
/// what turns that from a silent wave of "you sent something different" into a diagnosable,
/// deliberate change (`ever_now_core::idempotency`).
const BID_FINGERPRINT_VERSION: u16 = 1;

/// The canonical fingerprint of a bid: the three facts a bid *is*.
///
/// **The open round is deliberately not covered.** It is server state, not something the bidder
/// asked for: a retry that arrives after the round rolled is still the same bid, and folding the
/// round in would refuse it for a change the caller neither made nor could see. The same ruling
/// the ledger applies to the platform entity and the rail, for the same reason.
fn bid_fingerprint(seller: &str, request: &BidRequest) -> String {
    RequestFingerprint::new("auction.bid", BID_FINGERPRINT_VERSION)
        .field(seller)
        .field(&request.bidder)
        .amount(request.amount)
        .finish()
}

/// What a bid produced: the effects for the host to apply, and the response for the caller —
/// which always carries the concrete slot datetime when money is at stake (US0).
#[derive(Debug, Clone)]
pub struct Placed {
    /// Effects to apply in the same transaction. Empty on a rejection or a replay.
    pub effects: Effects,
    /// The response, exactly as it should reach the bidder — and exactly what a replay of the
    /// same idempotency key will receive again.
    pub response: serde_json::Value,
}

/// Places a bid for `seller`'s next slot — buy-now when idle (US1), ascending when a round is
/// open (US2/US4). Serialised per seller by the listing row lock (US5), and per idempotency key by
/// the key claim itself ([`take_key`]).
///
/// # Errors
/// [`EverNowError::NotFound`] if the seller lists nothing; [`EverNowError::Invalid`] if the key was
/// already spent on a different bid; [`EverNowError::Money`] on arithmetic failure;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn place_bid(
    conn: &mut PgConnection,
    seller: &str,
    request: &BidRequest,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
) -> Result<Placed> {
    let Some(listing) = store::lock_listing(conn, seller).await? else {
        return Err(EverNowError::not_found(format!(
            "seller `{seller}` lists no time"
        )));
    };

    // A replayed key returns the original response, verbatim, and applies nothing (FR-4) — but
    // only when it is a replay of THIS bid. The key alone says two calls claim one slot in a
    // namespace; the fingerprint says they are the same request. Guarding on the key alone answered
    // a stranger's bid with the first buyer's `slot_id` and amount while selling nothing and moving
    // no money.
    //
    // This is the READ half, and it is the cheap common case rather than the guarantee: `None`
    // here only means the key looked free at this instant. `take_key` settles it at the write.
    //
    // The ledger's own fingerprint is a separate, complementary guard on the same
    // failure family: it refuses to reuse a ledger entry whose MONEY differs. It cannot stand in
    // for this one — the refusal below happens before any effect exists, so the host applies
    // nothing and the ledger is never reached.
    let fingerprint = bid_fingerprint(seller, request);
    if let Some(spent) = store::claim_bid_key(conn, &request.idempotency_key).await? {
        // Refused inside the caller's transaction: the API layer drops it, so a conflicting
        // bid leaves the key, the slot table and the ledger exactly as it found them.
        check_replay(&spent.request_fingerprint, &fingerprint)
            .map_err(|conflict| conflicting_key(&request.idempotency_key, &conflict))?;
        return Ok(Placed {
            effects: Effects::none(),
            response: spent.response,
        });
    }

    // The soft close belongs to the ROUND being bid into, so it is derived inside the arm that has
    // one. Computing it from `listing.block` above this branch would let a mid-round edit change
    // how long later bids extend a close its bidders were already shown. The buy-now
    // arm has no round and does not take one — it opens the next round from the listing, which is
    // the correct source there.
    if let Some(auction) = store::open_round(conn, &listing).await? {
        // A bid into a round is judged — closed or open, inside the quiet period or not, how far
        // it moves the close — by the DATABASE's clock, read after the listing lock: the clock the
        // round's close job is claimed and decided by (spec 033). Judged by the
        // API server's own clock, a server running behind took a bid into a round that had closed
        // by the database's, and one running ahead refused a bid into a round still open.
        let now = bid_clock(conn).await?;
        // A checkout that held a window for a buy-now, and found a round open by the time it paid,
        // bids into the round instead: the round holds its own window, so this one is given back.
        operator::release(conn, Holder::Checkout(&request.idempotency_key), now).await?;
        let (auction, _) = round_terms(conn, &listing, auction, now, false).await?;
        let soft = SoftClose::for_duration(auction.block);
        place_leading(conn, request, now, policy, &auction, soft, &fingerprint).await
    } else if listing.is_fixed_price() {
        // A fixed-price listing sells its offers at the seller's price (spec 037): a bid names a
        // price of the buyer's own, so it buys nothing here. Refused like any rejection — no key
        // claimed, nothing written — and the sentence says where the purchase lives.
        operator::release(conn, Holder::Checkout(&request.idempotency_key), now).await?;
        Ok(Placed {
            effects: Effects::none(),
            response: json!({ "outcome": "rejected", "reason": FIXED_PRICE_NOT_BID }),
        })
    } else {
        place_buy_now(conn, seller, request, now, policy, &listing, &fingerprint).await
    }
}

/// Why a bid on a fixed-price listing is refused (spec 037): the seller sets the price there.
pub const FIXED_PRICE_NOT_BID: &str = "this seller sells at a fixed price, so there is nothing to bid on: take one of their offers \
     instead";

/// Why a purchase on an auction listing is refused (spec 037 OP-037-4): offers are fixed-price only.
pub const AUCTION_NOT_PURCHASE: &str =
    "this seller sells by auction, so there are no offers to take: place a bid instead";

/// The open-round arm of [`place_bid`]: displace the leader, or be refused (US2/US4).
///
/// The seller is taken off the round rather than passed in: `store::open_round` selects by the
/// locked listing's seller, so `auction.seller` IS that seller, and one fewer parameter is one
/// fewer pair a caller can transpose.
async fn place_leading(
    conn: &mut PgConnection,
    request: &BidRequest,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
    auction: &engine::OpenAuction,
    soft: SoftClose,
    fingerprint: &str,
) -> Result<Placed> {
    let decision = engine::decide_bid(auction, request, now, soft, policy)?;
    match decision.outcome {
        BidOutcome::Leading {
            slot,
            charged,
            scheduled_close,
            ref money_ref,
            ref displaced,
        } => {
            let response = json!({
                "outcome": "leading",
                "auction": auction.id,
                "amount_minor": request.amount.minor(),
                "currency": request.amount.currency().code(),
                // amount, buyer_fee, total_charge — all three, on every money payload. The fee
                // was derivable (charged − amount) and nowhere stated, so every consumer that
                // wanted to show it had to re-derive a ruled number for itself. Carried, not
                // recomputed: this is the difference the ledger's settle will cross-check the
                // capture against.
                "buyer_fee_minor": charged.minor() - request.amount.minor(),
                "charged_minor": charged.minor(),
                "scheduled_close": engine::wire(scheduled_close),
                "hard_cap": engine::wire(auction.hard_cap),
                "slot": slot,
            });
            // The key is taken BEFORE the round is touched. See `take_key`.
            if let KeyTaken::Replay(stored) =
                take_key(conn, &auction.seller, request, fingerprint, &response).await?
            {
                return Ok(Placed {
                    effects: Effects::none(),
                    response: stored,
                });
            }
            let leader = Standing {
                bidder: request.bidder.clone(),
                amount: request.amount,
                charged,
                money_ref: money_ref.clone(),
                placed_at: now,
            };
            store::record_leader(
                conn,
                &auction.id,
                &leader,
                scheduled_close,
                auction.leader.as_ref(),
                displaced.as_ref(),
            )
            .await?;
            Ok(Placed {
                effects: decision.effects,
                response,
            })
        }
        // A rejection claims no key and writes nothing: it is free to retry, and it must be,
        // because "below floor" can become "wins" the moment the floor resets.
        BidOutcome::Rejected { ref reason } => Ok(Placed {
            effects: Effects::none(),
            response: json!({ "outcome": "rejected", "reason": reason }),
        }),
        BidOutcome::Won { .. } => Err(EverNowError::internal(
            "decide_bid cannot produce an immediate win on an open round",
        )),
    }
}

/// The clock a bid into an open round is judged by — closed or open, inside the quiet period or
/// not, how far it moves the close: the DATABASE's, read after the caller's listing read or lock
/// (spec 033). It is the clock the round's close job is claimed and decided
/// by, so a bid, its quote and the close can never disagree about which came first. One function so
/// [`place_bid`] and the checkout's quote (`ever_now_checkout::quote`) cannot drift apart again: the
/// quote judged by the API server's clock refused, as closed, a buyer preparing a bid into a round
/// still open by the database's.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn bid_clock(conn: &mut PgConnection) -> Result<OffsetDateTime> {
    store::db_clock(conn).await
}

/// The idle-seller arm of [`place_bid`]: buy-now (US1), then the next round opens at once.
async fn place_buy_now(
    conn: &mut PgConnection,
    seller: &str,
    request: &BidRequest,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
    listing: &store::ListingRow,
    fingerprint: &str,
) -> Result<Placed> {
    // An operator-slot listing's start is its first free window (FR-039); the checkout that showed
    // the buyer a start holds that window under the bid's key, and is preferred here.
    let own = Holder::Checkout(&request.idempotency_key);
    let (idle, window) = match idle_terms(conn, listing, now, Some(own), true).await? {
        Ok(terms) => terms,
        // FR-042: no start, no sale — refused like any rejection, claiming no key.
        Err(no_start) => {
            operator::release(conn, own, now).await?;
            return Ok(Placed {
                effects: Effects::none(),
                response: json!({ "outcome": "rejected", "reason": no_start }),
            });
        }
    };
    // A listing that left operator slots since the checkout held a window sells on the queue now;
    // the held unit is given back rather than kept for a sale that will never book it.
    if window.is_none() {
        operator::release(conn, own, now).await?;
    }
    let decision = engine::decide_buy_now(&idle, request, now, policy)?;
    match decision.outcome {
        BidOutcome::Won {
            slot,
            charged,
            ref capture_ref,
            release_at,
        } => {
            // Minted here rather than by `record_sale` because the response names it and the
            // response has to be complete before the key is taken.
            let slot_id = store::new_slot_id();
            let response = json!({
                "outcome": "won",
                "slot_id": slot_id,
                "amount_minor": request.amount.minor(),
                "currency": request.amount.currency().code(),
                // amount, buyer_fee, total_charge — all three, on every money payload. The fee
                // was derivable (charged − amount) and nowhere stated, so every consumer that
                // wanted to show it had to re-derive a ruled number for itself. Carried, not
                // recomputed: this is the difference the ledger's settle will cross-check the
                // capture against.
                "buyer_fee_minor": charged.minor() - request.amount.minor(),
                "charged_minor": charged.minor(),
                "escrow": release_at.is_some(),
                "release_at": release_at.map(engine::wire),
                "slot": slot,
            });
            // The key is taken BEFORE the slot is sold. See `take_key`.
            if let KeyTaken::Replay(stored) =
                take_key(conn, seller, request, fingerprint, &response).await?
            {
                return Ok(Placed {
                    effects: Effects::none(),
                    response: stored,
                });
            }
            store::record_sale(
                conn,
                &store::Sale {
                    id: &slot_id,
                    seller,
                    round_id: None,
                    buyer: &request.bidder,
                    amount: request.amount,
                    slot,
                    pending_floor: listing.pending_floor,
                    money: store::SaleMoney {
                        charged,
                        capture_ref: capture_ref.clone(),
                        release_at,
                    },
                    trial: None,
                    pool: false,
                },
            )
            .await?;
            if let Some(window) = window {
                operator::book(conn, seller, window, &slot_id, Some(own), now).await?;
            }
            // A slot is now in play, so the auction for the NEXT slot opens at once and closes
            // when this slot ends. The floor it opens at is the post-ratchet floor
            // record_sale just wrote.
            let Some(after) = store::lock_listing(conn, seller).await? else {
                return Err(EverNowError::internal("listing vanished mid-transaction"));
            };
            let soft = SoftClose::for_duration(listing.block);
            let next =
                open_next_round(conn, &after, now, slot.end, slot.end + soft.max_extension).await?;
            let effects =
                bind_close_job(&with_slot_id(&decision.effects, &slot_id), next.as_deref());
            Ok(Placed {
                // The sale clears a pending reset (D9): the listing's terms moved.
                effects: with_listing_change(conn, seller, listing, effects).await?,
                response,
            })
        }
        // As in `place_leading`: a rejection claims no key and writes nothing.
        BidOutcome::Rejected { ref reason } => Ok(Placed {
            effects: Effects::none(),
            response: json!({ "outcome": "rejected", "reason": reason }),
        }),
        BidOutcome::Leading { .. } => Err(EverNowError::internal(
            "decide_buy_now cannot produce a leading bid",
        )),
    }
}

/// The terms a buy-now is decided on under the listing's start rule (spec 034 FR-039).
///
/// Under `queue` this is [`store::ListingRow::as_idle`], unchanged. Under `operator_slots` the
/// start is the first free window at or after the queue's earliest instant — the window `own`
/// already holds first, so a checkout is sold the start it was shown — and it reaches the engine
/// as the queue tail with no lead, so `slot_commitment` returns exactly that start. The window's
/// key comes back beside the terms, for the sale to book.
///
/// With `lock` the window rows are locked for the transaction (a sale); without, it is a read.
///
/// # Errors
/// `Ok(Err(NO_START))` when no window qualifies (FR-042); [`EverNowError::Upstream`] on storage
/// failure.
pub async fn idle_terms(
    conn: &mut PgConnection,
    listing: &store::ListingRow,
    now: OffsetDateTime,
    own: Option<Holder<'_>>,
    lock: bool,
) -> Result<std::result::Result<(IdleListing, Option<OffsetDateTime>), &'static str>> {
    let idle = listing.as_idle(now);
    if listing.start_rule == StartRule::Queue {
        return Ok(Ok((idle, None)));
    }
    let earliest = core::cmp::max(now + idle.lead_offset, idle.queue_until);
    let windows = operator::windows(conn, &listing.seller, now, lock, own).await?;
    Ok(
        match preferred_start(conn, &listing.seller, &windows, earliest, own).await? {
            None => Err(operator::NO_START),
            // `max(now, start - lead) + lead` is exactly `start` (it is at least `now + lead`), and
            // the lead stays in the engine's arithmetic rather than being zeroed out of it.
            Some((window, start)) => Ok((
                IdleListing {
                    queue_until: start - idle.lead_offset,
                    operator_start: true,
                    ..idle
                },
                Some(window),
            )),
        },
    )
}

/// An open round's terms under the listing's start rule (FR-040): under `operator_slots` its start
/// is the window it holds, or the next free window when the close ran past it. A round that finds
/// no window at all keeps the queue rule's start rather than refusing a sale whose money is bid.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn round_terms(
    conn: &mut PgConnection,
    listing: &store::ListingRow,
    auction: OpenAuction,
    now: OffsetDateTime,
    lock: bool,
) -> Result<(OpenAuction, Option<OffsetDateTime>)> {
    // The round owns its terms (spec 017 FR-027): it starts in operator windows if it opened
    // holding one, whatever the listing says now. A rule changed mid-round applies to the next.
    let id = auction.id.clone();
    let holder = Holder::Round(&id);
    if operator::live_hold(conn, &listing.seller, holder)
        .await?
        .is_none()
    {
        return Ok((auction, None));
    }
    let earliest = core::cmp::max(
        auction.scheduled_close + auction.lead_offset,
        auction.queue_until,
    );
    let windows = operator::windows(conn, &listing.seller, now, lock, Some(holder)).await?;
    Ok(
        match preferred_start(conn, &listing.seller, &windows, earliest, Some(holder)).await? {
            // With the lead kept, a bid that extends the close past the window shows
            // `close + lead` — what the close will at least commit — rather than a start the
            // extension already made impossible.
            Some((window, start)) => (
                OpenAuction {
                    queue_until: start - auction.lead_offset,
                    operator_start: true,
                    ..auction
                },
                Some(window),
            ),
            None => (auction, None),
        },
    )
}

/// The first start, preferring the window `own` already holds (the start that holder was shown).
pub(crate) async fn preferred_start(
    conn: &mut PgConnection,
    seller: &str,
    windows: &[Window],
    earliest: OffsetDateTime,
    own: Option<Holder<'_>>,
) -> Result<Option<(OffsetDateTime, OffsetDateTime)>> {
    if let Some(holder) = own
        && let Some(held) = operator::live_hold(conn, seller, holder).await?
    {
        let mine: Vec<Window> = windows
            .iter()
            .filter(|window| window.start_at == held)
            .copied()
            .collect();
        if let Some(found) = operator::first_start(&mine, earliest) {
            return Ok(Some(found));
        }
    }
    Ok(operator::first_start(windows, earliest))
}

/// Opens the next round after a sale, and returns its id. Under `operator_slots` the round holds
/// the window its start is in from open to close; with no free window in the horizon no round opens
/// (`None`) and the profile stays listed (FR-042, the D43 posture).
async fn open_next_round(
    conn: &mut PgConnection,
    after: &store::ListingRow,
    now: OffsetDateTime,
    close: OffsetDateTime,
    hard_cap: OffsetDateTime,
) -> Result<Option<String>> {
    // A fixed-price listing opens no round (spec 037 FR-005): a round still open from before the
    // switch was impossible (FR-003 refuses the switch while one is), and one closing now on a
    // listing switched since is followed by nothing.
    if after.is_fixed_price() {
        return Ok(None);
    }
    if after.start_rule == StartRule::Queue {
        return store::insert_round(conn, after, after.floor, now, close, hard_cap)
            .await
            .map(Some);
    }
    let earliest = core::cmp::max(
        close + after.lead_offset,
        core::cmp::max(after.queue_until, now),
    );
    let windows = operator::windows(conn, &after.seller, now, true, None).await?;
    let Some((window, _)) = operator::first_start(&windows, earliest) else {
        return Ok(None);
    };
    let round = store::insert_round(conn, after, after.floor, now, close, hard_cap).await?;
    // The windows are locked, so the unit just seen free is still free; a `false` here would leave
    // the round on the queue rule's start, which its close handles.
    operator::hold(conn, &after.seller, window, Holder::Round(&round), now).await?;
    Ok(Some(round))
}

/// Opens the round after a won close, unless the seller paused — a pause takes effect exactly at
/// this boundary, never mid-auction (D43, US6.2) — and returns its id for the close job to name.
async fn open_round_after_close(
    conn: &mut PgConnection,
    listing: &store::ListingRow,
    now: OffsetDateTime,
    slot_end: OffsetDateTime,
) -> Result<Option<String>> {
    if listing.paused {
        return Ok(None);
    }
    let Some(after) = store::lock_listing(conn, &listing.seller).await? else {
        return Err(EverNowError::internal("listing vanished mid-transaction"));
    };
    // The NEXT round's extension policy comes from the listing that will govern it, not from the
    // round that just closed. The closing round's soft close is frozen from its own block, and
    // reusing it here would hand the new round the old block's policy: a seller who edits one hour
    // up to nine would get a nine-hour round whose bids could only extend it by fifteen minutes
    // instead of an hour. Both halves of the freeze have to point the right way — the closing
    // round keeps its own terms, and the new round takes the current ones.
    let next_soft = SoftClose::for_duration(after.block);
    open_next_round(
        conn,
        &after,
        now,
        slot_end,
        slot_end + next_soft.max_extension,
    )
    .await
}

/// Binds the next round's `auction.close` job — the one the engine schedules at the sold slot's
/// end, before the round it closes exists — to the round [`open_next_round`] opened, and drops it
/// when none opened (a pause, or no free operator window): there is nothing for it to close.
///
/// # Why every close job names its round (spec 033)
///
/// A close job that named only the seller closed "whatever round is open", so one left over from a
/// round that had already closed — every soft-close extension leaves one, at the close it moved
/// from — found the NEXT round open and not due, and was put back to that round's close; and then
/// to the one after. They piled up for as long as the seller sold. A job that names its round is
/// [`Timing::Never`] the moment that round is no longer the open one, so the leftovers of a round
/// complete at its close. The extension jobs always carried the round (`engine::decide_bid`).
fn bind_close_job(effects: &Effects, round: Option<&str>) -> Effects {
    effects
        .as_slice()
        .iter()
        .cloned()
        .filter_map(|effect| match effect {
            ever_now_plugin_api::Effect::Job(mut job)
                if job.kind == engine::CLOSE_JOB && job.payload.get("auction").is_none() =>
            {
                let round = round?;
                job.payload["auction"] = serde_json::Value::String(round.to_owned());
                Some(ever_now_plugin_api::Effect::Job(job))
            }
            other => Some(other),
        })
        .collect()
}

/// Whether this caller holds the bid's idempotency key, or lost the race for it.
#[derive(Debug)]
pub(crate) enum KeyTaken {
    /// The key is this caller's; the writes it decided on may proceed.
    Ours,
    /// Another transaction committed the identical bid under this key first, and its stored answer
    /// is the answer this caller is owed.
    Replay(serde_json::Value),
}

/// Takes the key for `response`, or resolves the race that already took it.
///
/// **This is the write-path half of the replay guard, and it is the half that is correct rather
/// than lucky.** The read in [`place_bid`] answers the ordinary retry, but nothing serialises
/// between its `SELECT` and this `INSERT` unless the two bids happen to name the same seller —
/// `store::lock_listing` is per-seller, so two bids under one key naming DIFFERENT sellers take
/// different locks, never meet, and both find the key free. The insert is where they finally
/// meet, so the decision belongs here.
///
/// It is called **before** the bid's own writes, deliberately. A caller that loses therefore has
/// nothing to undo: it can be handed the winner's stored response, or refused, while its
/// transaction still holds nothing but read locks. Claiming the key after the writes would leave a
/// loser holding a sold slot it must then be trusted to roll back.
///
/// # Errors
/// [`EverNowError::Invalid`] when the key is spent on a different bid; [`EverNowError::Internal`] if the
/// winning row vanished (nothing deletes from `bid_claim`, so it cannot); [`EverNowError::Upstream`]
/// on storage failure.
async fn take_key(
    conn: &mut PgConnection,
    seller: &str,
    request: &BidRequest,
    fingerprint: &str,
    response: &serde_json::Value,
) -> Result<KeyTaken> {
    take_key_as(
        conn,
        seller,
        &request.idempotency_key,
        fingerprint,
        response,
        conflicting_key,
    )
    .await
}

/// [`take_key`] for any request kept in `p_auction.bid_claim` — a bid or a fixed-price purchase,
/// which share the table and are told apart by their fingerprints' domains — refusing a mismatch
/// with `refuse`.
pub(crate) async fn take_key_as(
    conn: &mut PgConnection,
    seller: &str,
    idempotency_key: &str,
    fingerprint: &str,
    response: &serde_json::Value,
    refuse: fn(&str, &ReplayConflict) -> EverNowError,
) -> Result<KeyTaken> {
    if store::record_bid_response(conn, idempotency_key, seller, fingerprint, response).await? {
        return Ok(KeyTaken::Ours);
    }

    // `ON CONFLICT DO NOTHING` waits on the conflicting transaction, so "not inserted" means the
    // winner has committed and this statement's fresh snapshot can see the row it wrote.
    let Some(spent) = store::claim_bid_key(conn, idempotency_key).await? else {
        return Err(EverNowError::internal(
            "the bid key was taken by another transaction and is already gone — nothing deletes \
             from p_auction.bid_claim, so this means the table's contract has changed",
        ));
    };
    check_replay(&spent.request_fingerprint, fingerprint)
        .map_err(|conflict| refuse(idempotency_key, &conflict))?;
    Ok(KeyTaken::Replay(spent.response))
}

/// The refusal for a key already spent on a different bid — raised from both the read path and the
/// write path, so a caller cannot tell which one caught them and does not need to.
///
/// **The key is identified by a hash, never echoed.** It is caller-chosen opaque data, and this
/// string is returned to clients by `crates/api/src/market.rs` and written to every log sink
/// behind it; the caller already knows what they sent, so reflecting it buys nothing and costs a
/// disclosure (`ever_now_core::key_label`).
fn conflicting_key(idempotency_key: &str, conflict: &ReplayConflict) -> EverNowError {
    EverNowError::invalid(format!(
        "idempotency key `{}` was already spent on a different bid: {conflict}. Refusing to \
         answer this bid with that one's response: no slot was sold and no money moved for this \
         request. A different bid needs a different key.",
        key_label(idempotency_key)
    ))
}

/// Closes the seller's open round if it is due (US3). Called by the worker's `auction.close` job
/// and safe to call at any time: already-closed is [`Timing::Never`], and not-due is
/// [`Timing::Later`] at the scheduled close, judged by the database's clock alone (see
/// [`Timing`]).
///
/// `round` is the round the job was scheduled for (spec 033): when that round
/// is no longer the open one it has closed, and the job is [`Timing::Never`] — never put back to
/// the close of whichever round opened after it. A job queued before close jobs named their round
/// passes `None` and closes the open round when it is due; not due, it completes, because the
/// round's own job or the extension that moved its close is still queued for that instant.
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic failure; [`EverNowError::Upstream`] on storage failure.
pub async fn close_due(
    conn: &mut PgConnection,
    seller: &str,
    round: Option<&str>,
) -> Result<Timing> {
    let Some(listing) = store::lock_listing(conn, seller).await? else {
        return Ok(Timing::Never);
    };
    let Some(auction) = store::open_round(conn, &listing).await? else {
        return Ok(Timing::Never);
    };
    if round.is_some_and(|round| round != auction.id) {
        return Ok(Timing::Never);
    }
    let now = store::db_clock(conn).await?;

    // From the ROUND, never from the listing — even though the listing is right there. The lane
    // decides whether the winner's money was HELD or CAPTURED,
    // and that was decided when the bids were taken. A seller who edits across the eight-hour
    // threshold mid-round would otherwise have the close settle a capture that never happened
    // against a reference that is a hold, and the winner would still owe the charge afterwards.
    // There is deliberately no `soft` here. The closing round's soft close could have exactly one
    // consumer — the hard cap of the round opened after it — and using it there would make the new
    // round inherit the closed round's extension policy. Its cap is derived from the new listing at
    // the point it is opened, so nothing on this path needs the closing round's.
    let lane = Lane::for_duration(auction.block);
    let close_key = format!("close:{}", auction.id);
    // The round's start under an operator-slot listing: its held window, or the next free one when
    // the soft close ran past it (FR-040) — computed BEFORE the engine, so its effects agree.
    let round_id = auction.id.clone();
    let (auction, window) = round_terms(conn, &listing, auction, now, true).await?;
    let decision = engine::decide_close(&auction, now, lane, &close_key)?;

    match decision.outcome {
        CloseOutcome::NotDue { scheduled_close } => Ok(if round.is_some() {
            Timing::Later(scheduled_close)
        } else {
            Timing::Never
        }),
        CloseOutcome::Lapsed => {
            store::close_round(conn, &auction.id, false, now).await?;
            // A lapsed round releases the window it displayed (FR-040).
            operator::release(conn, Holder::Round(&round_id), now).await?;
            // No committed bid stood, so a pending reset lands now (D9) — unless it is under the
            // minimum sale (D55), which `apply_pending_floor` refuses and logs.
            store::apply_pending_floor(conn, seller, floor::minimum_sale()).await?;
            Ok(Timing::Due(Placed {
                // A reset that landed (or was refused and spent) moved the listing's terms.
                effects: with_listing_change(conn, seller, &listing, decision.effects).await?,
                response: json!({ "outcome": "lapsed", "auction": auction.id }),
            }))
        }
        CloseOutcome::Settled {
            ref winner,
            winning_bid,
            charged,
            slot,
            ref capture_ref,
            release_at,
        } => {
            store::close_round(conn, &auction.id, true, now).await?;
            let slot_id = store::new_slot_id();
            store::record_sale(
                conn,
                &store::Sale {
                    id: &slot_id,
                    seller,
                    round_id: Some(&auction.id),
                    buyer: winner,
                    amount: winning_bid,
                    slot,
                    pending_floor: listing.pending_floor,
                    money: store::SaleMoney {
                        charged,
                        capture_ref: capture_ref.clone(),
                        release_at,
                    },
                    trial: None,
                    pool: false,
                },
            )
            .await?;
            match window {
                Some(window) => {
                    operator::book(
                        conn,
                        seller,
                        window,
                        &slot_id,
                        Some(Holder::Round(&round_id)),
                        now,
                    )
                    .await?;
                }
                None => {
                    operator::release(conn, Holder::Round(&round_id), now).await?;
                }
            }
            // The next round opens unless the seller paused — a pause takes effect exactly at
            // this boundary, never mid-auction (D43, US6.2).
            let next = open_round_after_close(conn, &listing, now, slot.end).await?;
            let effects =
                bind_close_job(&with_slot_id(&decision.effects, &slot_id), next.as_deref());
            Ok(Timing::Due(Placed {
                // The D9 ratchet: the floor rose to the winning bid, and a pending reset was spent.
                effects: with_listing_change(conn, seller, &listing, effects).await?,
                response: json!({
                    "outcome": "settled",
                    "auction": auction.id,
                    "winner": winner,
                    "slot_id": slot_id,
                    "winning_bid_minor": winning_bid.minor(),
                    "currency": winning_bid.currency().code(),
                    "escrow": release_at.is_some(),
                    "release_at": release_at.map(engine::wire),
                    "slot": slot,
                }),
            }))
        }
    }
}

/// `effects` with `listing.updated` added when this transaction changed the listing's terms since
/// `before` was locked (spec 033 FR-015) — the ratchet at a sale (D9), a pending reset landing at a
/// lapse — and untouched when nothing a buyer is offered moved.
async fn with_listing_change(
    conn: &mut PgConnection,
    seller: &str,
    before: &store::ListingRow,
    effects: Effects,
) -> Result<Effects> {
    Ok(
        match crate::listing::changed(conn, seller, Some(before), crate::listing::Source::Engine)
            .await?
        {
            Some(event) => effects.event(event),
            None => effects,
        },
    )
}

// ── fixed-price purchases (spec 037) ─────────────────────────────────────────────────────

/// The version of the field set a purchase's fingerprint covers. Bump only with a migration that
/// decides what happens to keys fingerprinted under the old set (see [`BID_FINGERPRINT_VERSION`]).
const PURCHASE_FINGERPRINT_VERSION: u16 = 1;

/// The canonical fingerprint of a purchase: the seller, the buyer and the offer — what the buyer
/// ASKED for (FR-015). The price is not in it: the seller sets the price, and on the checkout lane
/// it is frozen in the quote, so a retry after a discount edit is still the same purchase. A
/// different domain from [`bid_fingerprint`]'s, so a key spent on a bid can never replay as a
/// purchase or the other way round, though both live in `p_auction.bid_claim`.
fn purchase_fingerprint(seller: &str, buyer: &str, offer: Offer) -> String {
    RequestFingerprint::new("auction.purchase", PURCHASE_FINGERPRINT_VERSION)
        .field(seller)
        .field(buyer)
        .field(&offer.token())
        .finish()
}

/// The refusal for a purchase key already spent on a different request (FR-015) — the API answers
/// it `409 idempotency_mismatch`. The key is named by a hash, never echoed (`key_label`).
fn conflicting_purchase(idempotency_key: &str, conflict: &ReplayConflict) -> EverNowError {
    EverNowError::invalid(format!(
        "idempotency_mismatch: idempotency key `{}` was already spent on a different request: \
         {conflict}. Nothing was bought and no money moved for this one. A different purchase \
         needs a different key.",
        key_label(idempotency_key)
    ))
}

/// What a checkout quoted and froze for a purchase (FR-010): the priced offer and the buyer fee,
/// charged exactly — whatever the seller has edited since the checkout was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrozenQuote {
    /// The offer as priced at quote time.
    pub offer: PricedOffer,
    /// The buyer fee quoted from the buyer's month at quote time (D115).
    pub buyer_fee: Money,
    /// Whether the buyer was sold a block or hours that expire (spec 039): what they were shown is
    /// what they get, whatever the seller has chosen since.
    pub settlement: pool::Settlement,
}

/// A purchase of one offer of a fixed-price listing (spec 037 FR-011, FR-012).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Purchase {
    /// Who buys: always an account (the checkout's minted one, or the signed-in caller's).
    pub buyer: String,
    /// Which offer.
    pub offer: Offer,
    /// The caller's idempotency key (FR-015).
    pub idempotency_key: String,
    /// The payment the buyer's own checkout placed, adopted rather than charged twice; `None` on
    /// the direct lane, which charges the saved instrument.
    pub rail_hold: Option<String>,
    /// The checkout's frozen quote; `None` on the direct lane, priced from the listing now.
    pub frozen: Option<FrozenQuote>,
}

/// What the composition root knows of a seller and this plugin does not: it reads no profile table and
/// no account (D70).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SellerFacts<'a> {
    /// How many sales the seller takes side by side (FR-017).
    pub concurrency: i32,
    /// The workspace that owns the account, which is the one that reports its used hours (spec 039).
    pub workspace: Option<&'a str>,
}

/// Where a purchase would start: the lane, the instant, and the operator window it books.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PurchaseStart {
    /// The lane it takes (FR-016).
    pub lane: i16,
    /// When the bought time starts (D36).
    pub start: OffsetDateTime,
    /// The operator window the start is in, under `start_rule = operator_slots` (FR-039).
    pub window: Option<OffsetDateTime>,
}

/// The start a purchase of `length` gets on a fixed-price listing (FR-016): the earliest of the
/// listing's `concurrency` lanes, `max(now, lane tail) + lead` — and under `operator_slots` the
/// first instant at or after that with free window capacity, preferring the window `own` already
/// holds (the start a checkout showed). With `lock` the lane and window rows are locked for the
/// transaction (a sale); without, it is a read (a quote, the market read).
///
/// # Errors
/// `Ok(Err(NO_START))` when no window qualifies (FR-042); [`EverNowError::Upstream`] on storage.
pub async fn purchase_start(
    conn: &mut PgConnection,
    listing: &store::ListingRow,
    now: OffsetDateTime,
    concurrency: i32,
    own: Option<Holder<'_>>,
    lock: bool,
) -> Result<std::result::Result<PurchaseStart, &'static str>> {
    let tails = store::lane_tails(conn, listing, lock).await?;
    let (lane, tail) = crate::fixed::earliest_lane(&tails, concurrency, now);
    if listing.start_rule == StartRule::Queue {
        return Ok(Ok(PurchaseStart {
            lane,
            start: tail + listing.lead_offset,
            window: None,
        }));
    }
    // The same earliest instant a buy-now on this rule is decided from (`idle_terms`), on the lane.
    let earliest = core::cmp::max(now + listing.lead_offset, tail);
    let windows = operator::windows(conn, &listing.seller, now, lock, own).await?;
    Ok(
        match preferred_start(conn, &listing.seller, &windows, earliest, own).await? {
            None => Err(operator::NO_START),
            Some((window, start)) => Ok(PurchaseStart {
                lane,
                start,
                window: Some(window),
            }),
        },
    )
}

/// The next start a listing's public facts state (spec 042 FR-003).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatedStart {
    /// The start a buyer is committed to now, or `None` when no operator window is free (FR-042).
    pub start: Option<OffsetDateTime>,
    /// The listing's lead, when nothing is ahead of the next buyer and the start is that long after
    /// whatever moment it is read. Such a start moves with the clock, so it is stated as a wait.
    pub within: Option<time::Duration>,
}

/// The start the market read commits to for `listing` now, read from the functions it reads it
/// from: the earliest lane of a fixed price, and [`crate::matching::next_starts`] for an auction.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn stated_start(
    conn: &mut PgConnection,
    listing: &store::ListingRow,
    now: OffsetDateTime,
    concurrency: i32,
) -> Result<StatedStart> {
    let start = if listing.is_fixed_price() {
        purchase_start(conn, listing, now, concurrency, None, false)
            .await?
            .ok()
            .map(|start| start.start)
    } else {
        let seller = std::slice::from_ref(&listing.seller);
        crate::matching::next_starts(conn, seller, now)
            .await?
            .get(&listing.seller)
            .and_then(|next| next.start)
    };
    let moves_with_the_clock = start == Some(now + listing.lead_offset);
    Ok(StatedStart {
        start,
        within: moves_with_the_clock.then_some(listing.lead_offset),
    })
}

/// Prices `offer` on `listing` as it stands, or says why it cannot be bought.
///
/// # Errors
/// `Ok(Err(reason))` for a refusal a buyer reads; [`EverNowError::Money`] on arithmetic overflow.
pub fn priced_offer(
    listing: &store::ListingRow,
    offer: Offer,
) -> Result<std::result::Result<PricedOffer, String>> {
    if !listing.is_fixed_price() {
        return Ok(Err(AUCTION_NOT_PURCHASE.to_owned()));
    }
    if listing.paused {
        return Ok(Err("the seller is not selling right now".to_owned()));
    }
    let Some(list_price) = listing.pricing.list_price else {
        return Ok(Err(AUCTION_NOT_PURCHASE.to_owned()));
    };
    Ok(
        crate::fixed::price_offer(list_price, listing.block, &listing.pricing.offers, offer)?
            .ok_or_else(|| format!("this seller has no `{}` offer", offer.token())),
    )
}

/// Takes one offer of `seller`'s fixed-price listing (spec 037 FR-011–FR-016).
///
/// Serialised per seller by the listing row lock, like every sale: two buyers racing for the last
/// free lane decide one after the other and get different starts, so no lane ever holds two
/// overlapping sales (FR-015, US3.3). `facts` are read by the composition root and handed in.
///
/// On a listing paid out as its hours are used, the sale's pool is written in this same transaction
/// (spec 039 FR-003). A seller who has left the workspace that would report those hours sells none of
/// them: the money could never be paid out as the listing says.
///
/// A replay of the same key with the same body returns the stored answer and moves nothing; the
/// same key with a different body is refused (`idempotency_mismatch`). A refusal claims no key.
///
/// # Errors
/// [`EverNowError::NotFound`] if the seller lists nothing; [`EverNowError::Invalid`] for a key spent on a
/// different request; [`EverNowError::Money`] on arithmetic failure; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn place_purchase(
    conn: &mut PgConnection,
    seller: &str,
    purchase: &Purchase,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
    facts: SellerFacts<'_>,
) -> Result<Placed> {
    let Some(listing) = store::lock_listing(conn, seller).await? else {
        return Err(EverNowError::not_found(format!(
            "seller `{seller}` lists no time"
        )));
    };
    let fingerprint = purchase_fingerprint(seller, &purchase.buyer, purchase.offer);
    if let Some(spent) = store::claim_bid_key(conn, &purchase.idempotency_key).await? {
        check_replay(&spent.request_fingerprint, &fingerprint)
            .map_err(|conflict| conflicting_purchase(&purchase.idempotency_key, &conflict))?;
        return Ok(Placed {
            effects: Effects::none(),
            response: spent.response,
        });
    }
    let own = Holder::Checkout(&purchase.idempotency_key);
    let reject = |reason: String| Placed {
        effects: Effects::none(),
        response: json!({ "outcome": "rejected", "reason": reason }),
    };

    // The price: the checkout's frozen quote when there is one (FR-010) — the mode, the pause and
    // the start are still today's, because those are not terms a quote can promise past.
    let offer = match (purchase.frozen, priced_offer(&listing, purchase.offer)?) {
        (_, Err(reason)) if !listing.is_fixed_price() || listing.paused => {
            operator::release(conn, own, now).await?;
            return Ok(reject(reason));
        }
        (Some(frozen), _) if frozen.offer.offer == purchase.offer => frozen.offer,
        (Some(_), _) => {
            return Err(EverNowError::internal(
                "a frozen quote names a different offer from the purchase it was frozen for",
            ));
        }
        (None, Ok(priced)) => priced,
        (None, Err(reason)) => {
            operator::release(conn, own, now).await?;
            return Ok(reject(reason));
        }
    };
    let settlement = purchase
        .frozen
        .map_or(listing.settlement, |frozen| frozen.settlement);
    let pool = match sold_pool(settlement, facts.workspace) {
        Ok(pool) => pool,
        Err(reason) => {
            operator::release(conn, own, now).await?;
            return Ok(reject(reason.to_owned()));
        }
    };
    let found = purchase_start(conn, &listing, now, facts.concurrency, Some(own), true).await?;
    let start = match found {
        Ok(start) => start,
        Err(no_start) => {
            operator::release(conn, own, now).await?;
            return Ok(reject(no_start.to_owned()));
        }
    };
    if start.window.is_none() {
        operator::release(conn, own, now).await?;
    }
    let terms = engine::PurchaseTerms {
        seller: seller.to_owned(),
        paused: listing.paused,
        // A quote frozen for a pool stays one, even if the listing has gone to "paid after work" since.
        escrow: listing.escrow && pool.is_none(),
        start: start.start,
        operator_start: start.window.is_some(),
        billing_mode: listing.pricing.billing_mode,
        pool: pool.as_ref().map(|(terms, _)| terms.clone()),
    };
    let request = engine::PurchaseRequest {
        buyer: purchase.buyer.clone(),
        offer,
        idempotency_key: purchase.idempotency_key.clone(),
        rail_hold: purchase.rail_hold.clone(),
        buyer_fee: purchase.frozen.map(|frozen| frozen.buyer_fee),
    };
    let decision = engine::decide_purchase(&terms, &request, policy)?;
    if let BidOutcome::Rejected { reason } = decision.outcome {
        operator::release(conn, own, now).await?;
        return Ok(reject(reason));
    }
    let sold = Sold {
        seller,
        purchase,
        offer,
        start,
        billing_mode: listing.pricing.billing_mode,
        pool,
        fingerprint: &fingerprint,
    };
    book_purchase(conn, &sold, decision, now).await
}

/// The pool a sale becomes and the workspace that reports its hours, `None` for a block, or why it
/// cannot be sold.
///
/// # Errors
/// The sentence the buyer reads.
pub fn sold_pool(
    settlement: pool::Settlement,
    workspace: Option<&str>,
) -> std::result::Result<Option<(pool::Terms, &str)>, &'static str> {
    let pool::Settlement::Pool { validity_days } = settlement else {
        return Ok(None);
    };
    let workspace = workspace.ok_or(
        "this seller's hours are paid out as they are used, and nobody reports them any more",
    )?;
    let terms = pool::Terms {
        id: ulid::Ulid::new().to_string(),
        validity_days,
    };
    Ok(Some((terms, workspace)))
}

/// A purchase the engine sold, on its way to the books.
struct Sold<'a> {
    seller: &'a str,
    purchase: &'a Purchase,
    offer: PricedOffer,
    start: PurchaseStart,
    billing_mode: Option<crate::fixed::BillingMode>,
    pool: Option<(pool::Terms, &'a str)>,
    fingerprint: &'a str,
}

/// The won arm of [`place_purchase`]: take the key BEFORE anything is written (see [`take_key`]),
/// then the slot, the lane and the window.
async fn book_purchase(
    conn: &mut PgConnection,
    sold: &Sold<'_>,
    decision: engine::Decision,
    now: OffsetDateTime,
) -> Result<Placed> {
    let BidOutcome::Won {
        slot,
        charged,
        ref capture_ref,
        release_at,
    } = decision.outcome
    else {
        return Err(EverNowError::internal(
            "decide_purchase sells or refuses; it cannot produce a leading bid",
        ));
    };
    let slot_id = store::new_slot_id();
    let response = purchase_response(&slot_id, sold, charged, release_at, slot);
    if let KeyTaken::Replay(stored) = take_key_as(
        conn,
        sold.seller,
        &sold.purchase.idempotency_key,
        sold.fingerprint,
        &response,
        conflicting_purchase,
    )
    .await?
    {
        return Ok(Placed {
            effects: Effects::none(),
            response: stored,
        });
    }
    store::record_purchase(
        conn,
        &store::Sale {
            id: &slot_id,
            seller: sold.seller,
            round_id: None,
            buyer: &sold.purchase.buyer,
            amount: sold.offer.price,
            slot,
            pending_floor: None,
            money: store::SaleMoney {
                charged,
                capture_ref: capture_ref.clone(),
                release_at,
            },
            trial: None,
            pool: sold.pool.is_some(),
        },
        sold.start.lane,
    )
    .await?;
    let mut effects = with_slot_id(&decision.effects, &slot_id);
    if let Some((terms, workspace_id)) = &sold.pool {
        pool::create(
            conn,
            &pool::NewPool {
                id: &terms.id,
                slot_id: &slot_id,
                workspace_id,
                buyer: &sold.purchase.buyer,
                price: sold.offer.price,
                buyer_fee: charged.checked_sub(sold.offer.price)?,
                unit: pool::unit_of(sold.billing_mode),
                length: sold.offer.length,
                starts_at: slot.start,
                expires_at: slot.end,
                trial: false,
            },
        )
        .await?;
        effects = effects.job(pool::expire_job(sold.seller, &slot_id, slot.end));
    }
    if let Some(window) = sold.start.window {
        let own = Holder::Checkout(&sold.purchase.idempotency_key);
        operator::book(conn, sold.seller, window, &slot_id, Some(own), now).await?;
    }
    Ok(Placed { effects, response })
}

/// The answer to a purchase that sold, exactly as a replay of its key will receive it again: the
/// quote it was charged by — list price, hours or block, discount, price, buyer fee, total — the
/// start before payment (D36), and D89's line (FR-011, FR-014, FR-026), or the pool's own.
fn purchase_response(
    slot_id: &str,
    sold: &Sold<'_>,
    charged: Money,
    release_at: Option<OffsetDateTime>,
    slot: engine::SlotCommitment,
) -> serde_json::Value {
    let offer = &sold.offer;
    let mut response = json!({
        "outcome": "won",
        "slot_id": slot_id,
        "offer": offer.offer.token(),
        "hours": offer.hours,
        "block_minutes": offer.length.whole_minutes(),
        "list_price_minor": offer.list_price.minor(),
        "discount_bps": offer.discount_bps,
        "price_minor": offer.price.minor(),
        // The same three names every money payload carries (`place_bid`'s response).
        "amount_minor": offer.price.minor(),
        "buyer_fee_minor": charged.minor() - offer.price.minor(),
        "charged_minor": charged.minor(),
        "total_minor": charged.minor(),
        "currency": offer.price.currency().code(),
        "escrow": release_at.is_some(),
        "release_at": release_at.map(engine::wire),
        "starts_at": engine::wire(slot.start),
        "slot": slot,
        "lane": sold.start.lane,
        "billing_mode": sold.billing_mode.map(crate::fixed::BillingMode::token),
        "settlement": "block",
        "block_is_what_you_bought": crate::fixed::BLOCK_IS_WHAT_YOU_BOUGHT,
    });
    if let Some((terms, _)) = &sold.pool {
        response["settlement"] = json!("pool");
        response["pool_id"] = json!(terms.id);
        response["expires_at"] = json!(engine::wire(slot.end));
        response["block_is_what_you_bought"] = json!(pool::unused_hours_line(slot.end));
    }
    response
}

/// What a fixed-price listing offers, priced, with when each would start (FR-025).
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic overflow; [`EverNowError::Upstream`] on storage failure.
async fn fixed_price_market(
    conn: &mut PgConnection,
    listing: &store::ListingRow,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
    concurrency: i32,
) -> Result<serde_json::Value> {
    let minimum = floor::minimum_sale();
    let currency = listing.floor.currency();
    let list_price = listing.pricing.list_price;
    let start = purchase_start(conn, listing, now, concurrency, None, false).await?;
    let offers = match list_price {
        Some(list_price) => {
            crate::fixed::priced_offers(list_price, listing.block, &listing.pricing.offers)?
        }
        None => Vec::new(),
    };
    // A pool's slot ends on the last day its hours can be used, whichever offer was taken.
    let valid_for = listing
        .settlement
        .validity_days()
        .map(|days| Duration::days(i64::from(days)));
    let unused_hours = match (valid_for, start.as_ref()) {
        (Some(valid_for), Ok(start)) => pool::unused_hours_line(start.start + valid_for),
        (Some(_), Err(_)) => pool::UNUSED_HOURS_EXPIRE.to_owned(),
        (None, _) => crate::fixed::BLOCK_IS_WHAT_YOU_BOUGHT.to_owned(),
    };
    let mut rendered = Vec::with_capacity(offers.len());
    for offer in &offers {
        let mut value = offer.to_json(minimum);
        // What a buyer with no purchases yet this month is charged, before the button (D115).
        value["charged_at_price_minor"] = json!(policy.charged_for(offer.price)?.minor());
        value["slot"] = json!(start.as_ref().ok().map(|start| engine::SlotCommitment {
            start: start.start,
            end: start.start + valid_for.unwrap_or(offer.length),
        }));
        if listing.paused {
            value["available"] = json!(false);
            value["reason"] = json!("not selling right now");
        }
        rendered.push(value);
    }
    let billing = crate::fixed::billing_json(listing.pricing.billing_mode, valid_for.is_some());
    Ok(json!({
        "seller": listing.seller,
        "mode": if listing.paused { "paused" } else { "fixed_price" },
        "listing_mode": crate::fixed::ListingMode::FixedPrice.token(),
        "paused": listing.paused,
        "escrow": listing.escrow,
        "list_price_minor": list_price.map(Money::minor),
        "currency": currency.code(),
        "block_nanos": i64::try_from(listing.block.whole_nanoseconds()).unwrap_or(0),
        "offers": rendered,
        "buyer_fee_bps": buyer_fee_bps(policy),
        "buyer_fee": policy.buyer_fee,
        // The next start of the one-block offer, from the earliest lane (FR-016); every offer
        // carries its own slot from the same start.
        "slot": start.as_ref().ok().filter(|_| !listing.paused).map(|start| {
            let end = start.start + valid_for.unwrap_or(listing.block);
            engine::SlotCommitment { start: start.start, end }
        }),
        "lanes": concurrency.max(1),
        "billing_mode": listing.pricing.billing_mode.map(crate::fixed::BillingMode::token),
        "billing": billing,
        "settlement": listing.settlement.token(),
        "pool_validity_days": listing.settlement.validity_days(),
        "block_is_what_you_bought": unused_hours,
        "start_rule": listing.start_rule.token(),
        "starts_kind": if listing.start_rule == StartRule::Queue { "queue" } else { "operator_slot" },
        "no_start": start.err(),
    }))
}

/// The bid increment's rate in basis points — 5% is `500` (D72 §2.7's shape, D80's number).
///
/// Integer, and derived from the policy the engine actually applies rather than written out as a
/// literal beside it. A rate is not money, but it is read by a person on the page where they
/// commit money, and `Decimal::new(5, 2)` crossing JSON as a float renders as
/// `5.000000000000001%` often enough to matter. Basis points survive the trip exactly.
///
/// Saturating rather than panicking: a rate large enough to overflow an `i32` is not a rate, and a
/// public read-only surface must not 500 because somebody configured nonsense — the disclosure
/// degrades, the page still renders, and the engine's own arithmetic is unaffected.
fn increment_rate_bps(policy: &AuctionPolicy) -> i64 {
    (policy.increment_rate * Decimal::from(10_000))
        .round()
        .to_i64()
        .unwrap_or(0)
}

/// The BUYER FEE rate as basis points, for the same reasons and with the same trade-offs.
///
/// It rides both market payloads because the total a buyer will be charged has to be shown before
/// the button, not after it. The idle lane could send only `charged_at_floor_minor` — its amount
/// is fixed and read-only — but the auction lane's amount is typed, so the surface needs the RULE
/// to follow the box rather than one pre-computed answer. Both lanes carry both, so one field
/// means one thing on the wire and neither surface has to know which lane it is rendering to find
/// the rate.
///
/// Under D115 the rate depends on the buyer's month, so this is the STARTER rate — what a buyer
/// with no purchases yet this month pays, matching `charged_at_*` beside it — and `buyer_fee`
/// carries the whole schedule for a surface that knows the buyer's month (`GET /v1/my/fees`).
const fn buyer_fee_bps(policy: &AuctionPolicy) -> i64 {
    policy.buyer_fee.starter_bps
}

/// Adds an auction's standard price to its market state: per hour, and for the `block` on sale
/// (spec 049 FR-003). Sent priced, so no surface multiplies a rate. A listing that states none gets
/// no key at all, and reads exactly as it did before there was one.
fn state_standard_price(
    market: &mut serde_json::Value,
    listing: &store::ListingRow,
    block: time::Duration,
) -> Result<()> {
    let Some(hourly) = listing.pricing.list_price else {
        return Ok(());
    };
    let standard = crate::fixed::standard_block_price(&listing.pricing, block)?;
    market["list_price_minor"] = json!(hourly.minor());
    market["standard_price_minor"] = json!(standard.map(Money::minor));
    Ok(())
}

/// A seller's public market state: what any purchase surface renders, always carrying the
/// concrete datetime commitment (US0) and the disclosed hard cap (US4.2).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn market_state(
    conn: &mut PgConnection,
    seller: &str,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
) -> Result<Option<serde_json::Value>> {
    market_state_with(conn, seller, now, policy, 1).await
}

/// [`market_state`] with the seller's concurrency handed in (spec 037 FR-017): a fixed-price
/// listing's next start is the earliest of that many lanes. An auction listing ignores it — one
/// queue, one open round (D74 §2.11) — and reads exactly as [`market_state`] does.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn market_state_with(
    conn: &mut PgConnection,
    seller: &str,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
    concurrency: i32,
) -> Result<Option<serde_json::Value>> {
    // Read-only surface: no lock. The listing row is read committed, which is as fresh as any
    // page can honestly claim to be.
    let Some(listing) = store::lock_listing(conn, seller).await? else {
        return Ok(None);
    };
    let round = store::open_round(conn, &listing).await?;
    // A fixed-price listing has no round to show (FR-005) — one still open from before a switch is
    // impossible (FR-003) — and its read is its offers.
    if listing.is_fixed_price() && round.is_none() {
        return fixed_price_market(conn, &listing, now, policy, concurrency)
            .await
            .map(Some);
    }
    // Under `operator_slots` the start is the first free window (FR-039, FR-042); with none in the
    // horizon there is no slot to commit to, so the surfaces render no purchase control and say why.
    let (idle, no_start) = match idle_terms(conn, &listing, now, None, false).await? {
        Ok((idle, _)) => (idle, None),
        Err(no_start) => (listing.as_idle(now), Some(no_start)),
    };

    Ok(Some(match round {
        None => {
            let slot = no_start.is_none().then(|| {
                engine::slot_commitment(now, idle.queue_until, idle.lead_offset, idle.block)
            });
            let mut market = json!({
                "seller": seller,
                "mode": if idle.paused { "paused" } else { "buy_now" },
                // The seller's INTENTION, beside the market's state. With no round open the two
                // agree, and the field looks redundant here — it is carried anyway so every
                // surface reads one field that means one thing, rather than inferring the
                // intention from the mode on one branch and being unable to on the other.
                "paused": idle.paused,
                "escrow": idle.escrow,
                "floor_minor": idle.floor.minor(),
                "currency": idle.floor.currency().code(),
                "charged_at_floor_minor": policy.charged_for(idle.floor)?.minor(),
                "buyer_fee_bps": buyer_fee_bps(policy),
                "buyer_fee": policy.buyer_fee,
                "block_nanos": i64::try_from(idle.block.whole_nanoseconds()).unwrap_or(0),
                "slot": slot,
                // FR-042: what decides the start, and the sentence when there is none.
                "start_rule": listing.start_rule.token(),
                "starts_kind": if listing.start_rule == StartRule::Queue { "queue" } else { "operator_slot" },
                "no_start": no_start,
            });
            state_standard_price(&mut market, &listing, idle.block)?;
            market
        }
        Some(auction) => {
            let (auction, _) = round_terms(conn, &listing, auction, now, false).await?;
            let slot = engine::slot_commitment(
                auction.scheduled_close,
                auction.queue_until,
                auction.lead_offset,
                auction.block,
            );
            let minimum = match &auction.leader {
                Some(leader) => policy.minimum_to_displace(leader.amount)?,
                None => auction.floor,
            };
            let mut market = json!({
                "seller": seller,
                "mode": "auction",
                // 🛑 The branch this field exists for (D43 rule 1, review A7).
                //
                // A pause may NOT cancel a live auction with standing bids — it takes effect at
                // the next boundary, so `mode` correctly stays "auction" and the round runs to its
                // close. That was also SILENT: the seller pressed "Pause selling", the API answered
                // 204, and every surface went on saying "Live auction" with a bid form under it,
                // because nothing on the wire told "not pausing" apart from "paused, pending".
                //
                // It comes from the LISTING (`idle.paused`), not from the round: the round froze the
                // seller's terms when it opened, and this is not one of its terms — it is what
                // happens after it closes.
                "paused": idle.paused,
                "escrow": auction.escrow,
                "auction": auction.id,
                "floor_minor": auction.floor.minor(),
                "currency": auction.floor.currency().code(),
                "leader_amount_minor": auction.leader.as_ref().map(|leader| leader.amount.minor()),
                "minimum_next_bid_minor": minimum.minor(),
                // What that minimum would actually COST, and the rule for every other amount.
                //
                // The panel disclosed "a 5% buyer fee is added on top of a winning bid" and then
                // showed the buyer no number until after they had pressed Place bid — while the
                // idle lane two components away rendered "Price $20.00 · You'll be charged
                // $21.00" before the click. One product, two answers to when a buyer learns what
                // they will pay. The pre-computed figure makes the first paint right without any
                // script; the rate lets it follow the amount box as the buyer types.
                "charged_at_minimum_minor": policy.charged_for(minimum)?.minor(),
                "buyer_fee_bps": buyer_fee_bps(policy),
                "buyer_fee": policy.buyer_fee,
                // 🔑 The RULE behind that minimum, not just its current output (D80, closing spec
                // 003 open question 2).
                //
                // The panel showed "Minimum next bid $37.37" as a bare number, so a bidder could
                // not work out what the step after theirs would be — and a ladder whose next rung
                // is unknowable is exactly the opacity an ascending auction must not have. The two
                // fields are the policy the engine actually applies in `minimum_to_displace`, sent
                // rather than restated in the client, because D80 is configuration and a ruling
                // copied into a page is a ruling that will one day be two numbers.
                //
                // The rate travels as BASIS POINTS, an integer, for the reason money does: 0.05 is
                // not representable in binary floating point, and a rate that arrives as
                // 0.05000000000000000277 renders as "5.000000000000001%" on the one surface where
                // a buyer is deciding what to commit. 500 bps ÷ 100 is 5%, in integer arithmetic,
                // on both sides of the wire.
                "increment_rate_bps": increment_rate_bps(policy),
                "increment_floor_minor": policy.increment_floor_minor,
                "scheduled_close": engine::wire(auction.scheduled_close),
                "hard_cap": engine::wire(auction.hard_cap),
                "slot": slot,
                "start_rule": listing.start_rule.token(),
                "starts_kind": if auction.operator_start { "operator_slot" } else { "auction_slot" },
            });
            // The ROUND's block, which is what the bids are for.
            state_standard_price(&mut market, &listing, auction.block)?;
            market
        }
    }))
}

/// Stamps the sold slot's id on the sale event (spec 033 FR-005).
///
/// The engine decides before the slot row exists, and the id is minted after it has decided
/// ([`store::new_slot_id`], for the reason [`store::Sale::id`] gives), so the one field the engine
/// cannot know is written here, onto the event it composed, before anything is applied.
fn with_slot_id(effects: &Effects, slot_id: &str) -> Effects {
    effects
        .as_slice()
        .iter()
        .cloned()
        .map(|effect| match effect {
            ever_now_plugin_api::Effect::Event(mut event)
                if event.event_type == engine::SLOT_WON =>
            {
                event.data["slot_id"] = serde_json::Value::String(slot_id.to_owned());
                ever_now_plugin_api::Effect::Event(event)
            }
            other => other,
        })
        .collect()
}

/// The launch-default policy. Deployment configuration overrides it; tests use it.
#[must_use]
pub fn default_policy() -> AuctionPolicy {
    AuctionPolicy::defaults()
}

/// The buyer confirms the time was given: release now (spec 005 scenario 2).
///
/// # Escrow-only, deliberately — unlike [`dispute_release`]
///
/// "Confirm" means *pay the seller early*: it collapses the wait on a gate that is holding the
/// settle. On a non-escrow sale the settle already happened at the moment of sale, so there is
/// nothing to release early and calling this would book a second settle under a second key. The
/// promise the checkout makes to every buyer is the REFUSAL, not the confirmation, so that is the
/// half [`dispute_release`] opens to both lanes and this one keeps to `pending`.
///
/// The buyer's panel renders the pair accordingly: Dispute alone on a `none` row, Confirm and
/// Dispute together on a `pending` one. Rendering both on a `none` row would offer a control the
/// API answers `409` to.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown slot; [`EverNowError::Invalid`] when the caller is not
/// the slot's buyer or the gate is not pending; [`EverNowError::Upstream`] on storage failure.
pub async fn confirm_release(
    conn: &mut PgConnection,
    slot_id: &str,
    buyer: &str,
    now: OffsetDateTime,
) -> Result<Placed> {
    let Some(slot) = store::lock_slot(conn, slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}`")));
    };
    if slot.pending.buyer != buyer {
        return Err(EverNowError::invalid(
            "only the slot's buyer holds this gate",
        ));
    }
    refuse_unpaid(conn, &slot, GateAction::Confirm, true).await?;
    if slot.release_state != "pending" {
        return Err(EverNowError::invalid(format!(
            "the gate is `{}`, not pending",
            slot.release_state
        )));
    }
    // 🔴 The SAME clock the refusal below enforces, on the answer that costs the buyer their
    // protection rather than exercising it.
    //
    // Spec 015 FR032 is one sentence — *"the buyer confirmation/refusal control MUST be unavailable
    // before `end_at`"* — and its first acceptance scenario spells out the behaviour: before
    // `end_at`, confirm or refuse "returns an eligibility problem and creates no decision or money
    // operation". `dispute_release` enforces it, and this half must too.
    //
    // Without it the asymmetry would run the wrong way round. A refusal before the slot is a buyer
    // objecting to time that has not happened; a CONFIRMATION before the slot releases the seller's
    // money for work nobody has done yet AND spends the buyer's D79 right in the same call — and
    // unlike the refusal, it is irreversible: `released` is an answer, and every path above refuses
    // to move a gate that has been answered. The question this gate asks is literally *"Did
    // {handle} give you the time you bought?"*, and before `end_at` there is no truthful yes.
    //
    // The route is reachable by any buyer on an escrow listing, from the moment they pay: `POST
    // /v1/slots/{id}/confirm` takes the buyer's own session, so without this check nothing would
    // stand between a click and a release. D92's "nothing pays ahead of the buyer's right to
    // refuse, at any tier" is the rule this enforces, and it is the one that makes the window a
    // window rather than a label.
    //
    // 🔑 Confirming EARLY is still the point of this route (spec 005 scenario 2) — "early" means
    // before the silence window elapses, not before the time exists. The gate is on the window's
    // opening edge; its closing edge deliberately stays open to a confirmation, because a buyer
    // saying "yes, I got it" after the deadline is agreeing with what already happened.
    let Some(window) = store::slot_window(conn, slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}` window")));
    };
    if now < window.end {
        return Err(EverNowError::invalid(format!(
            "the slot has not ended yet (it ends at {}). Time that has not happened cannot be \
             confirmed, and confirming it would release the seller's money and spend your right to \
             refuse in one step",
            window.end
        )));
    }
    store::set_release_state(conn, slot_id, "released", None, now).await?;
    Ok(Placed {
        effects: engine::decide_release(&slot.pending, "buyer confirmed"),
        response: json!({ "outcome": "released", "slot_id": slot_id }),
    })
}

/// The buyer refuses release: the time was not given (spec 005 scenario 4).
///
/// **No money moves here.** The refusal freezes the pending release and is recorded — a refusal
/// is an objection with a consequence (D40.2). D76 rules that a refusal inside the window
/// auto-refunds the buyer in full, unattended; that mechanism is ruled and specified and NOT in
/// force (see `docs/architecture/ledger-and-money-path.md`), so what this function does is stop the seller being
/// paid and record why.
///
/// # The window is enforced at both ends
///
/// Refusal is only possible AFTER the slot ends (D76 consequence 1) and only until the window
/// closes (D79). Both are checked here rather than in the caller, because the caller that
/// mattered — the HTTP route — is not the only one, and because the checkout tells the buyer the
/// window's length before they pay.
///
/// # Every buyer may refuse, not only the escrowed ones (D92)
///
/// Escrow is a seller's opt-in and it defaults OFF, so the ORDINARY sale carries
/// `release_state = "none"`: in the seeded corpus 36 of 40 listings and 53 of 60 slots are on
/// that lane. A function that demanded `pending` would refuse every one of them with *"the gate
/// is `none`, not pending"* — while the same slot's `GET` returns the release question, so the API
/// would ask "did the seller give you the time you bought?" and then reject the answer. The
/// checkout promises the refusal to that buyer, in D79's words, at the moment they are charged.
/// D92 rules that nothing pays ahead of the buyer's right to refuse **at any tier**, and the
/// engine schedules the non-escrow transfer for `slot.end + release_window`
/// (`engine::decide_buy_now`) — which would otherwise wait out a refusal window for a refusal that
/// could not be made.
///
/// # A pool is refused while it runs (spec 039 FR-022)
///
/// Its time is used over weeks and its seller is paid as it goes, so a buyer whose hours are not being
/// given cannot be told to wait for the last day. From its start until it ends it can be refused at any
/// moment, once; after its end it has the same window a block has.
///
/// So the gate this function guards is "has this sale been answered yet", not "is escrow on".
/// `none` and `pending` are both *unanswered*; `released`, `disputed` and `refunded` are answers
/// and stay refused.
///
/// # Errors
/// [`EverNowError::NotFound`] / [`EverNowError::Invalid`] as [`confirm_release`], plus [`EverNowError::Invalid`]
/// before the slot ends or after the window closes; [`EverNowError::Upstream`] on storage failure.
pub async fn dispute_release(
    conn: &mut PgConnection,
    slot_id: &str,
    buyer: &str,
    note: Option<&str>,
    now: OffsetDateTime,
) -> Result<Placed> {
    let Some(slot) = store::lock_slot(conn, slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}`")));
    };
    if slot.pending.buyer != buyer {
        return Err(EverNowError::invalid(
            "only the slot's buyer holds this gate",
        ));
    }
    if slot.trial.is_some() {
        return Err(EverNowError::invalid(crate::trial::NOT_REFUNDABLE));
    }
    // A refusal is admitted while the capture is PARKED (its outcome unknown), deliberately:
    // it moves no money — it freezes the gate and records why — and the buyer's right
    // to it lasts only as long as the window, so refusing it while a person reconciles the call
    // could let the right lapse for an incident that is not the buyer's. What moves money after it
    // is the staff resolution, and `resolve_dispute` refuses while the capture is unknown; a call
    // later reconciled as declined voids the disputed gate (`void_unpaid`).
    refuse_unpaid(conn, &slot, GateAction::Refuse, false).await?;
    if !matches!(slot.release_state.as_str(), "pending" | "none") {
        return Err(EverNowError::invalid(format!(
            "the gate is `{}`: this sale has already been answered and cannot be refused again",
            slot.release_state
        )));
    }
    // D76 consequence 1 and D79: the window OPENS when the slot ends and CLOSES `release_window`
    // after it (2 h under an 8 h block, 24 h at or above). Both ends were unenforced — this
    // function took `now` and never read it against the slot — while the checkout DISCLOSES the
    // window to the buyer before they pay ("After the slot ends you have N hours…"). An
    // unenforced window is not a window: a buyer could refuse time that had not happened yet, and
    // could refuse it at any moment afterwards for as long as the silence-release job had not
    // run. Combined, that is a buyer freezing a seller's money on demand, indefinitely, which is
    // exactly the abuse D78's counter-pressure was written to answer.
    if pool::is_running(conn, slot_id, now).await? {
        return refused(conn, &slot, note, now).await;
    }
    let Some(window) = store::slot_window(conn, slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}` window")));
    };
    if now < window.end {
        return Err(EverNowError::invalid(format!(
            "the slot has not ended yet (it ends at {}). Time that has not happened cannot be \
             refused",
            window.end
        )));
    }
    // A capture that landed after the window closed reopens it — whichever of
    // the end job, the release job or this refusal sees it first.
    let mut slot = slot;
    if capture_outcome(conn, &slot.pending.capture_ref).await? == Some(Capture::Landed) {
        let db_now = store::db_clock(conn).await?;
        reopen_if_landed_late(conn, &mut slot, window.block, db_now).await?;
    }
    // `release_at` is the stored close; the computed one is the fallback for a slot written
    // before the column existed, and the two agree by construction.
    let closes = slot
        .release_at
        .unwrap_or_else(|| window.end + engine::release_window(window.bought));
    if now > closes {
        return Err(EverNowError::invalid(format!(
            "the window to tell us the time was not given closed at {closes}"
        )));
    }
    refused(conn, &slot, note, now).await
}

/// Writes a refusal down: the gate closes, and nothing moves until it is answered.
async fn refused(
    conn: &mut PgConnection,
    slot: &store::SlotRow,
    note: Option<&str>,
    now: OffsetDateTime,
) -> Result<Placed> {
    store::set_release_state(conn, &slot.id, "disputed", note, now).await?;
    Ok(Placed {
        effects: pool::named(conn, &slot.id, engine::decide_dispute(&slot.pending)).await?,
        response: json!({ "outcome": "disputed", "slot_id": slot.id }),
    })
}

/// The buyer's free cancellation, strictly before the slot starts (D74 §2.10, spec 015 FR015).
///
/// # The ruling, and the boundary
///
/// D74 §2.10 is four words long: *"free before slot start, none after"*. Without this route, a
/// buyer whose plans change between paying and the slot starting has exactly one exit: sit the
/// block out and then use the D79 refusal window.
/// That costs the seller a refusal on their record for something the ruling calls free and
/// no-fault, and the seller finds out their hour was never wanted only at `end_at`.
///
/// **Strictly before.** `db_now == start_at` is expired, not admissible — spec 015 FR-007's
/// explicit-equality rule. A boundary that admitted equality would let a cancellation land on the
/// same instant the slot became the seller's to sit through.
///
/// # Why the clock is read after the lock
///
/// FR-007 again, and it is a real race rather than a formality: two cancellations, or a
/// cancellation arriving as the slot starts, must not both be able to see "before start". The row
/// is locked first, then [`store::db_clock`] samples `clock_timestamp()` — so whoever waited on
/// the lock re-reads a clock that moved while they waited. Passing the caller's `now` here would
/// read a time from before the wait.
///
/// # The non-escrow lane is refused, and says why
///
/// On a settle-at-sale listing the seller was credited the moment the sale was made. Refunding the
/// buyer without reversing that credit would pay both sides out of one payment — so this refuses,
/// with the same sentence and for the same missing mechanism as [`resolve_dispute`]'s upheld
/// branch. Nothing regresses by refusing: there was no cancellation on
/// this lane a moment ago either. `release_at` is the discriminator, exactly as it is there.
///
/// # Nothing has to be cancelled downstream
///
/// The release job and the transfer job both read the gate before acting — [`release_due`] returns
/// `None` unless it is still `pending`, and [`transfer_due`] skips a gate that is not `released`.
/// Moving the gate here supersedes both without a job needing to be found and withdrawn, which is
/// the failure mode a "cancel the scheduled job" design would have.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown slot; [`EverNowError::Invalid`] when the caller is not the
/// buyer, when the slot has started, when the gate has already been answered, or on the
/// settle-at-sale lane; [`EverNowError::Upstream`] on storage failure.
pub async fn cancel_before_start(
    conn: &mut PgConnection,
    slot_id: &str,
    buyer: &str,
) -> Result<Placed> {
    let Some(slot) = store::lock_slot(conn, slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}`")));
    };
    if slot.pending.buyer != buyer {
        return Err(EverNowError::invalid(
            "only the buyer who bought this block can cancel it",
        ));
    }
    if slot.trial.is_some() {
        return Err(EverNowError::invalid(crate::trial::NOT_REFUNDABLE));
    }
    refuse_unpaid(conn, &slot, GateAction::Cancel, true).await?;
    if !matches!(slot.release_state.as_str(), "pending" | "none") {
        return Err(EverNowError::invalid(format!(
            "this sale is `{}` and cannot be cancelled",
            slot.release_state
        )));
    }
    let Some(window) = store::slot_window(conn, slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}` start")));
    };
    let start = window.end - window.block;
    // Read AFTER the lock, never before — see the note above.
    let db_now = store::db_clock(conn).await?;
    if db_now >= start {
        return Err(EverNowError::invalid(format!(
            "this block started at {start}. Cancelling is free before a block starts and is not \
             offered once it has. If the time is not given, you can refuse the sale after the \
             block ends."
        )));
    }
    // A pool credits its seller only as its hours are used (spec 039 FR-021), so one with none used is
    // in the buyer's hands whole, as a sale behind the escrow gate is.
    let pool = pool::of_slot(conn, slot_id).await?;
    if pool.as_ref().is_some_and(|pool| pool.drawn_minutes > 0) {
        return Err(EverNowError::invalid(
            "hours of this sale have been used already, so it cannot be cancelled whole",
        ));
    }
    // `release_at` is set only where a gate DEFERS the settle, so its absence means the seller was
    // already credited at the moment of sale.
    if slot.release_at.is_none() && pool.is_none() {
        return Err(EverNowError::invalid(
            "this sale paid the seller when it was made, so cancelling it has to reverse their \
             credit as well as refund you, and that reversal is not built. \
             Nothing has been changed.",
        ));
    }
    store::set_release_state(
        conn,
        slot_id,
        "refunded",
        Some("cancelled by the buyer before the block started"),
        db_now,
    )
    .await?;
    // A cancellation before start frees its hour in the seller's queue when it is the tail (spec
    // 037 FR-027), and the operator window it booked (FR-040, D74 2.10). The queue first: it takes
    // the listing lock, which a purchase takes BEFORE the windows, so both paths lock in one order.
    store::give_back_queue_time(conn, slot_id).await?;
    operator::release_booking(conn, slot_id, db_now).await?;
    if let Some(pool) = pool {
        pool::cancel(conn, pool, db_now).await?;
    }
    let cancelled = engine::decide_buyer_cancellation(&slot.pending, start, window.end);
    Ok(Placed {
        effects: pool::named(conn, slot_id, cancelled).await?,
        response: json!({ "outcome": "cancelled", "slot_id": slot_id }),
    })
}

/// Resolves a dispute (the admin surface, D14): upheld refunds the full charge; dismissed
/// settles the seller (spec 005 scenario 5).
///
/// # The two lanes resolve differently, because they were paid differently
///
/// Now that [`dispute_release`] accepts the non-escrow lane, this function can be reached for a
/// sale that **settled at the moment of sale** — the seller's ledger credit already exists, and
/// `release_at` is `NULL` because no gate was ever holding one back. That single stored fact is
/// the discriminator here:
///
/// - **Dismissed** (the time WAS given) on a settled-at-sale slot must not settle a second time:
///   [`engine::decide_release`] books its settle under `{slot}:release-settle`, a different
///   idempotency key from the sale's, so replaying it would credit the seller twice. The slot
///   moves to `released` — which is all the seller needs, because that is the state
///   [`transfer_due`] pays out of — and the effects carry the transfer job and the announcement
///   without the settle.
/// - **Upheld** (the time was NOT given) on a settled-at-sale slot needs the seller's credit
///   REVERSED as well as the buyer refunded, and that reversal is ruled and
///   specified but not built. Booking the refund alone would credit the buyer while
///   leaving the seller credited, so it is refused with a sentence that says which mechanism is
///   missing rather than moving half the money. Nothing regresses by refusing it: before the
///   refusal gate widened, a non-escrow slot could never become `disputed` in the first place.
///   The seller stays unpaid meanwhile — `transfer_due` skips a `disputed` gate — which is
///   exactly what the shipped checkout copy promises while `REFUSAL_REFUND_IS_AUTOMATIC` is
///   false.
///
/// # A pool is neither lane
///
/// Its seller is credited as its hours are used (spec 039 FR-022). An upheld refusal returns what
/// nobody used and takes back what has not been sent to the seller ([`pool::uphold`]). A dismissal
/// credits nothing: the pool goes on.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown slot; [`EverNowError::Invalid`] when the gate is not
/// disputed, when upholding a refusal on a sale that settled at sale, or on a pool whose money was all
/// sent; [`EverNowError::Upstream`] on storage failure.
pub async fn resolve_dispute(
    conn: &mut PgConnection,
    slot_id: &str,
    upheld: bool,
    now: OffsetDateTime,
) -> Result<Placed> {
    let Some(slot) = store::lock_slot(conn, slot_id).await? else {
        return Err(EverNowError::not_found(format!("slot `{slot_id}`")));
    };
    // Before the state check, as on the buyer's actions: a dismissal books the release-settle and an
    // upheld refusal books the full refund, and neither may be booked for a block nobody paid for —
    // or while the capture is parked, when a decline reconciled later would leave the seller
    // credited for money that never arrived.
    refuse_unpaid(conn, &slot, GateAction::Resolve, true).await?;
    if slot.release_state != "disputed" {
        return Err(EverNowError::invalid(format!(
            "the gate is `{}`, not disputed",
            slot.release_state
        )));
    }
    // `release_at` is written only where a gate DEFERS the settle (`engine::decide_buy_now` sets
    // it on the escrow lane and leaves it null on the other). `set_release_state` never touches
    // the column, so it still says which lane this sale was on after the refusal landed.
    let deferred = slot.release_at.is_some();
    let pool = pool::of_slot(conn, slot_id).await?;
    if upheld && !deferred && pool.is_none() {
        return Err(EverNowError::invalid(
            "this sale settled when it was made, so upholding the refusal has to reverse the \
             seller's credit as well as refund the buyer, and that reversal is not built. \
             The gate stays `disputed`, which already stops the \
             transfer to the seller.",
        ));
    }
    let state = if upheld { "refunded" } else { "released" };
    store::set_release_state(conn, slot_id, state, None, now).await?;
    let effects = match pool {
        Some(pool) if upheld => {
            let (effects, refunded) = pool::uphold(conn, pool, now).await?;
            effects.event(engine::upheld_event(&slot.pending, refunded))
        }
        _ if upheld || deferred => engine::decide_resolution(&slot.pending, upheld),
        _ => engine::decide_dismissal_after_sale_settle(&slot.pending),
    };
    Ok(Placed {
        effects: pool::named(conn, slot_id, effects).await?,
        response: json!({ "outcome": state, "slot_id": slot_id }),
    })
}

/// The block-ended job: announces that a purchased block's time has passed (catalogue N10).
///
/// # The instant nothing was watching
///
/// Every other post-sale job in this plugin is due when the refusal window CLOSES —
/// `escrow.release` and `payout.transfer` both at `slot.end + release_window(block)`. The moment
/// it OPENS had no clock on it, so the buyer's right to say the time was not given was disclosed
/// once at checkout and then never mentioned again. Under an eight-hour block that right lives for
/// two hours and then converts, silently and automatically, into a release of the seller's money.
/// The only surface stating the deadline was the dashboard, which the buyer had to think to open
/// inside those two hours.
///
/// # Why a cancelled block says nothing
///
/// A gate that is already `refunded` at the block's end can only have got there one way — the
/// buyer called the block off before it started, which is the only outcome that can precede
/// `end_at` (a refusal cannot be made until the block ends, and a dispute resolution follows one).
/// There is no window to open on time that never happened, and mailing "your block has ended"
/// about a booking somebody cancelled is the product failing to remember its own history.
///
/// # A block whose money never arrived is cancelled here (spec 033)
///
/// A capture the rail declined, failed for good or parked publishes `time.slot_cancelled` with
/// `why: "capture_declined"` in place of the end — the block was never paid for, so it never
/// ended either. Here rather than where the rail records the failure, because this is the one place
/// that fires exactly once per sale: the rail records a terminal failure on four paths of the money
/// dispatcher, one of them after the provider may have created the object; this job is one row per
/// sale, completed once, and a run that lost its claim cannot complete it (`ever_now_worker`). A
/// capture still unanswered when the refusal window it would have opened closes is told neither:
/// its rail call parks, loudly, as an incident.
///
/// # No money, ever
///
/// This announces; it moves nothing and decides nothing. The window it names is read from the
/// stored `release_at` where the gate defers the settle, and computed the same way
/// `dispute_release` computes it otherwise — the two agree by construction, which is what stops
/// the mail and the dashboard disagreeing about the deadline.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn ended_due(conn: &mut PgConnection, capture_ref: &str) -> Result<Timing> {
    let Some(mut slot) = store::lock_slot_by_capture(conn, capture_ref).await? else {
        return Ok(Timing::Never);
    };
    if slot.release_state == "refunded" {
        return Ok(Timing::Never);
    }
    let Some(window) = store::slot_window(conn, &slot.id).await? else {
        return Ok(Timing::Never);
    };
    // The DATABASE's clock, read after the lock — the clock that claimed the job (`run_at <= now()`).
    // A worker whose own clock runs a few milliseconds behind would otherwise read "not yet",
    // complete the job and lose the announcement for good; early is an answer that puts the job
    // back.
    let now = store::db_clock(conn).await?;
    // A capture DEFINITIVELY declined is decided the moment it is known, before the block's end:
    // the rail dispatcher pulls this job forward in the transaction that
    // records the decline, and the block is voided and cancelled here — so its gate is closed to a
    // confirmation, a refusal and a cancellation from then on, not only from its end.
    if capture_outcome(conn, capture_ref).await? == Some(Capture::Failed) {
        return void_unpaid(conn, &slot, window, now).await;
    }
    if now < window.end {
        // Fired early — the job ran ahead of its due time, or the window moved after it was
        // scheduled. Announcing an end that has not happened is the exact error `confirm_release`
        // refuses at the other end of the same window.
        return Ok(Timing::Later(window.end));
    }
    let closes = slot
        .release_at
        .unwrap_or_else(|| window.end + engine::release_window(window.bought));
    // The end follows the capture as the start does: a block whose money
    // never arrived gets no `time.slot_ended`, and so no mail offering its buyer a refusal of
    // time nobody paid for — it is cancelled instead. A capture that LANDED
    // is announced however late this job runs: an outage that kept the
    // worker down past the refusal window's close must not cost the block its end. Only a
    // capture still unanswered is bounded, and is asked again until that window has closed.
    match capture_answer(conn, capture_ref, window.end, closes, now).await? {
        Capture::Landed => {}
        Capture::Failed => return void_unpaid(conn, &slot, window, now).await,
        // Parked: money may have moved. No end, no cancellation, no void while it is unknown
        // — asked again until a person reconciles it, however long.
        Capture::Unknown => return Ok(Timing::Later(now + PARKED_RECHECK)),
        Capture::Unanswered(Some(at)) => return Ok(Timing::Later(at)),
        Capture::Unanswered(None) => return Ok(Timing::Never),
    }
    // The window this announces is one the buyer can still use.
    reopen_if_landed_late(conn, &mut slot, window.block, now).await?;
    // A trial's buyer has none (D124): its right to refuse is over when the trial is.
    let closes = if slot.trial.is_some() {
        window.end
    } else {
        slot.release_at
            .unwrap_or_else(|| window.end + engine::release_window(window.bought))
    };
    let ended = engine::decide_slot_ended(
        &slot.pending,
        window.end - window.block,
        window.end,
        closes,
        slot.release_at.is_some(),
    );
    let ended = match pool::of_slot(conn, &slot.id).await? {
        Some(hours) => engine::with_pool_minutes(&ended, hours.minutes_total),
        None => ended,
    };
    Ok(Timing::Due(Placed {
        effects: crate::trial::named(ended, &slot),
        response: json!({ "outcome": "ended", "slot_id": slot.id, "refusal_closes": closes }),
    }))
}

/// Voids a block whose capture was definitively declined and cancels it :
/// the gate moves to `void` — terminal, so a confirmation, a refusal and a cancellation
/// are refused with a sentence and the release and the transfer find nothing to do — and
/// `time.slot_cancelled` is published with `why: "capture_declined"`. No money moves, and no ledger
/// row is written for it, ever. A gate already answered with money (`released`) is left as the
/// incident it is, untouched and unannounced.
async fn void_unpaid(
    conn: &mut PgConnection,
    slot: &store::SlotRow,
    window: store::SlotWindow,
    now: OffsetDateTime,
) -> Result<Timing> {
    if !matches!(slot.release_state.as_str(), "none" | "pending" | "disputed") {
        return Ok(Timing::Never);
    }
    store::set_release_state(conn, &slot.id, VOID, Some(VOID_NOTE), now).await?;
    // Not sold time (FR-011): its hour goes back to the seller's queue when it is the tail (spec
    // 037 FR-027), and under operator slots its window is freed, as a cancellation frees it. The
    // listing lock (taken by the queue) before the windows, the order a purchase locks in.
    store::give_back_queue_time(conn, &slot.id).await?;
    operator::release_booking(conn, &slot.id, now).await?;
    pool::end_without_use(conn, &slot.id, now).await?;
    let declined =
        engine::decide_capture_declined(&slot.pending, window.end - window.block, window.end);
    let declined = pool::named(conn, &slot.id, declined).await?;
    Ok(Timing::Due(Placed {
        effects: crate::trial::named(declined, slot),
        response: json!({ "outcome": "capture_declined", "slot_id": slot.id }),
    }))
}

/// Reopens the refusal window of an escrowed sale whose capture LANDED after the window had
/// closed — parked across it and reconciled as captured, or answered late after an outage (spec
/// 033): the window closes `release_window` from `now`, the moment the money is
/// first seen to have arrived. Silence through a window the buyer was never told of, about money
/// that had not arrived, is no silence: without this the release job released on it within the
/// hour, and the end announced a refusal deadline already past. A no-op once reopened (the money
/// then landed before the new close), and on the ordinary lane, whose sale settled when it was
/// made and which holds no `release_at` to move.
async fn reopen_if_landed_late(
    conn: &mut PgConnection,
    slot: &mut store::SlotRow,
    block: time::Duration,
    now: OffsetDateTime,
) -> Result<()> {
    let Some(closes) = slot.release_at else {
        return Ok(());
    };
    let Some(landed) = store::capture_landed_at(conn, &slot.pending.capture_ref).await? else {
        return Ok(());
    };
    if landed <= closes {
        return Ok(());
    }
    let reopened = now + engine::release_window(block);
    store::set_release_at(conn, &slot.id, reopened).await?;
    slot.release_at = Some(reopened);
    Ok(())
}

/// The release state of a block nobody paid for: its capture was declined or failed for good.
pub const VOID: &str = "void";

/// Why a gate is `void`, as stored beside it.
const VOID_NOTE: &str = "the payment's capture was declined: the block was never paid for";

/// An action on a sold block's gate, as [`refuse_unpaid`] names it in a refusal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateAction {
    /// The buyer confirms the time was given.
    Confirm,
    /// The buyer refuses: the time was not given.
    Refuse,
    /// The buyer cancels before the start.
    Cancel,
    /// Staff resolve a refusal.
    Resolve,
}

impl GateAction {
    const fn verb(self) -> &'static str {
        match self {
            Self::Confirm => "confirm",
            Self::Refuse => "refuse",
            Self::Cancel => "cancel",
            Self::Resolve => "resolve",
        }
    }

    // The product's spelling: "cancelled", never "canceled".
    const fn participle(self) -> &'static str {
        match self {
            Self::Confirm => "confirmed",
            Self::Refuse => "refused",
            Self::Cancel => "cancelled",
            Self::Resolve => "resolved",
        }
    }
}

/// The refusal of `action` on a block nobody paid for — the exact sentence, for its callers and
/// tests.
#[must_use]
pub fn never_paid_for(action: GateAction) -> String {
    format!(
        "this block was never paid for: the payment's capture was declined, so there is nothing \
         to {} and no money has moved",
        action.verb()
    )
}

/// The refusal of `action` on a block whose payment's outcome is not known yet.
#[must_use]
pub fn being_reconciled(action: GateAction) -> String {
    format!(
        "this block's payment is being reconciled with the payment provider, so it cannot be {} \
         yet. Nothing has been changed; try again once it is settled",
        action.participle()
    )
}

/// Refuses an action on a block whose payment never arrived, or whose payment's outcome is not
/// known yet. `unknown_too` refuses the second case as
/// well — a confirmation books the seller's settle, a cancellation books a refund, and a resolution
/// books one or the other, and none may be booked against money that may not exist; a buyer's
/// refusal moves no money, so it does not need to wait (see [`dispute_release`]).
pub(crate) async fn refuse_unpaid(
    conn: &mut PgConnection,
    slot: &store::SlotRow,
    action: GateAction,
    unknown_too: bool,
) -> Result<()> {
    let outcome = capture_outcome(conn, &slot.pending.capture_ref).await?;
    if slot.release_state == VOID || outcome == Some(Capture::Failed) {
        return Err(EverNowError::invalid(never_paid_for(action)));
    }
    if unknown_too && outcome == Some(Capture::Unknown) {
        return Err(EverNowError::invalid(being_reconciled(action)));
    }
    Ok(())
}

/// What a timed job decided: the block's start and end, the silence release and the auction
/// close (spec 033 FR-012).
///
/// # Why "not yet" is an answer of its own
///
/// The queue hands a job out by the DATABASE's clock (`run_at <= now()`). A handler that judged
/// "due" by its own process clock and answered "nothing to do" when that clock ran a few
/// milliseconds behind would have its job completed — and the release, the close or the
/// announcement it existed for would never happen at all: a seller never paid, a round never closed.
/// So "not yet" is [`Timing::Later`], which puts the job back to that instant.
///
/// # Why the database's clock ALONE
///
/// Every timed decision here reads the database's clock after its lock, and no caller's. Round 2
/// took the later of the two, which mended a worker running behind and broke one running ahead: a
/// worker half a second fast, handed a close job at the round's original close a moment after a bid
/// moved that close to a hard cap 0.4 s later, read its own clock past the new close and closed the
/// round early — and a valid bid 0.2 s later landed in the next round. The bids are judged by the
/// same clock ([`place_bid`]), so a close and the bids it closes on can never disagree about which
/// came first.
#[derive(Debug, Clone)]
pub enum Timing {
    /// Due now: apply these effects.
    Due(Placed),
    /// Not yet: run the job again at this instant rather than completing it.
    Later(OffsetDateTime),
    /// Nothing to do, now or ever.
    Never,
}

impl Timing {
    /// The effects, when due — what a caller with no queue to put a job back on wants.
    #[must_use]
    pub fn into_placed(self) -> Option<Placed> {
        match self {
            Self::Due(placed) => Some(placed),
            Self::Later(_) | Self::Never => None,
        }
    }
}

/// How long a start waits on a capture still in flight before asking the rail again, at first. A
/// capture usually lands in seconds; a minute keeps a slow one from spinning the queue, and the wait
/// grows with how long the rail has been silent (a quarter of it), so a capture stuck for an hour is
/// asked about a dozen times rather than sixty.
const CAPTURE_RECHECK: time::Duration = time::Duration::minutes(1);

/// What the capture behind a block says (spec 033).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Capture {
    /// Succeeded, or the demo corpus's `seeded`: the money arrived.
    Landed,
    /// Declined, or failed for good: the money never will. Definitive.
    Failed,
    /// Parked: the rail call stopped with its outcome UNKNOWN — a retryable failure at the attempt
    /// cap, or an in-flight call at the cap whose provider answer was lost — and money may have
    /// moved. Nothing terminal is decided on it: it is asked again every
    /// [`PARKED_RECHECK`] until a person reconciles the call to an answer.
    Unknown,
    /// Not answered yet (in flight, waiting, not dispatched): ask again at this instant — or
    /// `None` once the moment the announcement was for has gone.
    Unanswered(Option<OffsetDateTime>),
}

/// How often a job waiting on a PARKED capture asks again. A parked rail call is an incident a
/// person resolves (`ever-now-admin parked-jobs` lists it; the call's state is set to the provider's
/// answer); nothing in the product resolves it, so nothing can wake the job the moment it does —
/// an hour is the bound on how late the release, the end or the cancellation follow it.
const PARKED_RECHECK: time::Duration = time::Duration::hours(1);

/// What the capture's own rail call has answered: landed, failed, or — `None` — nothing yet.
///
/// That rail call is the fact the settlement pass gates the contact exchange on and
/// `transfer_due` pays out on.
async fn capture_outcome(conn: &mut PgConnection, capture_ref: &str) -> Result<Option<Capture>> {
    Ok(
        match store::capture_rail_state(conn, capture_ref)
            .await?
            .as_deref()
        {
            Some(state)
                if state == ever_now_db::rail_calls::STATE_SUCCEEDED
                    || state == ever_now_db::rail_calls::STATE_SEEDED =>
            {
                Some(Capture::Landed)
            }
            Some(state)
                if state == ever_now_db::rail_calls::STATE_DECLINED
                    || state == ever_now_db::rail_calls::STATE_FAILED_PERMANENT =>
            {
                Some(Capture::Failed)
            }
            Some(state) if state == ever_now_db::rail_calls::STATE_PARKED => Some(Capture::Unknown),
            // A capture that has not ANSWERED is not one that failed.
            _ => None,
        },
    )
}

/// Whether the money of a capture has arrived.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub(crate) async fn is_paid(conn: &mut PgConnection, capture_ref: &str) -> Result<bool> {
    Ok(capture_outcome(conn, capture_ref).await? == Some(Capture::Landed))
}

/// What the capture behind a block says at `now`, for an announcement due inside `[from, until)`.
/// An unanswered capture is asked again after the larger of a minute and a quarter of the time
/// since `from`, never past `until`, and past `until` it is `Unanswered(None)`. The bound applies
/// ONLY to a capture that has not answered: one that landed or failed has said
/// all it will, and the caller decides what that means however late it asks.
///
/// The rail dispatcher pulls a waiting job forward the moment the capture succeeds
/// (`ever_now_worker`), so the recheck below is the fallback, not the latency.
async fn capture_answer(
    conn: &mut PgConnection,
    capture_ref: &str,
    from: OffsetDateTime,
    until: OffsetDateTime,
    now: OffsetDateTime,
) -> Result<Capture> {
    Ok(match capture_outcome(conn, capture_ref).await? {
        Some(answered) => answered,
        None if now >= until => Capture::Unanswered(None),
        None => {
            let wait = core::cmp::max(CAPTURE_RECHECK, (now - from) / 4);
            Capture::Unanswered(Some(core::cmp::min(now + wait, until)))
        }
    })
}

/// The block-started job: announces that a purchased block's time has begun (spec 033 FR-012).
///
/// # Why a cancelled block says nothing
///
/// A cancellation is admitted only strictly before the start (`cancel_before_start`), and it moves
/// the gate to `refunded` under the slot's row lock — the lock this function takes too. So whichever
/// commits first wins: a cancellation that landed before the start leaves `refunded` here and nothing
/// is announced, and a start announced first makes the cancellation's own clock refuse it. A block
/// whose start was announced and then cancelled cannot exist.
///
/// # Why a block whose money never arrived says nothing either
///
/// A hold-lane close or a buy-now captures at the rail AFTER the sale is recorded, and a declined or
/// permanently failed capture leaves the slot row exactly as sold. Telling an operator to start work
/// nobody paid for is the one thing this event must not do. So the start follows the capture's own
/// rail call — the fact the settlement pass gates the contact exchange on, and the one
/// `transfer_due` pays out on: `succeeded` (or the demo corpus's `seeded`) announces; `declined`,
/// `failed_permanent` and `parked` never will; a capture still in flight, or not dispatched yet, is
/// asked again a minute later (then less often the longer the rail stays silent) — late by the
/// rail's own delay, never early — until the block itself has ended, when a start is moot and the
/// end job speaks for the block.
///
/// # The clock, and a start that moves
///
/// The database's clock, after the lock (see [`ended_due`]). A start that has not come yet — the job
/// ran early, or the slot's start moved later after the job was queued — puts the job back to the
/// start as it is stored NOW, so a moved start is followed rather than announced at the old time.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn started_due(conn: &mut PgConnection, capture_ref: &str) -> Result<Timing> {
    let Some(slot) = store::lock_slot_by_capture(conn, capture_ref).await? else {
        return Ok(Timing::Never);
    };
    if slot.release_state == "refunded" {
        return Ok(Timing::Never);
    }
    let Some(window) = store::slot_window(conn, &slot.id).await? else {
        return Ok(Timing::Never);
    };
    let start = window.end - window.block;
    let now = store::db_clock(conn).await?;
    if now < start {
        return Ok(Timing::Later(start));
    }
    // Announced only while the block runs: a start told after the block's
    // end — a capture that landed in its last minute, asked about a quarter-wait later, or a job
    // run late after an outage — would reach the operator after `time.slot_ended`, which is no
    // start at all. Unlike the end, this bound holds however the capture answered.
    if now >= window.end {
        return Ok(Timing::Never);
    }
    match capture_answer(conn, capture_ref, start, window.end, now).await? {
        Capture::Landed => {}
        Capture::Failed | Capture::Unanswered(None) => return Ok(Timing::Never),
        Capture::Unknown => {
            return Ok(Timing::Later(core::cmp::min(
                now + PARKED_RECHECK,
                window.end,
            )));
        }
        Capture::Unanswered(Some(at)) => return Ok(Timing::Later(at)),
    }
    let started = engine::decide_slot_started(&slot.pending, start, window.end);
    Ok(Timing::Due(Placed {
        effects: crate::trial::named(started, &slot),
        response: json!({ "outcome": "started", "slot_id": slot.id }),
    }))
}

/// The silence-release job (D40.1: silence accepts). Addressed by capture reference; a gate that
/// is no longer pending — confirmed, disputed, resolved — is [`Timing::Never`], never an error, and
/// so is a block whose capture failed. Due by the database's clock alone (see [`Timing`]).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn release_due(conn: &mut PgConnection, capture_ref: &str) -> Result<Timing> {
    let Some(mut slot) = store::lock_slot_by_capture(conn, capture_ref).await? else {
        return Ok(Timing::Never);
    };
    if slot.release_state != "pending" {
        return Ok(Timing::Never);
    }
    // A block whose capture the rail declined, failed for good or parked was never paid for, and
    // its end job cancels it (`ended_due`): there is nothing to release, and an `escrow.released`
    // would tell the seller money is on its way that never arrived.
    let now = store::db_clock(conn).await?;
    match capture_outcome(conn, capture_ref).await? {
        Some(Capture::Failed) => return Ok(Timing::Never),
        // Parked: the money may have arrived, and if a person reconciles it as captured the seller
        // is owed this release. Completing the job here lost it for good.
        Some(Capture::Unknown) => return Ok(Timing::Later(now + PARKED_RECHECK)),
        Some(Capture::Landed) => {
            // Silence through a window the buyer never had is no silence.
            if let Some(window) = store::slot_window(conn, &slot.id).await? {
                reopen_if_landed_late(conn, &mut slot, window.block, now).await?;
            }
        }
        _ => {}
    }
    if let Some(due) = slot.release_at.filter(|due| now < *due) {
        // Not due yet — the job fired early or the window moved. Leave the gate alone, and put the
        // job back to the window's close: completing it left the slot `pending`
        // for good, and `transfer_due` skips a pending gate, so the seller was never paid.
        return Ok(Timing::Later(due));
    }
    store::set_release_state(conn, &slot.id, "released", None, now).await?;
    Ok(Timing::Due(Placed {
        effects: engine::decide_release(&slot.pending, "silence through the window"),
        response: json!({ "outcome": "released", "slot_id": slot.id, "why": "silence" }),
    }))
}

/// What the transfer job decided for one sale.
#[derive(Debug, Clone)]
pub enum TransferDecision {
    /// The transfer is booked; apply the effects.
    Transfer(Placed),
    /// Not yet: the guard has not run past the window's close. Ask again at `due`.
    Later {
        /// When the transfer may run.
        due: OffsetDateTime,
    },
    /// Nothing to transfer, and never will be — refunded, disputed, or already transferred.
    Skip {
        /// Why, for the job's record.
        why: String,
    },
}

/// Moves a settled sale's net to the seller's position on the rail, once the refusal window has
/// closed AND the seller's tier guard has run past it (D91/D92).
///
/// # Why the amount is read from the ledger, not recomputed
///
/// The settle entry credited `seller:{handle}` with the net after the seller fee at the rate in
/// force THEN. Recomputing `bid − 10%` now would transfer a different number the day the rate
/// changes — D72's "carried rather than recomputed". The
/// caller reads the credit and hands it in; this function books the transfer against it.
///
/// `guard_hours` is the seller's tier guard, read by the caller from the wallet plugin: the
/// auction may not read a sibling plugin's table.
///
/// # Errors
/// [`EverNowError::NotFound`] for an unknown capture; [`EverNowError::Upstream`] on storage failure.
pub async fn transfer_due(
    conn: &mut PgConnection,
    capture_ref: &str,
    seller_net: Option<Money>,
    guard_hours: i64,
) -> Result<TransferDecision> {
    let Some(slot) = store::lock_slot_by_capture(conn, capture_ref).await? else {
        return Err(EverNowError::not_found(format!(
            "slot for capture `{capture_ref}`"
        )));
    };
    if let Some(key) = store::transfer_key(conn, &slot.id).await? {
        return Ok(TransferDecision::Skip {
            why: format!("already transferred as `{key}`"),
        });
    }
    if slot.trial.is_none() && pool::of_slot(conn, &slot.id).await?.is_some() {
        return Ok(TransferDecision::Skip {
            why: "a pool is paid out part by part, each by its own job".to_owned(),
        });
    }
    match slot.release_state.as_str() {
        // The buyer refused, the block was never paid for, or the gate is still open: the seller
        // is not owed this money (yet).
        "refunded" | "disputed" | VOID => {
            return Ok(TransferDecision::Skip {
                why: format!("the slot's gate is `{}`", slot.release_state),
            });
        }
        "pending" => {
            return Ok(TransferDecision::Skip {
                why: "the escrow gate is still pending; the release will schedule its own transfer"
                    .to_owned(),
            });
        }
        _ => {}
    }
    let Some(window) = store::slot_window(conn, &slot.id).await? else {
        return Err(EverNowError::not_found(format!(
            "slot `{}` window",
            slot.id
        )));
    };
    // D92: measured from the refusal window's close, never from slot end. A trial's fee has no such
    // window, so it is measured from the trial's start (spec 040 FR-015).
    let from = if slot.trial.is_some() {
        window.end - window.block
    } else {
        window.end + engine::release_window(window.block)
    };
    let due = from + time::Duration::hours(guard_hours);
    // The database's clock alone (spec 033): a worker behind the clock that
    // handed it the re-queued job at `due` asked to re-queue it at the same `due` — under the same
    // dedupe key, which the queue drops — and the transfer was lost; a worker ahead of it booked
    // the transfer before the guard had run out.
    let now = store::db_clock(conn).await?;
    if now < due {
        return Ok(TransferDecision::Later { due });
    }
    // ── 🔴 the capture must have SUCCEEDED at the rail ───────────────────────────────────────
    //
    // A slot is written at auction close, before the money moves. If the capture is then declined
    // — or permanently fails, or exhausts its retries — nothing touches the slot: the worker's
    // compensation is explicitly *"bookkeeping repair, not a product decision about what happens
    // next"* (`crates/worker/src/rail.rs`), and it only ever writes `ledger_entry` rows.
    //
    // So without this, a sale whose buyer was never charged reaches here with `release_state` of
    // `none` (or `released`, walked there by the escrow timer), its window long past, and a
    // `money.settled` still standing that `settled_credit` happily reads back. The transfer is
    // booked, `seller:{handle}` is DISCHARGED for money that never arrived, and the slot is
    // stamped `transfer_key` — which is write-once, so the sale can never be transferred again
    // even after the books are repaired.
    //
    // 🔑 **Why the gate is here and not in `settled_credit`.** The obvious fix is to have that
    // query ignore a `money.settled` whose `money.settle_reversed` followed it. That fixes ONE of
    // four lanes: `compensation_entries` only reverses a settle booked in the same effect set as
    // its capture, so the capture lane's settle (booked at close against a capture that died
    // hours earlier), the escrow lane's release-settle, and any retry-exhausted capture (which is
    // deliberately never compensated) all leave the settle standing with nothing to net against.
    // A netting predicate would turn one test green and retire the defect with three lanes open.
    //
    // The rail's own answer covers all four, and the precedent is one module away: the settlement
    // pass will not exchange contact details until `ever_now_rail_call.state = 'succeeded'` for the
    // same key, on the same reasoning its module doc gives — a slot alone is not settlement.
    //
    // `in_flight` is `Later`, not `Skip`: a merely slow capture must still converge on a payout.
    //
    // `seeded` passes, for the same reason the dispatcher lets it through: a seeded movement is
    // the demo corpus's own, it belongs to no provider, and refusing on it would park exactly the
    // work that arm exists to stop parking. The constants are used rather than the strings so a
    // rename is a compile error and not a gate that quietly matches nothing.
    match store::capture_rail_state(conn, capture_ref)
        .await?
        .as_deref()
    {
        Some(state)
            if state == ever_now_db::rail_calls::STATE_SUCCEEDED
                || state == ever_now_db::rail_calls::STATE_SEEDED => {}
        Some(state)
            if state == ever_now_db::rail_calls::STATE_IN_FLIGHT
                || state == ever_now_db::rail_calls::STATE_WAITING
                // Parked is UNKNOWN, not failed: a person may reconcile it as
                // captured, and the seller is then owed this transfer.
                || state == ever_now_db::rail_calls::STATE_PARKED =>
        {
            // Re-ask after the same guard again rather than picking a new interval: the seller is
            // owed nothing extra for the rail being slow, and a shorter retry would spin.
            return Ok(TransferDecision::Later {
                due: now + time::Duration::hours(guard_hours.max(1)),
            });
        }
        Some(state) => {
            return Ok(TransferDecision::Skip {
                why: format!(
                    "the capture that funds this sale is `{state}` at the rail, so there is \
                     nothing to pay out"
                ),
            });
        }
        // No call recorded at all. At this point — the refusal window plus the tier guard after
        // the sale, so 72 hours at tier 0 — that means the capture job has not run, which is a
        // stuck queue rather than a verdict.
        //
        // `Later`, NOT `Skip`, and the direction matters: a capture that was never ATTEMPTED is
        // not a capture that FAILED. Skipping would abandon a payout the seller may well be owed
        // the moment the queue recovers, and abandoning is the one thing a money decision cannot
        // take back. Re-asking costs one row per guard period — 72 hours at tier 0, so not a spin.
        None => {
            return Ok(TransferDecision::Later {
                due: now + time::Duration::hours(guard_hours.max(1)),
            });
        }
    }

    let Some(seller_net) = seller_net else {
        return Ok(TransferDecision::Skip {
            why: "no settle credited the seller for this capture; nothing to transfer".to_owned(),
        });
    };
    if !seller_net.is_positive() {
        return Ok(TransferDecision::Skip {
            why: format!("the seller's net is {seller_net}; nothing to transfer"),
        });
    }
    let key = format!("transfer:{}", slot.id);
    store::mark_transferred(conn, &slot.id, &key, now).await?;
    Ok(TransferDecision::Transfer(Placed {
        effects: Effects::none().money(ever_now_core::MoneyCommand::Transfer {
            payee: slot.pending.seller.clone(),
            amount: seller_net,
            source_capture: capture_ref.to_owned(),
            idempotency_key: key.clone(),
        }),
        response: json!({ "outcome": "transfer", "slot_id": slot.id, "key": key }),
    }))
}

/// One sold slot as a **billing block**: who traded, and the window they traded.
///
/// The read a surface needs when it attaches to a *completed* slot rather than to the money on it
/// — feedback (D5/D50) is the first. It carries no amount, so nothing built on it can move money
/// by accident, and it is the only thing this plugin exposes for that purpose: a consumer that
/// wanted the parties would otherwise reach for the escrow gate's row and get a charge with them.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn sold_block(
    conn: &mut PgConnection,
    slot_id: &str,
) -> Result<Option<store::SoldBlock>> {
    store::sold_block(conn, slot_id).await
}

/// A slot's public state — always carrying the server-authored release question (D40), so no
/// surface can drift the wording.
///
/// It names no buyer: the read takes no credential, and an account id is not a public fact (D86
/// consequence 1). The buyer reads their purchases signed in, and the seller their sales.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn slot_state(
    conn: &mut PgConnection,
    slot_id: &str,
) -> Result<Option<serde_json::Value>> {
    let Some(slot) = store::lock_slot(conn, slot_id).await? else {
        return Ok(None);
    };
    Ok(Some(json!({
        "slot_id": slot.id,
        "seller": slot.pending.seller,
        "amount_minor": slot.pending.amount.minor(),
        "currency": slot.pending.amount.currency().code(),
        "release_state": slot.release_state,
        "release_at": slot.release_at.map(engine::wire),
        "release_question": engine::release_question(&slot.pending.seller),
    })))
}
