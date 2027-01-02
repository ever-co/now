// SPDX-License-Identifier: Apache-2.0
//! The booking: a rail fact about a payment becomes (or fails to become) a purchase.
//!
//! Called with what the rail SAID when asked — never with what a delivery claimed — by the
//! notification handler and by the sweep alike. One transaction, serialised on the checkout row:
//!
//! 1. lock the checkout;
//! 2. decide from `(checkout.state, inspected.status)` — the state machine below;
//! 3. for a bookable payment: mint the account inside a savepoint, run the SAME engine path the
//!    direct lanes run, apply the effects, persist the instrument, stamp the terms, queue the
//!    sign-in mail, mark `booked` — or roll the savepoint back and refuse;
//! 4. commit.
//!
//! # Money never goes missing
//!
//! Any CAPTURED payment carrying our checkout id that is not the payment the checkout booked is
//! adopted and refunded in full; any HELD payment on a checkout that is not booked gets a void
//! job. `ignored` is reserved for objects that have no checkout at all. A captured payment on an
//! expired checkout, a second payment after the hosted fallback, a hold the sweep already
//! voided — each is money at the rail, and each is put on the books one way or the other.
//!
//! # The account is minted AFTER the engine says yes, in effect
//!
//! The mint happens inside a savepoint that is rolled back when the hold-lane engine refuses:
//! an account with no purchase behind it is the $0-SetupIntent case D93 rejected. The capture
//! lane keeps the account on refusal, because the refund's `payable:{payer}` needs one.

use ever_now_core::{EverNowError, JobSpec, Result};
use ever_now_payments_api::{Inspected, InspectedStatus};
use ever_now_plugin_activation::{ActivationRequest, MANIFEST as ACTIVATION, activate};
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_auction::pool::Settlement;
use ever_now_plugin_auction::{MANIFEST as AUCTION, service as auction, trial};
use ever_now_plugin_host::apply;
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST as RANKS, RankPolicy, place_claim};
use sqlx::{Acquire as _, PgConnection, PgPool};
use time::OffsetDateTime;
use tracing::{info, warn};

use crate::backend::{PayerIdentity, PayerInstrument};
use crate::store::{self, CheckoutRow, Kind, Lane};
use crate::{CheckoutDeps, VOID_JOB};

/// How many failed payment attempts one checkout may carry before its payment is cancelled.
///
/// The anti-card-testing control that the preparation limits cannot be: a single prepared
/// payment accepts repeated confirmations with different cards, so an attacker who is rate
/// limited to five checkouts an address still has five unlimited rigs. Three is generous for a
/// real buyer fixing a typo or trying a second card, and short enough that a rig is worthless.
pub const MAX_FAILED_PAYMENT_ATTEMPTS: i32 = 3;

/// How a refused payment is being unwound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A hold: the worker will release it at the rail.
    Voiding,
    /// A captured payment: adopted and being refunded in full.
    Refunding,
}

/// What the booking decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookingOutcome {
    /// The purchase is on the books.
    Booked {
        /// What it produced.
        domain_ref: String,
    },
    /// The engine (or an identity rule) said no after the payer paid.
    Refused {
        /// Why.
        reason: String,
        /// How the money is being unwound.
        disposition: Refusal,
    },
    /// The checkout was already booked; this fact confirms it.
    AlreadyBooked,
    /// A held payment was not completed, or failed; the buyer may retry on the same payment.
    Pending,
    /// Not now: the rail is still deciding, or the checkout is mid-fallback. Ask again later.
    Deferred(String),
    /// A fact about an object this deployment has no checkout for.
    Ignored(String),
    /// A fact this code will not act on without a human — recorded, never guessed.
    Parked(String),
    /// The checkout closed without a purchase (cancelled, expired, voided).
    Closed(String),
}

impl BookingOutcome {
    /// The stored token.
    #[must_use]
    pub fn token(&self) -> String {
        match self {
            Self::Booked { domain_ref } => format!("booked:{domain_ref}"),
            Self::Refused {
                reason,
                disposition,
            } => format!(
                "refused:{}:{reason}",
                match disposition {
                    Refusal::Voiding => "voiding",
                    Refusal::Refunding => "refunding",
                }
            ),
            Self::AlreadyBooked => "already-booked".to_owned(),
            Self::Pending => "pending".to_owned(),
            Self::Deferred(why) => format!("deferred:{why}"),
            Self::Ignored(why) => format!("ignored:{why}"),
            Self::Parked(why) => format!("parked:{why}"),
            Self::Closed(state) => format!("closed:{state}"),
        }
    }
}

/// Books (or refuses, or ignores) a payment the rail just described.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure — the caller answers the rail with a retry.
pub async fn book(
    pool: &PgPool,
    deps: &CheckoutDeps,
    checkout_id: &str,
    inspected: &Inspected,
    now: OffsetDateTime,
) -> Result<BookingOutcome> {
    let mut conn = pool.acquire().await.map_err(upstream)?;
    let mut tx = conn.begin().await.map_err(upstream)?;
    let Some(checkout) = store::lock(&mut tx, checkout_id).await? else {
        return Ok(BookingOutcome::Ignored("no-checkout".to_owned()));
    };
    let outcome = decide(&mut tx, deps, &checkout, inspected, now).await?;
    tx.commit().await.map_err(upstream)?;
    info!(
        checkout = checkout_id,
        outcome = outcome.token(),
        payment = inspected.reference.id,
        "checkout decided"
    );
    Ok(outcome)
}

/// The state machine, on a locked row.
async fn decide(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout: &CheckoutRow,
    inspected: &Inspected,
    now: OffsetDateTime,
) -> Result<BookingOutcome> {
    let same_payment = checkout.rail_ref.as_deref() == Some(inspected.reference.id.as_str());
    match checkout.state.as_str() {
        "pending" => open(tx, deps, checkout, inspected, same_payment, now).await,
        // The hosted fallback holds this row: nothing books until it either voids the element
        // payment and moves on, or finds it paid and steps back. A delivery that lands in the gap
        // is answered "later" so the rail redelivers; the sweep reverts a fallback that died.
        "superseding" => Ok(BookingOutcome::Deferred("superseding".to_owned())),
        _ => stray(tx, deps, checkout, inspected, same_payment, now).await,
    }
}

/// An open checkout: the payment either books it, or is not (yet) money.
async fn open(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout: &CheckoutRow,
    inspected: &Inspected,
    same_payment: bool,
    now: OffsetDateTime,
) -> Result<BookingOutcome> {
    match &inspected.status {
        InspectedStatus::Cancelled => {
            if !same_payment {
                return Ok(BookingOutcome::Ignored("superseded".to_owned()));
            }
            store::transition(tx, &checkout.id, &["pending"], "canceled", now).await?;
            Ok(BookingOutcome::Closed("canceled".to_owned()))
        }
        InspectedStatus::AwaitingPayer => Ok(BookingOutcome::Pending),
        InspectedStatus::Failed { reason } => {
            // Recorded as opaque text for the page; the buyer may try another instrument on the
            // same payment, so the checkout stays open. No account is minted on a failure.
            //
            // Up to a point. A prepared payment in `requires_payment_method` accepts an unlimited
            // number of confirmations with different cards, which makes ONE checkout a card-testing
            // rig on its own — the per-address and per-origin limits on PREPARATION do nothing
            // about it, because the attacker does not need a second checkout. So the attempts are
            // counted and the payment is cancelled at the rail past the cap.
            let attempts = store::record_failure(tx, &checkout.id, reason).await?;
            if attempts >= MAX_FAILED_PAYMENT_ATTEMPTS {
                warn!(
                    checkout = checkout.id,
                    attempts, "too many failed payment attempts; cancelling the payment"
                );
                store::mark_refused(
                    tx,
                    &checkout.id,
                    "refused",
                    "too-many-failed-attempts",
                    None,
                    None,
                    now,
                )
                .await?;
                enqueue_void(tx, deps, &checkout.id, &inspected.reference.id).await?;
                return Ok(BookingOutcome::Refused {
                    reason: "too-many-failed-attempts".to_owned(),
                    disposition: Refusal::Voiding,
                });
            }
            Ok(BookingOutcome::Pending)
        }
        InspectedStatus::Processing => Ok(BookingOutcome::Deferred("processing".to_owned())),
        InspectedStatus::Held => {
            if !matches!(checkout.kind, Kind::Bid | Kind::Purchase | Kind::Trial)
                || checkout.lane != Lane::Hold
            {
                return Ok(BookingOutcome::Parked(
                    "held-on-a-capture-lane-checkout".to_owned(),
                ));
            }
            purchase(tx, deps, checkout, inspected, now).await
        }
        InspectedStatus::Captured => {
            if checkout.lane == Lane::Hold {
                // Our hold was captured by someone other than the worker before it was booked.
                // Not a shape this code understands; a human reads the rail.
                return Ok(BookingOutcome::Parked(
                    "captured-before-booking-on-a-hold-lane-checkout".to_owned(),
                ));
            }
            purchase(tx, deps, checkout, inspected, now).await
        }
    }
}

/// A payment on a checkout that is no longer open: money is never dropped.
async fn stray(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout: &CheckoutRow,
    inspected: &Inspected,
    same_payment: bool,
    now: OffsetDateTime,
) -> Result<BookingOutcome> {
    let state = checkout.state.as_str();
    match &inspected.status {
        InspectedStatus::Captured => {
            // The booked checkout's own capture (the worker captured it at close, or adopted it):
            // the ledger already says so from the worker's own answer.
            if same_payment && matches!(state, "booked" | "refunding" | "refunded") {
                return Ok(BookingOutcome::AlreadyBooked);
            }
            // Anything else captured with our checkout id — a second payment, a payment on a
            // checkout the sweep expired — is adopted and returned in full.
            let reason = format!("captured-payment-on-{state}-checkout");
            refund_captured(tx, deps, checkout, inspected, &reason, now).await?;
            store::transition(
                tx,
                &checkout.id,
                &["refused", "voiding", "voided", "expired", "canceled"],
                "refunding",
                now,
            )
            .await?;
            Ok(BookingOutcome::Refused {
                reason,
                disposition: Refusal::Refunding,
            })
        }
        InspectedStatus::Held => {
            if same_payment && state == "booked" {
                return Ok(BookingOutcome::AlreadyBooked);
            }
            // A hold on a checkout that is not booked is released — by the worker, at the rail.
            enqueue_void(tx, deps, &checkout.id, &inspected.reference.id).await?;
            Ok(BookingOutcome::Deferred("void-enqueued".to_owned()))
        }
        InspectedStatus::Cancelled => {
            if !same_payment {
                return Ok(BookingOutcome::Ignored("superseded".to_owned()));
            }
            match state {
                "refused" | "voiding" => {
                    store::transition(tx, &checkout.id, &["refused", "voiding"], "voided", now)
                        .await?;
                    Ok(BookingOutcome::Closed("voided".to_owned()))
                }
                "booked" => {
                    warn!(
                        checkout = checkout.id,
                        "the booked payment was cancelled at the rail; the worker's adopt will \
                         park the movement and reverse the hold"
                    );
                    Ok(BookingOutcome::Parked("cancelled-after-booking".to_owned()))
                }
                other => Ok(BookingOutcome::Ignored(format!("cancelled-on-{other}"))),
            }
        }
        other => Ok(BookingOutcome::Ignored(format!(
            "{}-on-{state}",
            serde_json::to_value(other)
                .ok()
                .and_then(|v| v.get("state").and_then(|s| s.as_str()).map(str::to_owned))
                .unwrap_or_else(|| "status".to_owned())
        ))),
    }
}

/// Who a booking is for, once resolved.
struct Buyer {
    account: ever_now_auth::Account,
    created: bool,
}

/// Why the payer cannot become the account the purchase books under.
enum IdentityRefusal {
    Reason(String),
    Parked(String),
}

/// Resolves the account a payment books under, minting it when the checkout was signed out.
///
/// The address is the checkout's own record, never what the rail reports; a rail contact that
/// disagrees is parked. A signed-out checkout may only MINT: an address that already has an
/// account is refused, because an unverified email must not book onto somebody's existing
/// account (D86 would then reveal that person's address to a seller).
async fn resolve_buyer(
    tx: &mut PgConnection,
    checkout: &CheckoutRow,
    inspected: &Inspected,
) -> Result<std::result::Result<Buyer, IdentityRefusal>> {
    if let Some(contact) = inspected.payer_contact.as_deref()
        && ever_now_auth::normalise_email(contact) != checkout.buyer_email
    {
        return Ok(Err(IdentityRefusal::Parked("contact-mismatch".to_owned())));
    }
    if let Some(id) = checkout.account_id.as_deref() {
        return Ok(match ever_now_auth::account_by_id(tx, id).await? {
            Some(account) => Ok(Buyer {
                account,
                created: false,
            }),
            None => Err(IdentityRefusal::Parked("account-vanished".to_owned())),
        });
    }
    if ever_now_auth::account_by_email(tx, &checkout.buyer_email)
        .await?
        .is_some()
    {
        return Ok(Err(IdentityRefusal::Reason("account-exists".to_owned())));
    }
    let (account, created) =
        ever_now_auth::find_or_create_account(tx, &checkout.buyer_email).await?;
    Ok(Ok(Buyer { account, created }))
}

/// What the engine decided about a purchase.
enum Decision {
    Accepted {
        domain_ref: String,
        effects: ever_now_plugin_api::Effects,
        plugin: (
            ever_now_plugin_api::PluginId,
            &'static [ever_now_plugin_api::Capability],
        ),
    },
    Rejected(String),
}

/// An engine error that is a REFUSAL rather than a fault, or the error itself.
///
/// # Why this exists, and what it cost not to have it
///
/// `place_bid` answers a conflicting idempotency key with `EverNowError::Invalid`, and
/// `place_claim` has permanent refusals of its own. Propagated, those reach
/// `notifications::receive` as an `Err`, which answers the rail `500` and releases the delivery
/// claim — so the rail redelivers the same event for three days against a refusal that will never
/// become an acceptance, while the buyer's money sits held and the SWEEP (the mechanism that
/// would unwind it) is stopped by the same error on the same row.
///
/// Everything else in `book` is deliberately an OUTCOME. These two were the only paths that
/// escaped as errors, so they are classified here: what the caller could have got right is a
/// refusal (the money is unwound, the delivery is answered `200`), and what is storage, a race or
/// an arithmetic invariant stays an error and is retried.
fn permanent_refusal(error: EverNowError) -> Result<String> {
    match error {
        EverNowError::Invalid(why) | EverNowError::NotFound(why) | EverNowError::Forbidden(why) => {
            Ok(why)
        }
        other => Err(other),
    }
}

/// Runs the engine for the checkout's kind — the same path the direct lanes run.
async fn run_engine(
    tx: &mut PgConnection,
    checkout: &CheckoutRow,
    buyer: &mut Buyer,
    inspected: &Inspected,
    now: OffsetDateTime,
) -> Result<Decision> {
    let payment = inspected.reference.id.as_str();
    match checkout.kind {
        Kind::Bid => {
            let seller = checkout.seller.clone().unwrap_or_default();
            let placed = match auction::place_bid(
                tx,
                &seller,
                &BidRequest {
                    bidder: buyer.account.id.clone(),
                    amount: checkout.amount,
                    idempotency_key: checkout.idempotency_key.clone(),
                    rail_hold: Some(payment.to_owned()),
                    // The fee quoted at prepare, frozen (D115, FR-004): the buyer's month may
                    // have moved since, and the charge must be exactly what they were shown —
                    // the rail's payment was prepared for `checkout.charged` and nothing else.
                    buyer_fee: Some(checkout.fee),
                },
                now,
                &AuctionPolicy::defaults(),
            )
            .await
            {
                Ok(placed) => placed,
                Err(error) => return Ok(Decision::Rejected(permanent_refusal(error)?)),
            };
            let outcome = placed.response["outcome"].as_str().unwrap_or("");
            Ok(match outcome {
                "leading" | "won" => Decision::Accepted {
                    domain_ref: placed.response["auction"]
                        .as_str()
                        .or_else(|| placed.response["slot_id"].as_str())
                        .unwrap_or("")
                        .to_owned(),
                    effects: placed.effects,
                    plugin: (AUCTION.id, AUCTION.capabilities),
                },
                _ => Decision::Rejected(
                    placed.response["reason"]
                        .as_str()
                        .unwrap_or("rejected")
                        .to_owned(),
                ),
            })
        }
        Kind::Claim => claim_engine(tx, checkout, buyer, payment, now).await,
        Kind::Purchase => purchase_engine(tx, checkout, buyer, payment, now).await,
        Kind::Trial => trial_engine(tx, checkout, buyer, inspected, now).await,
        Kind::Activation => {
            if ever_now_auth::activated_at(tx, &buyer.account.id)
                .await?
                .is_some()
            {
                return Ok(Decision::Rejected("already-activated".to_owned()));
            }
            let effects = activate(&ActivationRequest {
                account: buyer.account.id.clone(),
                charged: checkout.charged,
                idempotency_key: checkout.idempotency_key.clone(),
                rail_ref: payment.to_owned(),
            });
            Ok(Decision::Accepted {
                domain_ref: buyer.account.id.clone(),
                effects,
                plugin: (ACTIVATION.id, ACTIVATION.capabilities),
            })
        }
    }
}

/// The purchase arm of [`run_engine`] (spec 037 FR-010, FR-013): the SAME `place_purchase` the
/// direct lane runs, with the quote this checkout froze — so the buyer is charged exactly what the
/// row says, whatever the seller has edited since — and the seller's concurrency read here, by the
/// composition, and handed in (FR-017).
async fn purchase_engine(
    tx: &mut PgConnection,
    checkout: &CheckoutRow,
    buyer: &Buyer,
    payment: &str,
    now: OffsetDateTime,
) -> Result<Decision> {
    let seller = checkout.seller.clone().unwrap_or_default();
    let frozen = crate::quote::frozen_purchase(
        checkout.purchase_quote.as_ref(),
        checkout.amount,
        checkout.fee,
    )?;
    let concurrency = ever_now_plugin_profiles::store::concurrency(tx, &seller).await?;
    let workspace = ever_now_auth::workspace::workspace_of_account(tx, &seller).await?;
    let placed = match auction::place_purchase(
        tx,
        &seller,
        &auction::Purchase {
            buyer: buyer.account.id.clone(),
            offer: frozen.offer.offer,
            idempotency_key: checkout.idempotency_key.clone(),
            rail_hold: Some(payment.to_owned()),
            frozen: Some(frozen),
        },
        now,
        &AuctionPolicy::defaults(),
        auction::SellerFacts {
            concurrency,
            workspace: workspace.as_deref(),
        },
    )
    .await
    {
        Ok(placed) => placed,
        Err(error) => return Ok(Decision::Rejected(permanent_refusal(error)?)),
    };
    Ok(match placed.response["outcome"].as_str() {
        Some("won") => Decision::Accepted {
            domain_ref: placed.response["slot_id"].as_str().unwrap_or("").to_owned(),
            effects: placed.effects,
            plugin: (AUCTION.id, AUCTION.capabilities),
        },
        _ => Decision::Rejected(
            placed.response["reason"]
                .as_str()
                .unwrap_or("rejected")
                .to_owned(),
        ),
    })
}

/// The trial arm of [`run_engine`] (spec 040 FR-014): the application is judged again under its
/// lock, the auction sells the slot, and the application is marked paid by it — one transaction, so
/// there is no paid application without a slot and no slot without one.
///
/// The application is locked before the listing, the order the seller's decision and cancellation take
/// them in.
async fn trial_engine(
    tx: &mut PgConnection,
    checkout: &CheckoutRow,
    buyer: &Buyer,
    inspected: &Inspected,
    now: OffsetDateTime,
) -> Result<Decision> {
    let id = checkout.trial_application_id.as_deref().unwrap_or_default();
    let application = ever_now_plugin_trials::store::lock(tx, id).await?;
    let Some(application) = application.filter(|one| one.buyer_account == buyer.account.id) else {
        return Ok(Decision::Rejected("no such trial application".to_owned()));
    };
    if let Some(refusal) = ever_now_plugin_trials::refuse_payment(&application, now) {
        return Ok(Decision::Rejected(refusal.sentence()));
    }
    let seller = application.seller_handle.clone();
    let start = match (
        application.start_basis.as_deref(),
        application.scheduled_start,
    ) {
        (Some("operator_slot"), Some(held)) => trial::TrialStart::Held(held),
        _ => trial::TrialStart::Queue,
    };
    let sale = trial::TrialSale {
        application_id: application.id.clone(),
        buyer: buyer.account.id.clone(),
        length: time::Duration::hours(i64::from(application.hours)),
        settlement: application
            .valid_days
            .map_or(Settlement::Block, |days| Settlement::Pool {
                validity_days: i32::from(days),
            }),
        // The charge is the one the checkout froze from the approval, which nothing can change.
        fee: checkout.charged,
        start,
        idempotency_key: checkout.idempotency_key.clone(),
        rail_ref: Some(inspected.reference.id.clone()),
        risk: risk_of(inspected),
    };
    let concurrency = ever_now_plugin_profiles::store::concurrency(tx, &seller).await?;
    let workspace = ever_now_auth::workspace::workspace_of_account(tx, &seller).await?;
    let facts = auction::SellerFacts {
        concurrency,
        workspace: workspace.as_deref(),
    };
    let placed = match trial::place_trial(tx, &seller, &sale, now, facts).await {
        Ok(placed) => placed,
        Err(error) => return Ok(Decision::Rejected(permanent_refusal(error)?)),
    };
    if placed.response["outcome"] != "won" {
        let reason = placed.response["reason"].as_str().unwrap_or("rejected");
        return Ok(Decision::Rejected(reason.to_owned()));
    }
    let slot_id = placed.response["slot_id"].as_str().unwrap_or("").to_owned();
    let starts_at = ever_now_plugin_auction::store::slot_start(tx, &slot_id).await?;
    ever_now_plugin_trials::paid(tx, &application, &slot_id, starts_at, now).await?;
    Ok(Decision::Accepted {
        domain_ref: slot_id,
        effects: placed.effects,
        plugin: (AUCTION.id, AUCTION.capabilities),
    })
}

/// What the rail says about the card, as `time.slot_won.risk` carries it (spec 040 FR-018). The
/// digest is the rail's own, under this deployment's pepper, and never the rail's identifier.
fn risk_of(inspected: &Inspected) -> serde_json::Value {
    let risk = inspected.risk.clone().unwrap_or_default();
    serde_json::json!({
        "radar_outcome": risk.level,
        "card_country": risk.card_country,
        "card_fingerprint_hash": inspected.instrument_identity,
    })
}

/// The claim arm of [`run_engine`]: the handle, the board rule under the seller's lock, then
/// the same `place_claim` the direct lane runs.
async fn claim_engine(
    tx: &mut PgConnection,
    checkout: &CheckoutRow,
    buyer: &mut Buyer,
    payment: &str,
    now: OffsetDateTime,
) -> Result<Decision> {
    let Some(handle) = resolve_handle(tx, checkout, buyer).await? else {
        return Ok(Decision::Rejected("handle-unavailable".to_owned()));
    };
    let market = checkout.market.clone().unwrap_or_default();
    // The board rule, judged again: the intent judged the seller as they were when the sheet
    // opened, and a kind can change before the payment lands — a card-less seller who prepared a
    // `human` claim may since have declared `team`, staff may have corrected the kind, or a second
    // intent for the other board may have booked first and made this seller what its board says.
    // Refused like any engine refusal, so the money is unwound the way its status demands.
    //
    // Under the seller's lock, which the card's writers take too, so the facts read here cannot
    // change between this judgement and the claim this transaction places.
    crate::seller_kind::hold(tx, &handle).await?;
    if let Some(refused) = crate::seller_kind::board_refusal(tx, &handle, &market).await? {
        return Ok(Decision::Rejected(refused));
    }
    let request = ClaimRequest {
        seller: handle.clone(),
        // The BUYER's account, not the handle: this is the identity the capture and the settle
        // post against, and the rail parks a movement whose payer is not one. The bid arm of
        // `run_engine` has always threaded `buyer.account.id` for exactly this reason.
        payer: buyer.account.id.clone(),
        tag: checkout.tag.clone().unwrap_or_default(),
        locale: checkout.locale.clone(),
        market,
        amount: checkout.amount,
        idempotency_key: checkout.idempotency_key.clone(),
        rail_ref: Some(payment.to_owned()),
    };
    let claimed = match place_claim(tx, &request, now, &RankPolicy::defaults()).await {
        Ok(claimed) => claimed,
        Err(error) => return Ok(Decision::Rejected(permanent_refusal(error)?)),
    };
    Ok(match claimed.response["outcome"].as_str() {
        Some("claimed") => Decision::Accepted {
            domain_ref: format!(
                "board:{}/{}/{}/{}",
                request.tag,
                request.locale,
                request.market,
                claimed.response["day"].as_str().unwrap_or("")
            ),
            effects: claimed.effects,
            plugin: (RANKS.id, RANKS.capabilities),
        },
        _ => Decision::Rejected(
            claimed.response["reason"]
                .as_str()
                .unwrap_or("rejected")
                .to_owned(),
        ),
    })
}

/// The handle a claim books under: the account's own, or the one the checkout asked for when
/// the account has none yet. A mismatch is a refusal — rank must never be bought for a handle
/// other than the one paid for.
async fn resolve_handle(
    tx: &mut PgConnection,
    checkout: &CheckoutRow,
    buyer: &mut Buyer,
) -> Result<Option<String>> {
    match (&buyer.account.handle, &checkout.handle) {
        (Some(held), Some(wanted)) if held != wanted => Ok(None),
        (Some(held), _) => Ok(Some(held.clone())),
        (None, Some(wanted)) => {
            match ever_now_auth::claim_handle(tx, &buyer.account.id, wanted).await {
                Ok(()) => {
                    buyer.account.handle = Some(wanted.clone());
                    Ok(Some(wanted.clone()))
                }
                Err(EverNowError::Invalid(_)) => Ok(None),
                Err(other) => Err(other),
            }
        }
        (None, None) => Ok(None),
    }
}

/// A payment that can book: the account, the engine, the effects — inside a savepoint.
async fn purchase(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout: &CheckoutRow,
    inspected: &Inspected,
    now: OffsetDateTime,
) -> Result<BookingOutcome> {
    if inspected.amount != checkout.charged {
        return Ok(BookingOutcome::Parked(format!(
            "amount-mismatch:{}-vs-{}",
            inspected.amount, checkout.charged
        )));
    }
    let captured = matches!(inspected.status, InspectedStatus::Captured);

    let mut sp = tx.begin().await.map_err(upstream)?;
    let mut buyer = match resolve_buyer(&mut sp, checkout, inspected).await? {
        Ok(buyer) => buyer,
        Err(IdentityRefusal::Parked(why)) => {
            sp.rollback().await.map_err(upstream)?;
            return Ok(BookingOutcome::Parked(why));
        }
        Err(IdentityRefusal::Reason(reason)) => {
            sp.rollback().await.map_err(upstream)?;
            return refuse(tx, deps, checkout, inspected, &reason, now).await;
        }
    };
    let decision = run_engine(&mut sp, checkout, &mut buyer, inspected, now).await?;
    match decision {
        Decision::Rejected(reason) => {
            // Hold lane: nothing was taken, so nothing minted may stand — the savepoint drops the
            // account (D93: no account without money behind it). Capture lane: the money moved,
            // the refund needs a payer, the account stays.
            if captured {
                sp.commit().await.map_err(upstream)?;
            } else {
                sp.rollback().await.map_err(upstream)?;
            }
            refuse(tx, deps, checkout, inspected, &reason, now).await
        }
        Decision::Accepted {
            domain_ref,
            effects,
            plugin,
        } => {
            // The sale event's cross-plugin facts, in the same savepoint as the sale (spec 033), and
            // the checkout's `ref` (FR-009).
            let effects = crate::sale_facts::fill(&mut sp, effects).await?;
            let effects =
                crate::sale_facts::with_engagement_ref(effects, checkout.engagement_ref.as_deref());
            apply(&mut sp, plugin.0, plugin.1, &deps.scope, &effects).await?;
            finish_purchase(&mut sp, deps, checkout, inspected, &buyer, &domain_ref, now).await?;
            sp.commit().await.map_err(upstream)?;
            Ok(BookingOutcome::Booked { domain_ref })
        }
    }
}

/// After the engine accepted: the instrument and mandate, the activation stamp, the sign-in
/// mail, and the row's transition — all inside the booking's savepoint.
async fn finish_purchase(
    sp: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout: &CheckoutRow,
    inspected: &Inspected,
    buyer: &Buyer,
    domain_ref: &str,
    now: OffsetDateTime,
) -> Result<()> {
    // The rail's payer object and instrument, under the account (D93: the mandate is captured
    // at the first purchase — the payment carried the off-session setup and the terms were
    // accepted at this checkout).
    let position = inspected.payer.clone().or_else(|| {
        checkout
            .rail_payer
            .clone()
            .map(|id| ever_now_payments_api::RailRef::new(deps.scope.rail.clone(), id))
    });
    if let Some(position) = &position {
        deps.backend
            .remember_payer(
                sp,
                &deps.scope.platform_entity,
                PayerIdentity::Account(&buyer.account.id),
                position,
                // The card behind the instrument travels with it. The rail reported both on the
                // one inspection that told us the money landed, and this is the only moment they
                // are in hand together; a `None` identity here is the rail declining to say, never
                // a statement that this card is a new one.
                inspected
                    .instrument
                    .as_ref()
                    .map(|reference| PayerInstrument {
                        reference,
                        identity: inspected.instrument_identity.as_deref(),
                    }),
                Some(now),
            )
            .await?;
    }
    // D93: ANY first successful purchase activates the account.
    ever_now_auth::mark_activated(sp, &buyer.account.id, &checkout.tos_version, now).await?;

    // The person has a way in. The mail must not be able to fail the booking: a sixth link in
    // fifteen minutes is refused by the rate limit, and that refusal is not a reason to lose a
    // paid purchase — it is a reason to say "no link" on the return page.
    let signin_link_sent = if buyer.created {
        let mut mail = sp.begin().await.map_err(upstream)?;
        let login_url = format!("{}/login/verify", deps.web_url);
        let address = buyer.account.email.as_deref().unwrap_or_default();
        match ever_now_auth::issue_login(&mut mail, address, &login_url, now).await {
            Ok(_) => {
                mail.commit().await.map_err(upstream)?;
                true
            }
            Err(error) => {
                warn!(checkout = checkout.id, %error, "sign-in link not queued; the booking stands");
                mail.rollback().await.map_err(upstream)?;
                false
            }
        }
    } else {
        false
    };

    let booked = store::mark_booked(
        sp,
        &checkout.id,
        &store::Booked {
            domain_ref,
            account_id: &buyer.account.id,
            account_created: buyer.created,
            signin_link_sent,
            rail_ref: Some(&inspected.reference.id),
        },
        now,
    )
    .await?;
    if !booked {
        return Err(EverNowError::conflict(format!(
            "checkout `{}` moved out of pending while its booking was being written",
            checkout.id
        )));
    }
    Ok(())
}

/// The engine said no after the payer paid: unwind the money the way its status demands.
async fn refuse(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout: &CheckoutRow,
    inspected: &Inspected,
    reason: &str,
    now: OffsetDateTime,
) -> Result<BookingOutcome> {
    if matches!(inspected.status, InspectedStatus::Captured) {
        let refund_movement = refund_captured(tx, deps, checkout, inspected, reason, now).await?;
        store::mark_refused(
            tx,
            &checkout.id,
            "refunding",
            reason,
            None,
            Some(&refund_movement),
            now,
        )
        .await?;
        return Ok(BookingOutcome::Refused {
            reason: reason.to_owned(),
            disposition: Refusal::Refunding,
        });
    }
    store::mark_refused(tx, &checkout.id, "refused", reason, None, None, now).await?;
    enqueue_void(tx, deps, &checkout.id, &inspected.reference.id).await?;
    Ok(BookingOutcome::Refused {
        reason: reason.to_owned(),
        disposition: Refusal::Voiding,
    })
}

/// Books a captured payment that will not become a purchase: adopt the capture, refund all of
/// it, under the plugin the checkout's kind belongs to. Returns the refund's movement key, which
/// is how the worker later says "that refund settled" back to this row.
async fn refund_captured(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout: &CheckoutRow,
    inspected: &Inspected,
    reason: &str,
    now: OffsetDateTime,
) -> Result<String> {
    // The obligation needs a payer account. The checkout's, or the address's existing account,
    // or — the money was taken from this address's card — one minted for it.
    let payer = match checkout.account_id.clone() {
        Some(id) => id,
        None => match ever_now_auth::account_by_email(tx, &checkout.buyer_email).await? {
            Some(account) => account.id,
            None => {
                ever_now_auth::find_or_create_account(tx, &checkout.buyer_email)
                    .await?
                    .0
                    .id
            }
        },
    };
    let payment = inspected.reference.id.as_str();
    let (effects, keys, plugin) = match checkout.kind {
        // A purchase and a trial are the auction plugin's sales, so their prepaid refunds are the
        // auction's too.
        Kind::Bid | Kind::Purchase | Kind::Trial => {
            let (effects, keys) = ever_now_plugin_auction::engine::refuse_prepaid(
                &payer,
                inspected.amount,
                &checkout.idempotency_key,
                payment,
                payment,
            );
            (
                effects,
                (keys.capture_key, keys.refund_key),
                (AUCTION.id, AUCTION.capabilities),
            )
        }
        Kind::Claim => {
            let (effects, keys) = ever_now_plugin_ranks::refuse_prepaid(
                &payer,
                inspected.amount,
                &checkout.idempotency_key,
                payment,
                payment,
            );
            (
                effects,
                (keys.capture_key, keys.refund_key),
                (RANKS.id, RANKS.capabilities),
            )
        }
        Kind::Activation => {
            let effects = ever_now_plugin_activation::refuse_prepaid(&ActivationRequest {
                account: payer.clone(),
                charged: inspected.amount,
                idempotency_key: format!("{}:{payment}", checkout.idempotency_key),
                rail_ref: payment.to_owned(),
            });
            let stem = format!("{}:{payment}", checkout.idempotency_key);
            (
                effects,
                (
                    format!("activation:{stem}:prepaid-capture"),
                    format!("activation:{stem}:refuse-refund"),
                ),
                (ACTIVATION.id, ACTIVATION.capabilities),
            )
        }
    };
    apply(tx, plugin.0, plugin.1, &deps.scope, &effects).await?;
    // The refund entry's reference is `{capture_id}:{idempotency_key}`, qualified by the plugin
    // — the same composition the applier and the dispatcher use.
    let movement = ever_now_db::rail_calls::movement_key(
        "money.refund_committed",
        &format!("{}:{}:{}", plugin.0, keys.0, keys.1),
    );
    store::mark_refused(
        tx,
        &checkout.id,
        "refunding",
        reason,
        Some(&payer),
        Some(&movement),
        now,
    )
    .await?;
    Ok(movement)
}

/// Queues the worker's void of a hold, once per payment.
async fn enqueue_void(
    tx: &mut PgConnection,
    deps: &CheckoutDeps,
    checkout_id: &str,
    payment: &str,
) -> Result<()> {
    ever_now_db::enqueue_job_once(
        tx,
        &JobSpec::now(
            VOID_JOB,
            serde_json::json!({
                "checkout_id": checkout_id,
                "rail_ref": payment,
                "entity": deps.scope.platform_entity.as_str(),
            }),
        ),
        &format!("{VOID_JOB}:{payment}"),
    )
    .await
    .map_err(upstream)?;
    Ok(())
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}
