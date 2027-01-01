// SPDX-License-Identifier: Apache-2.0
//! The rail dispatcher: the job handler that actually moves money.
//!
//! # Why it exists
//!
//! The payment contract describes this pipeline:
//!
//! ```text
//! plugin proposes MoneyCommand -> apply() ledgers it + enqueues a job -> THIS -> dyn PaymentRail
//! ```
//!
//! `apply()` posts the entry and enqueues a job; this handler is the arrow that reaches the rail.
//! Without it a buyer who refused a slot would get a refund booked in the ledger, recorded on the
//! slot and mailed about — and their card would be credited nothing, while `refunds:pending` grew
//! by one full charge that nothing would ever clear.
//!
//! # Three phases, and why the boundaries are where they are
//!
//! 1. **Own committed transaction.** Resolve the prerequisite the operation needs (a refund needs
//!    its capture), then write `ever_now_rail_call` as in-flight and *commit*. The record of a
//!    movement about to be attempted must outlive the process attempting it, or a worker that dies
//!    mid-call leaves a state indistinguishable from one that never started.
//! 2. **The network call, with no transaction open.** A rail call inside a transaction holds locks
//!    for the duration of somebody else's outage. The contract says so in its first paragraph.
//! 3. **One transaction.** The rail's answer, the outcome command if there is one, and the job's
//!    completion commit together — the same all-or-nothing rule the rest of the worker uses.
//!
//! # Safety rests on two independent idempotencies, never one
//!
//! The rail dedupes on the key we send (the ledger entry's ULID, byte-identical on every retry),
//! and the ledger dedupes on `(kind, reference)`. Either alone has a window; both together do not.
//! Two workers racing after a five-minute reclaim is therefore survivable rather than a
//! double payment: the rail replays its original answer, and the second outcome posting is a
//! ledger replay.

use std::sync::Arc;

use ever_now_checkout::CheckoutBackend;
use ever_now_core::{AccountId, MoneyCommand, PlatformEntity, Rail};
use ever_now_db::rail_calls;
use ever_now_payments_api::{
    AuthorizeRequest, CaptureRequest, IdempotencyKey, PayeeRef, PayerRef, PaymentRail,
    PayoutRequest, RailError, RailEvent, RailEventKind, RailRef, RefundRequest, RefundStatus,
    ReleaseRequest, TransferRequest,
};
use ever_now_plugin_host::MoneyScope;
use sqlx::{Acquire, PgPool};
use time::OffsetDateTime;
use tracing::{info, warn};

use crate::JobFailure;
use crate::{payout_events, refund_events};

/// How many times one movement may be attempted before it stops and waits for a human.
///
/// **Provisional.** This number decides how long a real rail outage is absorbed before somebody is
/// paged, and that is an operations judgement rather than an engineering one — flagged for the
/// owner, deliberately not invented here. Eight attempts on the backoff ladder in
/// `ever-now-db::backoff_seconds` spans roughly twenty minutes.
pub const MAX_ATTEMPTS: i32 = 8;

/// What the worker was told to do, recovered from the job payload.
///
/// The `MoneyCommand` travels verbatim rather than as a summary: the payer a `RefundFailed` must
/// restore, and the hold a capture consumes, exist nowhere else by the time the job runs.
struct Dispatch {
    command: MoneyCommand,
    /// The same command as JSON, kept so the `ever_now_rail_call` row can be self-sufficient for the
    /// webhook path without re-serialising (and risking a different shape than the one dispatched).
    command_json: serde_json::Value,
    entry_id: i64,
    entry_ulid: String,
    movement_key: String,
    entity: PlatformEntity,
    rail: Rail,
    plugin: String,
    /// Immutable ledger entries to reverse if the provider gives a definitive negative answer.
    compensation_entries: Vec<(i64, String)>,
}

impl Dispatch {
    fn as_new_call<'a>(&'a self, key: &'a IdempotencyKey) -> rail_calls::NewRailCall<'a> {
        rail_calls::NewRailCall {
            movement_key: &self.movement_key,
            entry_id: self.entry_id,
            entry_ulid: &self.entry_ulid,
            op: self.command.rail_op().as_str(),
            rail: self.rail.as_str(),
            plugin: &self.plugin,
            command: &self.command_json,
            idempotency_key: key.as_str(),
        }
    }
}

fn field<'a>(payload: &'a serde_json::Value, name: &str) -> Result<&'a str, JobFailure> {
    payload
        .get(name)
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| {
            // A malformed payload cannot become well-formed by waiting, so this parks rather than
            // retries: a job that retries forever on a shape bug is a queue that fills with poison
            // while every dashboard shows work in progress.
            JobFailure::Park(format!(
                "money.rail payload has no string `{name}` — this job cannot be interpreted and \
                 retrying will not change that"
            ))
        })
}

impl Dispatch {
    fn parse(payload: &serde_json::Value) -> Result<Self, JobFailure> {
        let command_json = payload
            .get("command")
            .ok_or_else(|| JobFailure::Park("money.rail payload carries no `command`".to_owned()))?
            .clone();
        let command: MoneyCommand =
            serde_json::from_value(command_json.clone()).map_err(|error| {
                JobFailure::Park(format!("money.rail `command` does not parse: {error}"))
            })?;
        let entry_id = payload
            .get("entry_id")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| {
                JobFailure::Park("money.rail payload has no integer `entry_id`".to_owned())
            })?;
        let compensation_entries = payload
            .get("compensation_entries")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| {
                JobFailure::Park(
                    "money.rail payload has no `compensation_entries`; dispatching it could leave \
                     optimistic ledger money in force after a terminal provider refusal"
                        .to_owned(),
                )
            })?
            .iter()
            .map(|entry| {
                let id = entry
                    .get("entry_id")
                    .and_then(serde_json::Value::as_i64)
                    .filter(|id| *id > 0)
                    .ok_or_else(|| {
                        JobFailure::Park(
                            "money.rail compensation entry has no positive integer `entry_id`"
                                .to_owned(),
                        )
                    })?;
                let kind = entry
                    .get("source_kind")
                    .and_then(serde_json::Value::as_str)
                    .filter(|kind| !kind.is_empty())
                    .ok_or_else(|| {
                        JobFailure::Park(
                            "money.rail compensation entry has no `source_kind`".to_owned(),
                        )
                    })?;
                Ok((id, kind.to_owned()))
            })
            .collect::<Result<Vec<_>, JobFailure>>()?;
        if !compensation_entries
            .iter()
            .any(|(candidate, _)| *candidate == entry_id)
        {
            return Err(JobFailure::Park(format!(
                "money.rail compensation set does not contain its own ledger entry {entry_id}"
            )));
        }
        Ok(Self {
            command,
            command_json,
            entry_id,
            entry_ulid: field(payload, "entry_ulid")?.to_owned(),
            movement_key: field(payload, "movement_key")?.to_owned(),
            entity: PlatformEntity::new(field(payload, "entity")?)
                .map_err(|error| JobFailure::Park(format!("money.rail `entity`: {error}")))?,
            rail: Rail::new(field(payload, "rail")?)
                .map_err(|error| JobFailure::Park(format!("money.rail `rail`: {error}")))?,
            plugin: field(payload, "plugin")?.to_owned(),
            compensation_entries,
        })
    }
}

/// The movement this one is built on, where it has one.
///
/// A refund names the capture it returns; a release and a capture-from-hold name the hold. Those
/// names are **Ever Now's** references, not the rail's — `Refund.capture_id` is literally the string
/// the auction minted for the capture and handed back as `money_ref` — so recovering the rail's
/// own handle means going through `ever_now_rail_call`, which is exactly the index it exists to be.
///
/// Returning the ledger `kind` alongside the reference is not optional: `money.hold` references an
/// idempotency key while `money.hold_released` references a hold id, and only the kind separates
/// them.
fn prerequisite(command: &MoneyCommand) -> Option<(&'static str, &str)> {
    match command {
        MoneyCommand::Refund { capture_id, .. } => Some(("money.captured", capture_id)),
        MoneyCommand::ReleaseHold { hold_id, .. } => Some(("money.hold", hold_id)),
        MoneyCommand::Capture {
            hold_id: Some(hold),
            ..
        } => Some(("money.hold", hold)),
        MoneyCommand::Transfer { source_capture, .. } => Some(("money.captured", source_capture)),
        _ => None,
    }
}

/// Turns Ever Now's payer string into the contract's payer.
///
/// # Why a guest is refused rather than coerced
///
/// With `EVER_NOW_REQUIRE_AUTH=0` a bidder is free text supplied in the request body, and `AccountId`
/// is a ULID. There is no honest conversion. Coercing one — minting an id, or hashing the string —
/// would attach real money to an account nobody owns, and the rail would accept it. Refusing is
/// loud and reversible; inventing an identity for a payment is neither.
///
/// This affects `authorize`, `capture`, `transfer` and `payout` only. A refund and a release carry
/// no payer at all in the contract, so the buyer who is owed money back is never blocked by it.
fn account(value: &str, role: &str) -> Result<AccountId, JobFailure> {
    AccountId::from_string(value).map_err(|_| {
        JobFailure::Park(format!(
            "the {role} on this movement is `{value}`, which is not an account id — it is a \
             body-supplied guest name. A rail-bound movement cannot be attributed to it, and \
             inventing an account to carry real money is worse than refusing. Either the deployment \
             sets EVER_NOW_REQUIRE_AUTH=1, or guest money lanes must be closed at the API."
        ))
    })
}

/// The outcome command a rail answer owes the ledger, if any.
///
/// Most successful calls owe **nothing**: the entry was already booked at apply time, and the
/// rail's answer only confirms what the books already say. Posting a second entry would double it.
/// Only a refund resolves in two steps, and only because the money genuinely lands later.
enum Outcome {
    /// Record the handle; the ledger is already correct.
    RecordOnly(Option<RailRef>),
    /// Record the handle and post this command as the originating plugin.
    Post(Option<RailRef>, Box<MoneyCommand>),
}

/// Derives the reference halves of a refund resolution so that every delivery of one fact collapses.
///
/// `RefundSettled`/`RefundFailed` are mapped to `{refund_id}:{idempotency_key}`. Both halves are
/// derived from facts, not minted: the rail's handle and the ledger ULID of the refund movement. A
/// webhook and a reconciler describing the same settlement therefore produce the same reference and
/// the second is a ledger replay rather than a second discharge.
fn resolution_keys(rail_ref: &RailRef, entry_ulid: &str) -> (String, String) {
    (rail_ref.id.clone(), entry_ulid.to_owned())
}

/// Calls the rail. **No transaction is open here** — see the module docs.
#[allow(
    clippy::too_many_lines,
    reason = "six rail operations in one match; splitting them hides the one-to-one mapping that \
              makes this reviewable against the contract's lifecycle table"
)]
async fn call_rail(
    rail: &Arc<dyn PaymentRail>,
    dispatch: &Dispatch,
    prerequisite_ref: Option<RailRef>,
    payee_resolved: Option<Result<PayeeRef, RailError>>,
    key: IdempotencyKey,
) -> Result<Outcome, RailError> {
    let entity = dispatch.entity.clone();
    match &dispatch.command {
        MoneyCommand::Hold {
            payer,
            amount,
            rail_hold,
            ..
        } => {
            let hold = rail
                .authorize(AuthorizeRequest {
                    entity,
                    payer: payer_ref(payer)?,
                    amount: *amount,
                    hold_until: None,
                    idempotency_key: key,
                    // A checkout already placed this hold in the buyer's browser: ADOPT it —
                    // retrieve, verify held-for-this-amount, record — never mint a second one.
                    existing_hold: rail_hold
                        .as_deref()
                        .map(|id| RailRef::new(dispatch.rail.clone(), id)),
                })
                .await?;
            Ok(Outcome::RecordOnly(Some(hold.reference)))
        }
        MoneyCommand::Capture {
            payer,
            amount,
            rail_ref,
            ..
        } => {
            let capture = rail
                .capture(CaptureRequest {
                    entity,
                    hold: prerequisite_ref,
                    payer: payer_ref(payer)?,
                    amount: *amount,
                    idempotency_key: key,
                    // A checkout's payment: capture it if still held, adopt it if the rail
                    // already captured it. Never a fresh charge against the instrument.
                    existing: rail_ref
                        .as_deref()
                        .map(|id| RailRef::new(dispatch.rail.clone(), id)),
                })
                .await?;
            Ok(Outcome::RecordOnly(Some(capture.reference)))
        }
        MoneyCommand::ReleaseHold { amount, .. } => {
            // A release with no resolved hold reference is a caller bug, not a rail call: the
            // contract has no way to express "release something I cannot name".
            let hold = prerequisite_ref.ok_or_else(|| RailError::Permanent {
                message: "release reached the rail with no hold reference resolved".to_owned(),
            })?;
            rail.release(ReleaseRequest {
                entity,
                hold,
                amount: *amount,
                idempotency_key: key,
            })
            .await?;
            Ok(Outcome::RecordOnly(None))
        }
        MoneyCommand::Refund { amount, payer, .. } => {
            let capture = prerequisite_ref.ok_or_else(|| RailError::Permanent {
                message: "refund reached the rail with no capture reference resolved".to_owned(),
            })?;
            let refund = rail
                .refund(RefundRequest {
                    entity,
                    capture,
                    amount: *amount,
                    idempotency_key: key,
                })
                .await?;
            let (refund_id, resolution_key) =
                resolution_keys(&refund.reference, &dispatch.entry_ulid);
            // A rejected refund is a SUCCESSFUL call in a terminal state, never a `RailError`.
            // Treating it as an error would retry against an instrument that will refuse for ever
            // while the ledger went on claiming the buyer had been repaid.
            let command = match &refund.status {
                RefundStatus::Pending => None,
                RefundStatus::Settled => Some(MoneyCommand::RefundSettled {
                    refund_id,
                    amount: refund.amount,
                    idempotency_key: resolution_key,
                }),
                RefundStatus::Failed { .. } => Some(MoneyCommand::RefundFailed {
                    refund_id,
                    amount: refund.amount,
                    payer: payer.clone(),
                    idempotency_key: resolution_key,
                }),
            };
            Ok(command.map_or_else(
                || Outcome::RecordOnly(Some(refund.reference.clone())),
                |command| Outcome::Post(Some(refund.reference.clone()), Box::new(command)),
            ))
        }
        MoneyCommand::Transfer {
            payee,
            amount,
            source_capture,
            ..
        } => {
            let source = prerequisite_ref.map_or_else(
                || {
                    Err(RailError::Permanent {
                        message: format!(
                            "transfer names source capture `{source_capture}`, which has no \
                             resolved rail reference"
                        ),
                    })
                },
                Ok,
            )?;
            let transfer = rail
                .transfer(TransferRequest {
                    entity,
                    payee: payee_resolved.unwrap_or_else(|| payee_ref(payee))?,
                    amount: *amount,
                    source_capture: source,
                    idempotency_key: key,
                })
                .await?;
            Ok(Outcome::RecordOnly(Some(transfer.reference)))
        }
        MoneyCommand::Payout { payee, amount, .. } => {
            let payout = rail
                .payout(PayoutRequest {
                    entity,
                    payee: payee_resolved.unwrap_or_else(|| payee_ref(payee))?,
                    amount: *amount,
                    idempotency_key: key,
                })
                .await?;
            Ok(Outcome::RecordOnly(Some(payout.reference)))
        }
        // Unreachable by construction: only rail-bound commands are enqueued, and `rail_op()`
        // decides that exhaustively one tier down. Permanent rather than retryable, because if it
        // ever fires the classification and the dispatcher disagree and no amount of waiting fixes
        // that.
        other => Err(RailError::Permanent {
            message: format!("{other:?} is not a rail-bound command but was dispatched as one"),
        }),
    }
}

/// A payer the rail can be asked about, or a refusal shaped as a rail error.
///
/// The `JobFailure` from [`account`] cannot cross into [`call_rail`]'s error type, so the refusal
/// is re-shaped as `Permanent` — which parks the job, which is the same outcome by a different
/// road, and keeps the reason in `last_error` where an operator reads it.
fn payer_ref(payer: &str) -> Result<PayerRef, RailError> {
    Ok(PayerRef {
        account: guest_guard(payer, "payer")?,
        // Which saved instrument to reuse is a rail-side question this codebase cannot answer yet:
        // nothing stores one. The fake never reads it; Stripe will, and that is the moment the
        // field has to be filled rather than now.
        instrument: None,
    })
}

fn payee_ref(payee: &str) -> Result<PayeeRef, RailError> {
    Ok(PayeeRef {
        account: guest_guard(payee, "payee")?,
        position: None,
    })
}

/// The payee of a transfer or payout, with the position its payouts go to (spec 034 FR-029).
///
/// # Why this runs in phase one
///
/// The auction books a seller's transfer to `seller:{handle}`, and the rail pays an ACCOUNT at a
/// receiving POSITION. Both are database facts — the account behind the handle, and the position
/// its workspace routed it to or its own payee row — so they are read here, inside the first
/// transaction, never across the network call. A workspace-owned seller account has no payee of
/// its own: without its route it would have nowhere to be paid, and with it thirty accounts are
/// paid at the one connected account their workspace attached.
///
/// A payee that names no account keeps exactly the refusal [`payee_ref`] gives, so phase two
/// reports it as before. With no checkout backend (a deployment with no payout surface) the
/// position stays unresolved and the rail answers from its own configuration, as it always did.
///
/// # A workspace-owned account with no route waits
///
/// It has no payee of its own, so with no route there is nowhere to pay it — and sending the
/// movement on would fail permanently at the rail, compensate, and leave the sale's write-once
/// `transfer_key` stamped so it could never be paid. So the job is released for retry instead:
/// the money stays owed, and the first pass after its workspace routes the account pays it.
async fn resolve_payee(
    conn: &mut sqlx::PgConnection,
    payees: Option<&dyn CheckoutBackend>,
    entity: &PlatformEntity,
    payee: &str,
) -> Result<Result<PayeeRef, RailError>, JobFailure> {
    let by_id = AccountId::from_string(payee).is_ok();
    let holder: Option<(String, Option<String>)> = if by_id {
        sqlx::query_as("SELECT id, workspace_id FROM account WHERE id = $1")
    } else {
        sqlx::query_as("SELECT id, workspace_id FROM account WHERE handle = $1")
    }
    .bind(payee)
    .fetch_optional(&mut *conn)
    .await
    .map_err(retryable)?;
    let (account_id, workspace) = match holder {
        Some(found) => found,
        None if by_id => (payee.to_owned(), None),
        None => return Ok(payee_ref(payee)),
    };
    let account = match guest_guard(&account_id, "payee") {
        Ok(account) => account,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let position = match payees {
        Some(backend) => backend
            .payout_position(conn, entity, &account_id)
            .await
            .map_err(retryable)?,
        None => None,
    };
    if payees.is_some() && position.is_none() && workspace.is_some() {
        return Err(JobFailure::Retry(format!(
            "seller account `{account_id}` belongs to a workspace and has no payout route yet; \
             the payment waits until the workspace routes it to a payee"
        )));
    }
    Ok(Ok(PayeeRef { account, position }))
}

fn guest_guard(value: &str, role: &str) -> Result<AccountId, RailError> {
    account(value, role).map_err(|failure| RailError::Permanent {
        message: failure.message().to_owned(),
    })
}

/// Everything phase two needs, once phase one has committed.
struct Cleared {
    call: ever_now_db::RailCallRow,
    prerequisite_ref: Option<RailRef>,
    /// The payee of a transfer or payout as the rail must be told it, resolved in phase one —
    /// or the refusal [`payee_ref`] would have given, kept for phase two to report unchanged.
    payee: Option<Result<PayeeRef, RailError>>,
    key: IdempotencyKey,
}

/// What phase one decided.
enum Prepared {
    /// Call the rail: the prerequisite (if any) is a real movement that really reached it.
    Call(Box<Cleared>),
    /// The movement this one is built on exists **only in a seeded corpus**, so this one does too.
    ///
    /// Already recorded as [`rail_calls::STATE_SEEDED`] and already completed, in one transaction —
    /// see [`settle_within_seed_corpus`]. The string is the sentence to log.
    WithinSeedCorpus(String),
}

/// Refuses a movement this database already has a terminal or ambiguous answer for.
///
/// Runs before the prerequisite is resolved and before `begin` can increment anything, because
/// both decisions turn on the attempt count as it stands right now.
///
/// # Errors
/// [`JobFailure::Park`] when the movement is ambiguously in flight at the cap (recorded as parked,
/// committed here) or already terminal.
async fn guard_already_recorded(
    tx: &mut sqlx::PgConnection,
    dispatch: &Dispatch,
    job_id: i64,
) -> Result<(), JobFailure> {
    let Some(existing) = rail_calls::find(&mut *tx, &dispatch.movement_key)
        .await
        .map_err(retryable)?
    else {
        return Ok(());
    };

    // A process may die after issuing the final allowed provider call and before recording its
    // answer. `in_flight` at the cap is therefore ambiguous: never issue attempt MAX+1 and never
    // auto-reverse money the provider may have accepted. Park the durable call at the exact cap
    // for reconciliation before `begin` can increment it.
    if existing.state == rail_calls::STATE_IN_FLIGHT && existing.attempts >= MAX_ATTEMPTS {
        let reason = format!(
            "movement `{}` is still in-flight after {} attempts; the final provider outcome is \
             ambiguous, so refusing attempt {} and parking for reconciliation",
            dispatch.movement_key,
            existing.attempts,
            existing.attempts.saturating_add(1)
        );
        rail_calls::finish(
            &mut *tx,
            &dispatch.movement_key,
            rail_calls::STATE_PARKED,
            None,
            Some(&reason),
        )
        .await
        .map_err(retryable)?;
        return Err(JobFailure::Park(reason));
    }

    // A terminal negative answer remains terminal when somebody deliberately presents the job
    // again. Do NOT call the rail again, and do NOT mark the job completed: `completed_at` means
    // the requested movement happened, while declined/failed means it did not. Turning a second
    // inspection into success is exactly the parked-vs-completed ambiguity D95 forbids — and
    // `seeded` is terminal for the same reason: it is not a success to be re-earned.
    if existing.state != rail_calls::STATE_IN_FLIGHT && existing.state != rail_calls::STATE_WAITING
    {
        return Err(JobFailure::Park(format!(
            "job {job_id} for movement `{}` already has terminal rail state `{}`; preserving it as \
             PARKED and refusing to relabel the movement completed",
            dispatch.movement_key, existing.state
        )));
    }
    Ok(())
}

/// Phase one: resolve the prerequisite, record the attempt, commit.
///
/// Everything here is in one transaction that **commits before the network call**, so the fact
/// that a movement was attempted outlives the process attempting it.
///
/// # Errors
/// [`JobFailure::Retry`] on a storage fault or an unresolved prerequisite; [`JobFailure::Park`]
/// when a prerequisite has failed to resolve within the attempt cap.
async fn prepare(
    pool: &PgPool,
    dispatch: &Dispatch,
    job_id: i64,
    payees: Option<&dyn CheckoutBackend>,
) -> Result<Prepared, JobFailure> {
    let mut conn = pool.acquire().await.map_err(retryable)?;
    let mut tx = conn.begin().await.map_err(retryable)?;

    if let Err(failure) = guard_already_recorded(&mut tx, dispatch, job_id).await {
        // The ambiguous-cap refusal writes its parked state INTO this transaction and must outlive
        // the refusal, or the next attempt reads the same ambiguity and issues attempt MAX+1. The
        // already-terminal path writes nothing, so this commits an empty transaction there.
        tx.commit().await.map_err(retryable)?;
        return Err(failure);
    }

    let key = IdempotencyKey::scoped(&dispatch.rail, &dispatch.entry_ulid);
    let prerequisite_ref = match prerequisite(&dispatch.command) {
        None => None,
        Some((kind, ever_now_reference)) => {
            let needed = rail_calls::movement_key(
                kind,
                &format!("{}:{}", dispatch.plugin, ever_now_reference),
            );
            // A refund reads its capture FOR SHARE: a late decline of that capture takes the row
            // FOR UPDATE, so the two are decided one after the other — the decline sees the refund
            // recorded, or the refund sees the capture declined — never both against the same
            // capture (review: decline vs refund-job race).
            let found = if matches!(dispatch.command, MoneyCommand::Refund { .. }) {
                rail_calls::find_for_share(&mut tx, &needed).await
            } else {
                rail_calls::find(&mut tx, &needed).await
            };
            match found.map_err(retryable)? {
                Some(row) if row.state == rail_calls::STATE_SUCCEEDED => {
                    let prerequisite_rail = Rail::new(&row.rail).map_err(|error| {
                        JobFailure::Park(format!(
                            "prerequisite movement `{needed}` records invalid rail `{}`: {error}",
                            row.rail
                        ))
                    })?;
                    if prerequisite_rail != dispatch.rail {
                        return Err(JobFailure::Park(format!(
                            "prerequisite movement `{needed}` reached rail `{prerequisite_rail}`, \
                             but dependent movement `{}` is bound to `{}`; refusing to relabel an \
                             opaque provider handle across rails",
                            dispatch.movement_key, dispatch.rail
                        )));
                    }
                    let id = row.rail_ref.ok_or_else(|| {
                        JobFailure::Park(format!(
                            "prerequisite movement `{needed}` is marked succeeded but has no rail \
                             handle; refusing to turn a capture-from-hold into an outright charge \
                             or send a dependent movement blind"
                        ))
                    })?;
                    Some(RailRef::new(prerequisite_rail, id))
                }
                // The movement this one consumes exists only in a seeded corpus. Sending this one
                // to a provider is not merely pointless, it is impossible: the hold it names was
                // never placed anywhere, so every attempt is refused and the job parks. Settle it
                // inside the corpus instead — see [`settle_within_seed_corpus`] for why that is
                // honest rather than a silenced failure.
                //
                // The rail is deliberately NOT compared here, unlike the succeeded arm above. That
                // comparison exists to stop one provider's opaque handle being replayed at another;
                // a seed handle is ours on both sides of the boundary, belongs to no provider, and
                // refusing on it would park exactly the work this arm exists to stop parking.
                Some(row) if row.state == rail_calls::STATE_SEEDED => {
                    let reason =
                        settle_within_seed_corpus(&mut tx, dispatch, job_id, &needed, &row).await?;
                    tx.commit().await.map_err(retryable)?;
                    return Ok(Prepared::WithinSeedCorpus(reason));
                }
                other => {
                    let failure =
                        park_or_wait(&mut tx, dispatch, &key, &needed, other.as_ref()).await?;
                    tx.commit().await.map_err(retryable)?;
                    return Err(failure);
                }
            }
        }
    };

    let payee = match &dispatch.command {
        MoneyCommand::Transfer { payee, .. } | MoneyCommand::Payout { payee, .. } => {
            Some(resolve_payee(&mut tx, payees, &dispatch.entity, payee).await?)
        }
        _ => None,
    };

    let call = rail_calls::begin(&mut tx, dispatch.as_new_call(&key))
        .await
        .map_err(retryable)?;
    // The destination is the one the FIRST attempt named, whatever the route says now: a retry
    // under the same idempotency key must be the same request (see `pin_payee_position`).
    let payee = match payee {
        Some(Ok(PayeeRef {
            account,
            position: Some(position),
        })) => {
            let pinned =
                rail_calls::pin_payee_position(&mut tx, &dispatch.movement_key, &position.id)
                    .await
                    .map_err(retryable)?;
            Some(Ok(PayeeRef {
                account,
                position: Some(RailRef::new(position.rail.clone(), pinned)),
            }))
        }
        other => other,
    };
    tx.commit().await.map_err(retryable)?;

    if call.attempts > MAX_ATTEMPTS {
        return Err(JobFailure::Park(format!(
            "movement `{}` has been attempted {} times without a terminal answer; stopping so a \
             human can look rather than calling the rail again",
            dispatch.movement_key, call.attempts
        )));
    }

    Ok(Prepared::Call(Box::new(Cleared {
        call,
        prerequisite_ref,
        payee,
        key,
    })))
}

/// Closes out a movement whose prerequisite exists only in a seeded corpus — no provider call, in
/// the caller's transaction, terminal.
///
/// # Why this is not a silenced failure
///
/// D95 §Q17 permits a retry to be made terminal **only if the terminal state is itself observable
/// and never renders, counts or exports as success**. Both halves are held here. The movement is
/// recorded as [`rail_calls::STATE_SEEDED`] — a state no report of rail activity counts, because
/// `succeeded` is the word those reports match on — carrying a handle that begins with
/// `SEED_HANDLE_PREFIX` and a `last_error` sentence naming the seeded prerequisite. And the
/// *ledger* is untouched: the entry was booked at apply time and a successful capture owes it
/// nothing further, so nothing here posts money, reverses money, or claims a provider moved any.
///
/// # Why two independent markers are required
///
/// The prerequisite must be in the seeded state **and** carry a seeded handle. `record_seeded` is
/// the only writer that can *originate* either — it never overwrites an existing row, and only
/// `seed-market` calls it — so a real movement cannot reach this function. Requiring both facts
/// means one mis-set column still cannot buy a free settlement.
///
/// This function itself is the *other* writer of both, on the dependent movement below. That is
/// propagation, not origination: it runs only once the prerequisite already carries the pair, so
/// it can extend a seeded chain but never start one. Reading the first paragraph as "nothing else
/// ever writes the state" would be wrong, and would make the next reader mistrust the argument
/// when they find this call.
///
/// The dependent movement is recorded and the job is completed in the **caller's** transaction, so
/// a process that dies here leaves neither half: a seeded row with an unfinished job would be
/// re-presented, hit the already-terminal guard in [`prepare`], and park — reintroducing exactly
/// the noise this exists to remove.
async fn settle_within_seed_corpus(
    tx: &mut sqlx::PgConnection,
    dispatch: &Dispatch,
    job_id: i64,
    needed: &str,
    prerequisite: &ever_now_db::RailCallRow,
) -> Result<String, JobFailure> {
    let handle = prerequisite
        .rail_ref
        .as_deref()
        .filter(|handle| rail_calls::is_seed_handle(handle))
        .ok_or_else(|| {
            JobFailure::Park(format!(
                "prerequisite movement `{needed}` is marked `{}` but its rail handle is {:?}, which \
                 is not a seed handle. Refusing to settle `{}` without a provider call on the \
                 strength of one column: a seeded movement must say so in its state AND its handle.",
                rail_calls::STATE_SEEDED,
                prerequisite.rail_ref,
                dispatch.movement_key
            ))
        })?;

    let reason = format!(
        "movement `{}` consumes `{needed}`, which exists only in a seeded corpus (rail handle \
         `{handle}`). Settled inside the corpus: no provider was called, and this is recorded as \
         `{}` — never as a rail success.",
        dispatch.movement_key,
        rail_calls::STATE_SEEDED
    );

    // `begin` then `finish`, the same two steps every other terminal outcome uses. `begin` also
    // carries a movement already recorded as `waiting` forward to a terminal state, which
    // `record_seeded`'s insert-only writer deliberately cannot do.
    let key = IdempotencyKey::scoped(&dispatch.rail, &dispatch.entry_ulid);
    rail_calls::begin(&mut *tx, dispatch.as_new_call(&key))
        .await
        .map_err(retryable)?;
    rail_calls::finish(
        &mut *tx,
        &dispatch.movement_key,
        rail_calls::STATE_SEEDED,
        Some(&rail_calls::seed_handle(&dispatch.entry_ulid)),
        Some(&reason),
    )
    .await
    .map_err(retryable)?;
    ever_now_db::complete_job(&mut *tx, job_id)
        .await
        .map_err(retryable)?;
    Ok(reason)
}

/// Records a movement as waiting on its prerequisite, and decides whether to wait again or stop.
///
/// The prerequisite's own job is ahead of this one in the queue, so waiting normally converges —
/// but it waits under the **same attempt cap**, because "waiting for something imminent" and
/// "waiting for something that will never arrive" are indistinguishable from here, and without a
/// cap the second is an infinite silent loop.
async fn park_or_wait(
    tx: &mut sqlx::PgConnection,
    dispatch: &Dispatch,
    key: &IdempotencyKey,
    needed: &str,
    found: Option<&ever_now_db::RailCallRow>,
) -> Result<JobFailure, JobFailure> {
    let state = found.map_or_else(
        || "never attempted".to_owned(),
        |row| format!("state `{}`", row.state),
    );
    let row = rail_calls::begin(&mut *tx, dispatch.as_new_call(key))
        .await
        .map_err(retryable)?;
    let reason = format!(
        "movement `{}` needs `{needed}` to have reached the rail first; it is {state}",
        dispatch.movement_key
    );
    rail_calls::finish(
        &mut *tx,
        &dispatch.movement_key,
        rail_calls::STATE_WAITING,
        None,
        Some(&reason),
    )
    .await
    .map_err(retryable)?;

    // A capture refused FOR GOOD will never reach the rail: a refund or transfer built on it is
    // parked at once — so its optimistic entry is reversed now (`dispatch`
    // compensates a pre-call park), instead of standing on top of the decline's own reversal for
    // eight attempts and crediting the buyer twice meanwhile.
    let refused_for_good = needed.starts_with("money.captured|")
        && found.is_some_and(|row| {
            matches!(
                row.state.as_str(),
                rail_calls::STATE_DECLINED | rail_calls::STATE_FAILED_PERMANENT
            )
        });
    Ok(if refused_for_good {
        JobFailure::Park(format!(
            "{reason}: the capture it is built on was refused for good, so it never will"
        ))
    } else if row.attempts >= MAX_ATTEMPTS {
        JobFailure::Park(format!(
            "{reason} — giving up after {} attempts. The prerequisite movement has not resolved, \
             so this one must not be sent blind.",
            row.attempts
        ))
    } else {
        JobFailure::Retry(reason)
    })
}

/// Runs one `money.rail` job end to end.
///
/// Owns its own transactions — including the job's completion — because the phase boundaries are
/// the point and a caller-supplied transaction would span the network call.
///
/// # Errors
/// [`JobFailure::Retry`] when the condition is expected to clear (a storage fault, a
/// [`RailError::Retryable`], a prerequisite still in flight); [`JobFailure::Park`] when nothing
/// about waiting helps — a decline, a permanent rail failure, a malformed payload, or the attempt
/// cap.
// `allow`, not `expect`: after the notifications, seed and storage lanes merged (develop 9004868)
// the function fell under the lint's threshold and the expectation became unfulfilled — a hard
// error under `-D warnings` that turned develop and the promote PR red. The reason still stands
// for the day it grows again.
#[allow(
    clippy::too_many_lines,
    reason = "the four phases of a dispatch — prepare, call with no transaction open, record, \
              publish — are one story, and the property this function HAS is what is not inside \
              a transaction. Splitting it would hide exactly that."
)]
pub async fn dispatch(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &Arc<dyn PaymentRail>,
    payees: Option<&dyn CheckoutBackend>,
    job: (i64, Option<OffsetDateTime>),
    payload: &serde_json::Value,
) -> Result<Dispatched, JobFailure> {
    let (job_id, claim) = job;
    let dispatch = Dispatch::parse(payload)?;

    // A movement enqueued for one rail must never be replayed against another. The idempotency key
    // is namespaced by rail precisely so a switch cannot silently create a second movement, and
    // this is the check that makes the namespace mean something instead of merely existing.
    if dispatch.rail != *rail.rail() {
        return Err(JobFailure::Park(format!(
            "movement `{}` was booked for rail `{}` and this worker is wired to `{}` — refusing to \
             replay it against a rail that never saw it",
            dispatch.movement_key,
            dispatch.rail,
            rail.rail()
        )));
    }

    // ── Phase 1: resolve, record, commit ─────────────────────────────────────
    let cleared = match prepare(pool, &dispatch, job_id, payees).await {
        Ok(Prepared::Call(cleared)) => cleared,
        // Recorded and completed inside `prepare`'s own transaction; nothing is owed at a rail and
        // nothing more is owed to the ledger. Logged at info, not debug: a seeded environment must
        // be able to show WHY its money never leaves, in the same place a parked job would show.
        Ok(Prepared::WithinSeedCorpus(reason)) => {
            info!(
                job = job_id,
                movement = dispatch.movement_key,
                op = dispatch.command.rail_op().as_str(),
                "{reason}"
            );
            return Ok(Dispatched::Completed);
        }
        Err(JobFailure::Park(reason)) => {
            // Every Park from prepare occurs before the provider call: an unusable prerequisite,
            // an exhausted wait, or an already-terminal movement. The optimistic entry therefore
            // cannot remain in force. Reversal is idempotent, so a deliberately re-presented
            // terminal job safely replays the same compensation rather than posting it twice.
            let mut conn = pool.acquire().await.map_err(retryable)?;
            let ambiguous_retry_exhaustion = rail_calls::find(&mut conn, &dispatch.movement_key)
                .await
                .map_err(retryable)?
                .is_some_and(|call| call.state == rail_calls::STATE_PARKED);
            drop(conn);
            if !ambiguous_retry_exhaustion {
                compensate_before_call(pool, &dispatch)
                    .await
                    .map_err(|error| {
                        JobFailure::Park(format!(
                            "{reason}; exact pre-provider compensation also failed: {error:?}"
                        ))
                    })?;
            }
            return Err(JobFailure::Park(reason));
        }
        Err(other) => return Err(other),
    };
    let Cleared {
        call,
        prerequisite_ref,
        payee,
        key,
    } = *cleared;

    // ── Phase 2: the call, with NO transaction open ──────────────────────────
    let answer = call_rail(rail, &dispatch, prerequisite_ref, payee, key).await;

    // ── Phase 3: record the answer, post the outcome, complete — atomically ──
    let mut conn = pool.acquire().await.map_err(retryable)?;

    let outcome = match answer {
        Ok(outcome) => outcome,
        Err(error) => {
            return record_failure(&mut conn, &dispatch, &call, error)
                .await
                .map(|()| Dispatched::Completed);
        }
    };

    let (rail_ref, command) = match outcome {
        Outcome::RecordOnly(reference) => (reference, None),
        Outcome::Post(reference, command) => (reference, Some(command)),
    };

    refuse_second_rail_object(&mut conn, &dispatch, &call, rail_ref.as_ref(), job_id).await?;

    let mut tx = conn.begin().await.map_err(retryable)?;
    // Only a call still open is recorded as succeeded. A run slow enough to have its claim taken
    // over may come back after the takeover already recorded the same answer (the rail replays it
    // under the one idempotency key) and published its events: this run then writes nothing.
    if !rail_calls::finish_open(
        &mut tx,
        &dispatch.movement_key,
        rail_calls::STATE_SUCCEEDED,
        rail_ref.as_ref().map(|r| r.id.as_str()),
    )
    .await
    .map_err(retryable)?
    {
        tx.rollback().await.map_err(retryable)?;
        warn!(
            job = job_id,
            movement = dispatch.movement_key,
            "the rail call was already recorded by the worker that took this job over; rolled back"
        );
        return Ok(Dispatched::Superseded);
    }

    // The refund has left: what the rail answered decides what is told (spec 033).
    // Published in THIS transaction so the fact cannot exist without the state that justifies
    // it, and so a rollback takes both.
    let command = if matches!(dispatch.command, MoneyCommand::Refund { .. }) {
        tell_refund(&mut tx, &dispatch, command, job_id).await?
    } else {
        command
    };

    if let Some(command) = command {
        post_outcome(&mut tx, scope, &dispatch.plugin, &command).await?;
    }
    // The transfer reached the payee's connected account: `payout.paid` (spec 033 FR-016), in the
    // transaction that records it, so no payout is announced that the rail did not accept.
    if let Some(payout) = payout_events::transferred(
        &mut tx,
        &dispatch.plugin,
        dispatch.entry_id,
        &dispatch.entity,
        &dispatch.command,
    )
    .await
    .map_err(retryable)?
    {
        payout_events::publish(&mut tx, &payout)
            .await
            .map_err(retryable)?;
    }
    // A sale's capture has landed: its block's start (and end) jobs, if they have come due and are
    // waiting on this answer, run now rather than at their next recheck
    // — in this transaction, so the answer and the nudge commit together.
    if let MoneyCommand::Capture {
        idempotency_key, ..
    } = &dispatch.command
        && dispatch.plugin == ever_now_plugin_auction::MANIFEST.id.as_str()
    {
        pull_block_jobs_forward(&mut tx, idempotency_key)
            .await
            .map_err(retryable)?;
    }

    // Completed only under the claim this run was handed: a takeover's run is the one that counts,
    // and this one's whole transaction — the answer, the ledger outcome, `payout.paid`, the refund
    // copies — rolls back (the same discipline as every other job).
    if !ever_now_db::complete_claimed_job(&mut tx, job_id, claim)
        .await
        .map_err(retryable)?
    {
        tx.rollback().await.map_err(retryable)?;
        warn!(
            job = job_id,
            movement = dispatch.movement_key,
            "the rail job's claim was taken over mid-run; rolled back and left to that worker"
        );
        return Ok(Dispatched::Superseded);
    }
    tx.commit().await.map_err(retryable)?;

    info!(
        job = job_id,
        movement = dispatch.movement_key,
        op = dispatch.command.rail_op().as_str(),
        "rail movement completed"
    );
    Ok(Dispatched::Completed)
}

/// What one rail dispatch came to when it did not fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dispatched {
    /// The movement is recorded and the job completed (or, for a seeded movement, recorded as
    /// seeded and completed).
    Completed,
    /// The job's claim was taken over while this run was at the rail; it wrote nothing.
    Superseded,
}

/// The UPDATE that makes a sale's waiting block jobs due now (see [`pull_block_jobs_forward`]):
/// `$1` the capture, `$2` whether the block has started, `$3` whether it has ended.
///
/// The kinds are spelled out rather than bound, and the unfinished-job predicate is stated exactly
/// as the partial index `ever_now_job_block_capture` states it (core migration
/// `20261031130000_job_block_capture_index`), so the planner can prove the index applies — a bound
/// array of kinds cannot be, and the UPDATE read every unfinished job in the queue on every capture
/// (spec 033). Public so a test can hold the statement and the index together.
pub const PULL_BLOCK_JOBS_FORWARD: &str = "UPDATE ever_now_job SET run_at = now()
  WHERE kind IN ('slot.started', 'slot.ended') AND completed_at IS NULL AND parked_at IS NULL
    AND payload->>'capture_ref' = $1
    AND claimed_at IS NULL AND run_at > now()
    AND ((kind = 'slot.started' AND $2) OR (kind = 'slot.ended' AND $3))";

/// Makes the `slot.started` / `slot.ended` jobs of the sale captured as `capture_ref` due now, when
/// their block's own instant has already passed — the jobs a capture still in flight put back to
/// a later recheck. A block whose instant is still ahead is left alone: its job already waits for
/// exactly that instant, and pulling it forward would only have it put itself back.
///
/// # The claim that races this commit — late by a minute, never lost
///
/// Only an UNCLAIMED job is pulled. A worker can claim the start job (its own committed
/// transaction) while this one — which records the capture's success — has not committed yet. That
/// worker's handler then reads the capture as still in flight, and puts the job back to its next
/// recheck: the start is announced a minute or more late, at that recheck, and never lost, because
/// the recheck reads the success this transaction committed. The other order cannot lose it either:
/// this UPDATE row-locks the job, a claim skips locked rows (`FOR UPDATE SKIP LOCKED`), and after
/// the commit the job is due and unclaimed.
///
/// The auction plugin's sale facts are read through its own store; the queue is the worker's.
async fn pull_block_jobs_forward(
    tx: &mut sqlx::PgConnection,
    capture_ref: &str,
) -> Result<(), ever_now_core::EverNowError> {
    debug_assert_eq!(ever_now_plugin_auction::engine::STARTED_JOB, "slot.started");
    debug_assert_eq!(ever_now_plugin_auction::engine::ENDED_JOB, "slot.ended");
    let Some((start, end)) =
        ever_now_plugin_auction::store::window_by_capture(&mut *tx, capture_ref).await?
    else {
        return Ok(());
    };
    let now = ever_now_plugin_auction::store::db_clock(&mut *tx).await?;
    if start > now && end > now {
        return Ok(());
    }
    sqlx::query(PULL_BLOCK_JOBS_FORWARD)
        .bind(capture_ref)
        .bind(start <= now)
        .bind(end <= now)
        .execute(&mut *tx)
        .await
        .map_err(|error| ever_now_core::EverNowError::Upstream {
            service: "postgres".to_owned(),
            message: error.to_string(),
        })?;
    Ok(())
}

/// A sale's capture DEFINITIVELY declined: the block's end job — the one place a sale is voided and
/// cancelled, exactly once — is made due now, in the caller's transaction, so the decline and the
/// nudge commit together (spec 033). When that job has already COMPLETED — it
/// ran while the capture was still unanswered and gave up at the refusal window's close, which an
/// outage can stretch past — a new one is queued, due now: without it the block
/// was never voided, its buyer's dashboard said "Booked", and it counted as sold time.
///
/// Not a sale's capture (another plugin's, or not a capture): nothing to do.
async fn decline_known(
    tx: &mut sqlx::PgConnection,
    dispatch: &Dispatch,
) -> Result<(), sqlx::Error> {
    let MoneyCommand::Capture {
        idempotency_key: capture_ref,
        ..
    } = &dispatch.command
    else {
        return Ok(());
    };
    if dispatch.plugin != ever_now_plugin_auction::MANIFEST.id.as_str() {
        return Ok(());
    }
    // The slot's row lock first — the lock the end job takes before it decides.
    // Without it an end job giving up at this moment could complete after this looked and saw
    // it unfinished, and the decline would queue nothing: the block was never voided.
    sqlx::query("SELECT 1 FROM p_auction.slot WHERE capture_ref = $1 FOR UPDATE")
        .bind(capture_ref)
        .execute(&mut *tx)
        .await?;
    sqlx::query(PULL_BLOCK_JOBS_FORWARD)
        .bind(capture_ref)
        .bind(false)
        .bind(true)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO ever_now_job (kind, payload, run_at)
         SELECT $1, jsonb_build_object('capture_ref', $2::TEXT), now()
          WHERE EXISTS (SELECT 1 FROM p_auction.slot WHERE capture_ref = $2)
            AND NOT EXISTS (SELECT 1 FROM ever_now_job
                             WHERE kind = $1 AND payload->>'capture_ref' = $2
                               AND completed_at IS NULL AND parked_at IS NULL)",
    )
    .bind(ever_now_plugin_auction::engine::ENDED_JOB)
    .bind(capture_ref)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

/// What a person found when they asked the payment provider about a PARKED capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureAnswer {
    /// The provider took the money; this is its handle for the charge.
    Succeeded {
        /// The provider's reference, e.g. a payment intent id.
        rail_ref: String,
    },
    /// The provider refused the charge, or it failed for good.
    Declined {
        /// Why, as the provider put it — for the record, never for logic.
        reason: String,
    },
}

/// A refund that names this capture as the movement it returns, and has not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingRefund {
    /// Its `money.rail` job.
    pub job_id: i64,
    /// Its movement key.
    pub movement_key: String,
    /// Whether its job has PARKED (it will not run again by itself) rather than waiting to retry.
    pub parked: bool,
}

/// What a parked sale capture IS, for the person about to reconcile it: printed before anything
/// is written, and the slot id is what `--confirm` must repeat (spec 033).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkedCapture {
    /// The capture's movement key.
    pub movement_key: String,
    /// The sold slot.
    pub slot_id: String,
    /// The buyer's account.
    pub buyer: String,
    /// The seller's handle.
    pub seller: String,
    /// What the buyer was charged, in minor units.
    pub charged_minor: i64,
    /// Its currency.
    pub currency: String,
    /// The slot's release gate.
    pub release_state: String,
    /// The rail the capture was booked for.
    pub rail: String,
    /// The provider's handle, if one was recorded before the call parked.
    pub rail_ref: Option<String>,
    /// What a `--declined` could NOT repair: a release already booked, a settle outside the
    /// capture's compensation set. Empty when a decline repairs everything.
    pub decline_gaps: Vec<String>,
    /// Refunds that stopped behind this capture.
    pub waiting_refunds: Vec<WaitingRefund>,
}

/// The facts of a parked sale capture, read without writing anything — what
/// `ever-now-admin reconcile-capture` prints first.
///
/// # Errors
/// A sentence when the movement is not a parked capture of a sale, or on a storage failure.
pub async fn describe_parked_capture(
    pool: &PgPool,
    movement_key: &str,
) -> Result<ParkedCapture, String> {
    let mut conn = pool.acquire().await.map_err(|error| error.to_string())?;
    let mut tx = conn.begin().await.map_err(|error| error.to_string())?;
    let described = parked_capture(&mut tx, movement_key, false).await?;
    tx.rollback().await.map_err(|error| error.to_string())?;
    Ok(described.0)
}

/// The parked capture `movement_key`, its job, and the parsed dispatch — each row locked when
/// `lock` (rail call, then slot, then job: the order the dispatcher's decline takes them).
async fn parked_capture(
    tx: &mut sqlx::PgConnection,
    movement_key: &str,
    lock: bool,
) -> Result<(ParkedCapture, i64, Dispatch), String> {
    let lock_clause = if lock { " FOR UPDATE" } else { "" };
    let call: Option<(String, String, String, String, Option<String>)> =
        sqlx::query_as(sqlx::AssertSqlSafe(format!(
            "SELECT state, op, plugin, rail, rail_ref FROM ever_now_rail_call
              WHERE movement_key = $1{lock_clause}"
        )))
        .bind(movement_key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|error| error.to_string())?;
    let Some((state, op, plugin, rail, rail_ref)) = call else {
        return Err(format!("no rail call is recorded as `{movement_key}`"));
    };
    if state != rail_calls::STATE_PARKED {
        return Err(format!(
            "`{movement_key}` is `{state}`, not parked; only a parked call is reconciled by hand, \
             and nothing was written"
        ));
    }
    if op != "capture" || plugin != ever_now_plugin_auction::MANIFEST.id.as_str() {
        return Err(format!(
            "`{movement_key}` is a `{op}` of plugin `{plugin}`; this command reconciles a sale's \
             capture, and nothing was written"
        ));
    }
    let capture_ref = movement_key
        .strip_prefix(&ever_now_plugin_auction::engine::capture_movement_key(""))
        .ok_or_else(|| format!("`{movement_key}` is not a sale capture's movement key"))?;
    let slot: Option<SlotFacts> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT id, buyer, seller, amount_minor, charged_minor, currency, release_state
               FROM p_auction.slot WHERE capture_ref = $1{lock_clause}"
    )))
    .bind(capture_ref)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    let Some((slot_id, buyer, seller, amount, charged, currency, release_state)) = slot else {
        return Err(format!("no sold slot names capture `{capture_ref}`"));
    };
    // Only a job that is PARKED and that no worker holds: a job a worker is running is not one a
    // person may resolve under it (spec 033).
    let job: Option<(i64, serde_json::Value)> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT id, payload FROM ever_now_job
          WHERE kind = $1 AND payload->>'movement_key' = $2
            AND completed_at IS NULL AND parked_at IS NOT NULL AND claimed_at IS NULL
          ORDER BY id DESC LIMIT 1{lock_clause}"
    )))
    .bind(ever_now_plugin_host::RAIL_JOB_KIND)
    .bind(movement_key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    let Some((job_id, payload)) = job else {
        return Err(format!(
            "no parked, unclaimed job carries `{movement_key}`; nothing was written"
        ));
    };
    let dispatch = Dispatch::parse(&payload).map_err(|failure| failure.message().to_owned())?;
    let decline_gaps = decline_gaps(tx, capture_ref, &release_state, &dispatch).await?;
    let waiting_refunds = waiting_refunds(tx, capture_ref).await?;
    Ok((
        ParkedCapture {
            movement_key: movement_key.to_owned(),
            slot_id,
            buyer,
            seller,
            charged_minor: charged.unwrap_or(amount),
            currency,
            release_state,
            rail,
            rail_ref,
            decline_gaps,
            waiting_refunds,
        },
        job_id,
        dispatch,
    ))
}

/// A sold slot as `parked_capture` reads it: id, buyer, seller, amount, charge, currency, gate.
type SlotFacts = (String, String, String, i64, Option<i64>, String, String);

/// What a decline could not undo: a release already booked the seller's
/// settle, and a settle booked outside the capture's own effect set (the capture lane's, at close)
/// is not in its compensation set.
async fn decline_gaps(
    tx: &mut sqlx::PgConnection,
    capture_ref: &str,
    release_state: &str,
    dispatch: &Dispatch,
) -> Result<Vec<String>, String> {
    let mut decline_gaps = Vec::new();
    if release_state == "released" {
        decline_gaps.push(
            "the gate is `released`: the seller's release-settle is booked and a decline does not \
             reverse it, and the block is not voided"
                .to_owned(),
        );
    }
    let compensated: Vec<i64> = dispatch
        .compensation_entries
        .iter()
        .map(|(id, _)| *id)
        .collect();
    let stray: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM ledger_entry
          WHERE kind IN ('money.settled', 'money.settled_pass_through')
            AND left(reference, length($1)) = $1
            AND NOT (id = ANY($2))",
    )
    .bind(format!("auction:{capture_ref}:"))
    .bind(&compensated)
    .fetch_all(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    if !stray.is_empty() {
        decline_gaps.push(format!(
            "settle entr{} {stray:?} credited the seller outside this capture's compensation set, \
             and a decline does not reverse {}",
            if stray.len() == 1 { "y" } else { "ies" },
            if stray.len() == 1 { "it" } else { "them" },
        ));
    }
    Ok(decline_gaps)
}

/// Refunds that name `capture_ref` as the movement they return and have not run:
/// stopped behind it while it was unknown.
async fn waiting_refunds(
    tx: &mut sqlx::PgConnection,
    capture_ref: &str,
) -> Result<Vec<WaitingRefund>, String> {
    let refunds: Vec<(i64, String, bool)> = sqlx::query_as(
        "SELECT id, payload->>'movement_key', parked_at IS NOT NULL FROM ever_now_job
          WHERE kind = $1 AND completed_at IS NULL
            AND payload->'command'->'Refund'->>'capture_id' = $2
          ORDER BY id",
    )
    .bind(ever_now_plugin_host::RAIL_JOB_KIND)
    .bind(capture_ref)
    .fetch_all(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    Ok(refunds
        .into_iter()
        .map(|(job_id, movement_key, parked)| WaitingRefund {
            job_id,
            movement_key,
            parked,
        })
        .collect())
}

/// Refuses a provider reference that cannot be this capture's handle: an
/// empty or spaced one, one of the wrong shape for the rail — a Stripe capture is a payment intent
/// (`pi_`) or a charge (`ch_`), a fake rail's is `fake_` — and one that differs from a handle
/// already recorded before the call parked, which would silently replace it.
fn check_reference(described: &ParkedCapture, reference: &str) -> Result<(), String> {
    if reference.is_empty() || reference.chars().any(char::is_whitespace) || reference.len() > 255 {
        return Err(format!(
            "`{reference}` is not a provider reference; nothing was written"
        ));
    }
    let shaped = if described.rail.starts_with("stripe") {
        reference.starts_with("pi_") || reference.starts_with("ch_")
    } else if described.rail.starts_with("fake") {
        reference.starts_with("fake_")
    } else {
        true
    };
    if !shaped {
        return Err(format!(
            "`{reference}` is not a capture reference on rail `{}`; nothing was written",
            described.rail
        ));
    }
    if let Some(recorded) = &described.rail_ref
        && recorded != reference
    {
        return Err(format!(
            "this capture already has the provider reference `{recorded}`, not `{reference}`; \
             nothing was written"
        ));
    }
    Ok(())
}

/// Resolves a PARKED sale capture to the provider's answer, exactly as the dispatcher records an
/// answer it hears itself (spec 033) — the path
/// `ever-now-admin reconcile-capture` takes, so a person never resolves one by editing the row.
///
/// `confirm_slot` must be the slot the capture sold (the CLI prints it first): a mistyped movement
/// key reverses another buyer's capture otherwise. The rail call, the slot and the parked job are
/// locked in that order, and the call moves out of `parked` only where it still is, so two people
/// reconciling one capture at once cannot both write: the second is refused.
///
/// - **succeeded:** the call is recorded `succeeded` with the provider's handle (checked: see
///   [`check_reference`]), the block's waiting start and end jobs are pulled forward, and the parked
///   job is completed — the movement happened;
/// - **declined:** the capture's optimistic ledger entries are reversed from the parked job's own
///   compensation set and the block is voided and cancelled when its end job runs, now
///   ([`decline_known`]); the job stays parked — the movement did not happen. Where a decline cannot
///   repair everything ([`ParkedCapture::decline_gaps`]) it is refused unless `force_partial`, and
///   the summary says what is left.
///
/// # Errors
/// A sentence for every refusal above, or on a storage failure — and nothing is written.
pub async fn reconcile_parked_capture(
    pool: &PgPool,
    movement_key: &str,
    answer: &CaptureAnswer,
    confirm_slot: &str,
    force_partial: bool,
) -> Result<String, String> {
    let mut conn = pool.acquire().await.map_err(|error| error.to_string())?;
    let mut tx = conn.begin().await.map_err(|error| error.to_string())?;
    let (described, job_id, dispatch) = parked_capture(&mut tx, movement_key, true).await?;
    if confirm_slot != described.slot_id {
        return Err(format!(
            "`{movement_key}` sold slot `{}`, not `{confirm_slot}`; nothing was written",
            described.slot_id
        ));
    }
    let capture_ref = movement_key
        .strip_prefix(&ever_now_plugin_auction::engine::capture_movement_key(""))
        .unwrap_or_default()
        .to_owned();
    let (state, rail_ref, note) = match answer {
        CaptureAnswer::Succeeded { rail_ref } => {
            check_reference(&described, rail_ref)?;
            (
                rail_calls::STATE_SUCCEEDED,
                Some(rail_ref.as_str()),
                "reconciled by hand: the provider took the money".to_owned(),
            )
        }
        CaptureAnswer::Declined { reason } => {
            if !described.decline_gaps.is_empty() && !force_partial {
                return Err(format!(
                    "a decline cannot fully repair this sale: {}. Nothing was written; re-run with \
                     --force-partial to record the decline and repair what it can",
                    described.decline_gaps.join("; ")
                ));
            }
            (
                rail_calls::STATE_DECLINED,
                None,
                format!("reconciled by hand: {reason}"),
            )
        }
    };
    // Out of `parked` only where it still is: one row, or another reconciliation got here first.
    let moved = sqlx::query(
        "UPDATE ever_now_rail_call
            SET state = $2, rail_ref = COALESCE($3, rail_ref), last_error = $4, updated_at = now()
          WHERE movement_key = $1 AND state = 'parked'",
    )
    .bind(movement_key)
    .bind(state)
    .bind(rail_ref)
    .bind(&note)
    .execute(&mut *tx)
    .await
    .map_err(|error| error.to_string())?;
    if moved.rows_affected() != 1 {
        return Err(format!(
            "`{movement_key}` is no longer parked; nothing was written"
        ));
    }
    let summary = if state == rail_calls::STATE_SUCCEEDED {
        record_succeeded(
            &mut tx,
            &described,
            job_id,
            &capture_ref,
            rail_ref.unwrap_or_default(),
        )
        .await?
    } else {
        record_declined(&mut tx, &described, &dispatch).await?
    };
    tx.commit().await.map_err(|error| error.to_string())?;
    Ok(summary)
}

/// The rest of a `--succeeded` reconciliation, after the call left `parked`: the block's jobs are
/// woken, the parked job completed, and every refund stopped behind the capture named.
async fn record_succeeded(
    tx: &mut sqlx::PgConnection,
    described: &ParkedCapture,
    job_id: i64,
    capture_ref: &str,
    rail_ref: &str,
) -> Result<String, String> {
    pull_block_jobs_forward(&mut *tx, capture_ref)
        .await
        .map_err(|error| error.to_string())?;
    ever_now_db::complete_job(&mut *tx, job_id)
        .await
        .map_err(|error| error.to_string())?;
    let mut lines = vec![format!(
        "`{}` recorded as succeeded ({rail_ref}); its block's jobs are due",
        described.movement_key
    )];
    lines.extend(described.waiting_refunds.iter().map(|refund| {
        format!(
            "refund job #{} (`{}`) {} — see docs/architecture/payments-rail.md, \
             \"Refunds stopped behind a parked capture\"",
            refund.job_id,
            refund.movement_key,
            if refund.parked {
                "PARKED while this capture was unknown: it will not resend by itself"
            } else {
                "is waiting on this capture and resends at its next retry"
            }
        )
    }));
    Ok(lines.join("\n"))
}

/// The rest of a `--declined` reconciliation, after the call left `parked`: the capture's
/// optimistic entries reversed, the block's end job made due, and what is left said plainly.
async fn record_declined(
    tx: &mut sqlx::PgConnection,
    described: &ParkedCapture,
    dispatch: &Dispatch,
) -> Result<String, String> {
    let Some((plugin, capabilities)) = known_plugin(&dispatch.plugin) else {
        return Err(format!("plugin `{}` is not linked here", dispatch.plugin));
    };
    let reversed = ever_now_plugin_host::compensate_terminal_failure(
        &mut *tx,
        plugin,
        capabilities,
        &dispatch.compensation_entries,
    )
    .await
    .map_err(|error| error.to_string())?;
    decline_known(&mut *tx, dispatch)
        .await
        .map_err(|error| error.to_string())?;
    let voids = matches!(
        described.release_state.as_str(),
        "none" | "pending" | "disputed"
    );
    let mut lines = vec![format!(
        "`{}` recorded as declined; {reversed} ledger entries reversed; {}",
        described.movement_key,
        if voids {
            "its block is voided and cancelled when its end job runs, now"
        } else {
            "its block is NOT voided or cancelled"
        }
    )];
    lines.extend(
        described
            .decline_gaps
            .iter()
            .map(|gap| format!("WARNING, left to repair by hand: {gap}")),
    );
    Ok(lines.join("\n"))
}

/// Refuses to post an outcome when one movement has acquired two objects at the rail.
///
/// Only detectable when a handle is already on record, which is why this is not claimed as a
/// general guarantee: refusing to post is the safe half of it, and the alert is the half a human
/// must act on.
///
/// # Errors
/// [`JobFailure::Park`] when the fresh handle disagrees with the recorded one.
async fn refuse_second_rail_object(
    conn: &mut sqlx::PgConnection,
    dispatch: &Dispatch,
    call: &ever_now_db::RailCallRow,
    fresh: Option<&RailRef>,
    job_id: i64,
) -> Result<(), JobFailure> {
    let (Some(known), Some(fresh)) = (call.rail_ref.as_deref(), fresh) else {
        return Ok(());
    };
    if known == fresh.id {
        return Ok(());
    }
    let message = format!(
        "movement `{}` was answered with rail reference `{}` after previously recording `{known}` \
         — two objects now exist at the rail for one movement. Refusing to post an outcome; this \
         needs a human.",
        dispatch.movement_key, fresh.id
    );
    warn!(job = job_id, "{message}");
    rail_calls::finish(
        &mut *conn,
        &dispatch.movement_key,
        rail_calls::STATE_FAILED_PERMANENT,
        None,
        Some(&message),
    )
    .await
    .map_err(retryable)?;
    Err(JobFailure::Park(message))
}

/// Reverses optimistic bookkeeping for a movement refused before any provider call.
async fn compensate_before_call(pool: &PgPool, dispatch: &Dispatch) -> Result<(), JobFailure> {
    let Some((plugin, capabilities)) = known_plugin(&dispatch.plugin) else {
        return Err(JobFailure::Park(format!(
            "movement originated in plugin `{}`, which this worker does not link",
            dispatch.plugin
        )));
    };
    let mut conn = pool.acquire().await.map_err(retryable)?;
    let mut tx = conn.begin().await.map_err(retryable)?;
    ever_now_plugin_host::compensate_terminal_failure(
        &mut tx,
        plugin,
        capabilities,
        &dispatch.compensation_entries,
    )
    .await
    .map_err(|error| JobFailure::Park(error.to_string()))?;
    tx.commit().await.map_err(retryable)?;
    Ok(())
}

/// Records a rail failure honestly, and decides whether anything should try again.
///
/// Definitive negative answers reverse only the immutable optimistic entries named by the
/// dispatch. That is bookkeeping repair, not a product decision about what happens next. If exact
/// repair cannot be committed, the provider answer is still committed separately and the job is
/// parked with the repair failure: losing terminal provider truth would let a replay call it again.
async fn record_failure(
    conn: &mut sqlx::PgConnection,
    dispatch: &Dispatch,
    call: &ever_now_db::RailCallRow,
    error: RailError,
) -> Result<(), JobFailure> {
    let message = error.to_string();
    let retry_cap_reached = error.is_retryable() && call.attempts >= MAX_ATTEMPTS;
    let state = match &error {
        RailError::Declined { .. } => rail_calls::STATE_DECLINED,
        RailError::Retryable { .. } if retry_cap_reached => rail_calls::STATE_PARKED,
        RailError::Retryable { .. } => rail_calls::STATE_IN_FLIGHT,
        _ => rail_calls::STATE_FAILED_PERMANENT,
    };
    let mut tx = conn.begin().await.map_err(retryable)?;
    rail_calls::finish(&mut tx, &dispatch.movement_key, state, None, Some(&message))
        .await
        .map_err(retryable)?;

    // A Declined/Permanent answer says the requested provider movement did not happen. Reverse
    // the exact optimistic entries in the same transaction that records that terminal answer.
    // Retryable exhaustion is intentionally excluded: its provider outcome is ambiguous, and
    // inventing a reversal there could make the books wrong in the opposite direction.
    if !error.is_retryable() {
        let compensation_failure = match known_plugin(&dispatch.plugin) {
            None => Some(format!(
                "movement originated in plugin `{}`, which this worker does not link",
                dispatch.plugin
            )),
            Some((plugin, capabilities)) => ever_now_plugin_host::compensate_terminal_failure(
                &mut tx,
                plugin,
                capabilities,
                &dispatch.compensation_entries,
            )
            .await
            .err()
            .map(|error| error.to_string()),
        };

        if let Some(compensation_failure) = compensation_failure {
            // `finish` and every attempted reversal above share one transaction. Roll it all back,
            // then durably record the provider's already-terminal answer on its own. A failed
            // ledger repair is an incident; it is never permission to forget the answer and call
            // the provider again.
            tx.rollback().await.map_err(retryable)?;
            let repair_message = format!(
                "{message}; terminal rail failure for movement `{}` could not be compensated \
                 exactly: {compensation_failure}",
                dispatch.movement_key
            );
            rail_calls::finish(
                conn,
                &dispatch.movement_key,
                state,
                None,
                Some(&repair_message),
            )
            .await
            .map_err(retryable)?;
            return Err(JobFailure::Park(repair_message));
        }
        // A sale's capture DEFINITIVELY declined: its block is voided and cancelled the moment the
        // decline is known (spec 033). A parked capture is not
        // decided and reaches neither.
        decline_known(&mut tx, dispatch).await.map_err(retryable)?;
    }
    tx.commit().await.map_err(retryable)?;

    if error.is_retryable() {
        if retry_cap_reached {
            return Err(JobFailure::Park(format!(
                "movement `{}` still failing after {} attempts: {message}",
                dispatch.movement_key, call.attempts
            )));
        }
        return Err(JobFailure::Retry(message));
    }

    // Declined and Permanent both stop. An Ever Now-side `Permanent` is a bug in the request, not a
    // rail rejection, and labelling either of them as a completed movement would tell every reader
    // downstream that money moved.
    Err(JobFailure::Park(format!(
        "movement `{}` will not be retried: {message}",
        dispatch.movement_key
    )))
}

/// Tells a refund the rail has just answered, by what it answered (spec 033),
/// and returns the ledger outcome still owed — `None` when another run already booked it.
///
/// - **Pending**: `money.refund_started`. The rail's later fact resolves it.
/// - **Settled at once**: `money.refund_started`, then `money.refund_settled`.
/// - **Failed at once**: `money.refund_failed` and nothing else. The money never left, so telling
///   the buyer it was on its way — and mailing them so — would be untrue the moment it was sent.
///
/// A terminal answer CLAIMS the movement's resolution here, beside its ledger outcome, exactly as a
/// webhook would (`resolve_one`): the rail delivers the same fact again later, and that delivery
/// must resolve as a replay that publishes and posts nothing. Without the claim the webhook won it
/// a second time and told the fact twice — and, for a refund told failed here, raced it against a
/// settlement nobody had claimed.
///
/// Every copy goes to the payer, and to the seller when the refund returns a sold slot's money
/// (spec 033 FR-013).
async fn tell_refund(
    tx: &mut sqlx::PgConnection,
    dispatch: &Dispatch,
    command: Option<Box<MoneyCommand>>,
    job_id: i64,
) -> Result<Option<Box<MoneyCommand>>, JobFailure> {
    let resolution = command.as_deref().and_then(|command| match command {
        MoneyCommand::RefundSettled { .. } => {
            Some(("refund_settled", refund_events::REFUND_SETTLED))
        }
        MoneyCommand::RefundFailed { .. } => Some(("refund_failed", refund_events::REFUND_FAILED)),
        _ => None,
    });
    let told: &[&str] = match resolution {
        None => &[refund_events::REFUND_STARTED],
        Some((kind, terminal)) => {
            match rail_calls::claim_resolution(tx, &dispatch.movement_key, kind)
                .await
                .map_err(retryable)?
            {
                rail_calls::ResolutionClaim::Won if terminal == refund_events::REFUND_SETTLED => {
                    &[refund_events::REFUND_STARTED, refund_events::REFUND_SETTLED]
                }
                rail_calls::ResolutionClaim::Won => &[refund_events::REFUND_FAILED],
                // Claimed, booked and told by whoever got there first: nothing more, the ledger
                // outcome included.
                rail_calls::ResolutionClaim::Replay => return Ok(None),
                rail_calls::ResolutionClaim::Conflict { existing } => {
                    return Err(JobFailure::Park(format!(
                        "job {job_id}: refund `{}` answered `{kind}` but is already resolved as \
                         `{existing}`; refusing the contradictory fact",
                        dispatch.movement_key
                    )));
                }
            }
        }
    };
    if let Some((payer, amount_minor, currency)) = refund_events::refund_party(&dispatch.command) {
        let sale = refund_events::refunded_sale(tx, &dispatch.plugin, &dispatch.command)
            .await
            .map_err(retryable)?;
        for event_type in told {
            refund_events::publish_refund(
                tx,
                event_type,
                &dispatch.movement_key,
                &payer,
                amount_minor,
                currency,
                sale.as_ref(),
            )
            .await
            .map_err(retryable)?;
        }
    }
    Ok(command)
}

/// Posts an outcome command as the plugin that originated the movement.
///
/// # Why the originating plugin and not the worker
///
/// `plugin-host::apply` qualifies every money reference with the plugin that asked, because two
/// plugins minting one reference string was a real defect. An outcome posted under a different
/// plugin id would land in a different reference namespace from the movement it resolves, and the
/// two would never dedupe against each other.
///
/// The worker deliberately does **not** build a `PluginHost` or link `crates/api` to answer this.
/// It keeps a small table over the manifests it already links and parks anything it does not
/// recognise, because guessing a capability set is how a plugin gains a permission nobody granted.
async fn post_outcome(
    tx: &mut sqlx::PgConnection,
    scope: &MoneyScope,
    plugin: &str,
    command: &MoneyCommand,
) -> Result<(), JobFailure> {
    let Some((id, capabilities)) = known_plugin(plugin) else {
        return Err(JobFailure::Park(format!(
            "movement originated in plugin `{plugin}`, which this worker does not link — it \
             cannot post the outcome under that plugin's identity, and posting it under another \
             would put the resolution in a different reference namespace from the movement it \
             resolves"
        )));
    };
    let effects = ever_now_plugin_api::Effects::none().money(command.clone());
    ever_now_plugin_host::apply(tx, id, capabilities, scope, &effects)
        .await
        .map_err(|error| JobFailure::Retry(error.to_string()))?;
    Ok(())
}

/// The plugins this worker can post on behalf of.
///
/// A table rather than a registry lookup: the worker links these manifests already, and the whole
/// point is that an *unknown* plugin is refused rather than approximated.
fn known_plugin(
    plugin: &str,
) -> Option<(
    ever_now_plugin_api::PluginId,
    &'static [ever_now_plugin_api::Capability],
)> {
    let auction = &ever_now_plugin_auction::MANIFEST;
    let ranks = &ever_now_plugin_ranks::MANIFEST;
    if plugin == auction.id.as_str() {
        Some((auction.id, auction.capabilities))
    } else if plugin == ranks.id.as_str() {
        Some((ranks.id, ranks.capabilities))
    } else {
        None
    }
}

/// The capture reference inside a capture's movement key (`money.captured|{plugin}:{reference}`).
fn captured_reference(movement_key: &str) -> Option<&str> {
    let (kind, rest) = movement_key.split_once('|')?;
    if kind != "money.captured" {
        return None;
    }
    rest.split_once(':').map(|(_, reference)| reference)
}

/// What the refunds of a declined capture already decided, read
/// under the capture's row lock: `Some(Ok(true))` when a refund returned the money (nothing more
/// moves), `Some(Err(…))` while a refund is undecided (the fact is resolved again later), `None`
/// when no refund stands in the way.
async fn answered_by_refunds(
    tx: &mut sqlx::PgConnection,
    row: &ever_now_db::RailCallRow,
    reason: &str,
) -> Result<Option<Result<bool, String>>, String> {
    // A capture that a refund already returned is not reversed again: the card was
    // refused at the slot's start, the slot was refunded while the `charge.failed` delivery
    // waited, and reversing the capture and its settle on top would credit the buyer twice. A
    // refund still being decided is waited for: the fact is resolved again on a later pass.
    if let Some(capture) = captured_reference(&row.movement_key) {
        match capture_refunds(tx, &row.plugin, capture)
            .await
            .map_err(|e| e.to_string())?
        {
            CaptureRefunds::Returned => {
                warn!(
                    movement = row.movement_key,
                    reason,
                    "a late decline for a capture a refund already returned; nothing more moves"
                );
                return Ok(Some(Ok(true)));
            }
            CaptureRefunds::Undecided => {
                return Ok(Some(Err(format!(
                    "a refund of `{}` is still being decided; its late decline is resolved after it",
                    row.movement_key
                ))));
            }
            CaptureRefunds::None => {}
        }
    }
    Ok(None)
}

/// What the refunds of a capture say about its money.
enum CaptureRefunds {
    /// No refund of it, or only refused ones.
    None,
    /// A refund of it reached the rail and returned the money (or lives only in a seeded corpus).
    Returned,
    /// A refund of it is in flight, waiting, or parked: not decided yet.
    Undecided,
}

/// The refunds of `capture` for `plugin` (`Refund { capture_id }` names the capture's reference).
async fn capture_refunds(
    conn: &mut sqlx::PgConnection,
    plugin: &str,
    capture: &str,
) -> Result<CaptureRefunds, sqlx::Error> {
    let states: Vec<String> = sqlx::query_scalar(
        "SELECT state FROM ever_now_rail_call
          WHERE op = 'refund' AND plugin = $1 AND command -> 'Refund' ->> 'capture_id' = $2",
    )
    .bind(plugin)
    .bind(capture)
    .fetch_all(conn)
    .await?;
    let returned = |state: &str| {
        matches!(
            state,
            rail_calls::STATE_SUCCEEDED | rail_calls::STATE_SEEDED
        )
    };
    let refused = |state: &str| {
        matches!(
            state,
            rail_calls::STATE_DECLINED | rail_calls::STATE_FAILED_PERMANENT
        )
    };
    Ok(if states.iter().any(|s| returned(s)) {
        CaptureRefunds::Returned
    } else if states.iter().any(|s| !refused(s)) {
        CaptureRefunds::Undecided
    } else {
        CaptureRefunds::None
    })
}

/// A capture the rail accepted, declined after the fact ([`RailEventKind::CaptureFailed`]) —
/// resolved exactly as the dispatcher resolves a capture declined at once.
///
/// A rail that takes the money while the time runs (Ever Pay's direct pipe) answers the capture
/// call when it has opened the flow, so the movement is recorded `succeeded` and the sale books its
/// capture and settle. When the buyer's card then refuses the slot's block, nothing was taken:
/// the call becomes `declined`, the capture's optimistic entries are reversed from its own job's
/// compensation set (the settle booked beside it among them, so Ever Now's fees are reversed too),
/// and the block's end job is made due so the block is voided and cancelled, once.
///
/// Claimed through the movement's terminal resolution, so a redelivered fact is a replay and a
/// contradicting one is refused. Only a sale's capture still recorded `succeeded` is moved: any
/// other movement, or a capture already declined by another road, is not this fact's to change.
async fn resolve_capture_failed(
    pool: &PgPool,
    row: &ever_now_db::RailCallRow,
    reason: &str,
) -> Result<bool, String> {
    if row.op != "capture" {
        return Err(format!(
            "rail reported a failed capture for movement `{}`, which is a `{}`",
            row.movement_key, row.op
        ));
    }
    // A capture the call itself already saw refused (declined, or failed for good) has had its
    // block voided by that path: the rail's own `failed` fact for it agrees and is acked as done.
    if matches!(
        row.state.as_str(),
        rail_calls::STATE_DECLINED | rail_calls::STATE_FAILED_PERMANENT
    ) {
        return Ok(true);
    }
    let mut conn = pool.acquire().await.map_err(|e| e.to_string())?;
    let mut tx = conn.begin().await.map_err(|e| e.to_string())?;
    // The capture's row, FOR UPDATE: a refund's phase one reads it FOR SHARE, so a refund being
    // recorded right now is waited for, and one recorded after this commits sees the capture
    // declined and is refused. Checked again under the lock.
    let locked = rail_calls::find_for_update(&mut tx, &row.movement_key)
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("movement `{}` vanished", row.movement_key))?;
    if matches!(
        locked.state.as_str(),
        rail_calls::STATE_DECLINED | rail_calls::STATE_FAILED_PERMANENT
    ) {
        return Ok(true);
    }
    if let Some(answered) = answered_by_refunds(&mut tx, row, reason).await? {
        return answered;
    }
    match rail_calls::claim_resolution(&mut tx, &row.movement_key, "capture_failed")
        .await
        .map_err(|e| e.to_string())?
    {
        rail_calls::ResolutionClaim::Won => {}
        rail_calls::ResolutionClaim::Replay => return Ok(true),
        rail_calls::ResolutionClaim::Conflict { existing } => {
            return Err(format!(
                "movement `{}` already resolved as `{existing}`; refusing a contradictory \
                 `capture_failed` fact",
                row.movement_key
            ));
        }
    }
    let moved = sqlx::query(
        "UPDATE ever_now_rail_call
            SET state = $2, last_error = $3, updated_at = now()
          WHERE movement_key = $1 AND state = $4",
    )
    .bind(&row.movement_key)
    .bind(rail_calls::STATE_DECLINED)
    .bind(format!("declined after the rail accepted it: {reason}"))
    .bind(rail_calls::STATE_SUCCEEDED)
    .execute(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    if moved.rows_affected() != 1 {
        return Err(format!(
            "movement `{}` is not a succeeded capture; a late decline does not move it",
            row.movement_key
        ));
    }
    let payload: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT payload FROM ever_now_job WHERE kind = $1 AND payload->>'movement_key' = $2
          ORDER BY id DESC LIMIT 1",
    )
    .bind(ever_now_plugin_host::RAIL_JOB_KIND)
    .bind(&row.movement_key)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| e.to_string())?;
    let payload = payload.ok_or_else(|| {
        format!(
            "no rail job carries `{}`, so its compensation set is unknown",
            row.movement_key
        )
    })?;
    let dispatch = Dispatch::parse(&payload).map_err(|failure| failure.message().to_owned())?;
    let (plugin, capabilities) = known_plugin(&dispatch.plugin)
        .ok_or_else(|| format!("plugin `{}` is not linked here", dispatch.plugin))?;
    let reversed = ever_now_plugin_host::compensate_terminal_failure(
        &mut tx,
        plugin,
        capabilities,
        &dispatch.compensation_entries,
    )
    .await
    .map_err(|e| e.to_string())?;
    decline_known(&mut tx, &dispatch)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    warn!(
        movement = row.movement_key,
        reversed, reason, "a capture the rail had accepted was declined; its block is voided"
    );
    Ok(true)
}

/// Resolves rail-delivered facts into ledger commands.
///
/// # The honest caveat, written where it is relevant
///
/// The contract says a [`RailEvent`] is "always a hint to go and look, never a fact to post
/// blindly" — the handler that receives one is supposed to confirm against the rail before
/// proposing a `MoneyCommand`. **This pass does not.** `PaymentRail` has no read-back method to
/// confirm with, so the event's own kind is taken as the fact. That is defensible against the fake
/// (whose events are generated by the same call that returned) and is *not* good enough for a real
/// rail, where an event arrives over the network from an unauthenticated direction.
///
/// The honest next step is `PaymentRail::inspect(&RailRef)`. That is a contract change and it is
/// deliberately **not** smuggled in here.
pub async fn resolve_events(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &Rail,
    events: Vec<RailEvent>,
) -> usize {
    resolve_event_batch(pool, scope, rail, events).await.len()
}

/// Resolves a batch and returns only the facts safe to acknowledge.
///
/// A fact enters the returned vector only after its outcome transaction commits (or after the
/// identical committed outcome is recognised as a replay). Failed, unknown and contradictory
/// facts remain absent, so the `RailOutcomes` source presents them again.
pub async fn resolve_event_batch(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &Rail,
    events: Vec<RailEvent>,
) -> Vec<RailEvent> {
    let mut resolved = Vec::new();
    for event in events {
        match resolve_one(pool, scope, rail, &event).await {
            Ok(true) => resolved.push(event),
            Ok(false) => {}
            Err(error) => warn!(
                reference = event.reference.id,
                %error,
                "could not resolve a rail event; it will be re-delivered or reconciled"
            ),
        }
    }
    resolved
}

async fn resolve_one(
    pool: &PgPool,
    scope: &MoneyScope,
    rail: &Rail,
    event: &RailEvent,
) -> Result<bool, String> {
    let mut conn = pool.acquire().await.map_err(|e| e.to_string())?;
    let Some(row) = rail_calls::by_rail_ref(&mut conn, rail.as_str(), &event.reference.id)
        .await
        .map_err(|e| e.to_string())?
    else {
        // An event for a movement this deployment has no record of. Refusing to act is right: the
        // alternative is posting money against a reference nothing here can attribute.
        return Ok(false);
    };

    if let RailEventKind::CaptureFailed { reason } = &event.kind {
        drop(conn);
        return resolve_capture_failed(pool, &row, reason).await;
    }

    let Some(command) = resolution_command(event, &row)? else {
        return Ok(false);
    };

    let resolution_kind = match event.kind {
        RailEventKind::RefundSettled => "refund_settled",
        RailEventKind::RefundFailed { .. } => "refund_failed",
        _ => return Ok(false),
    };

    let mut tx = conn.begin().await.map_err(|e| e.to_string())?;
    match rail_calls::claim_resolution(&mut tx, &row.movement_key, resolution_kind)
        .await
        .map_err(|e| e.to_string())?
    {
        rail_calls::ResolutionClaim::Won => {}
        rail_calls::ResolutionClaim::Replay => return Ok(true),
        rail_calls::ResolutionClaim::Conflict { existing } => {
            return Err(format!(
                "movement `{}` already resolved as `{existing}`; refusing contradictory \
                 `{resolution_kind}` fact",
                row.movement_key
            ));
        }
    }
    post_outcome(&mut tx, scope, &row.plugin, &command)
        .await
        .map_err(|failure| failure.message().to_owned())?;
    // The refund's terminal fact, published in the transaction that claims it. The payer and the
    // sum come from the STORED ORIGINATING command, never from the event, so a webhook cannot name
    // a different amount or a different person.
    //
    // Not from the resolution command: a `RefundSettled` carries no payer (the ledger needs none
    // to discharge it), so reading the payer there published no `money.refund_settled` at all —
    // the one fact that says the money arrived.
    let originating: MoneyCommand =
        serde_json::from_value(row.command.clone()).map_err(|error| {
            format!(
                "movement `{}` has an unreadable stored command: {error}",
                row.movement_key
            )
        })?;
    if let Some((payer, amount_minor, currency)) = refund_events::refund_party(&originating) {
        let event_type = match event.kind {
            RailEventKind::RefundSettled => refund_events::REFUND_SETTLED,
            _ => refund_events::REFUND_FAILED,
        };
        let sale = refund_events::refunded_sale(&mut tx, &row.plugin, &originating)
            .await
            .map_err(|e| e.to_string())?;
        refund_events::publish_refund(
            &mut tx,
            event_type,
            &row.movement_key,
            &payer,
            amount_minor,
            currency,
            sale.as_ref(),
        )
        .await
        .map_err(|e| e.to_string())?;
    }
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(true)
}

/// The ledger command a rail fact owes, built from the movement it belongs to.
///
/// Only the two refund resolutions have a mapping today. The others are real facts with no ledger
/// command yet — a dispute is a product decision, a hold expiry needs the auction to react — and
/// dropping them silently here would be indistinguishable from handling them, so they return
/// `None`, are counted as unresolved, and stay the business of the features that own them.
///
/// The amount and the payer come from the **stored originating command**, never from the event: a
/// webhook is an unauthenticated stranger's account of what happened, and letting it name the sum
/// would let it name a different one.
fn resolution_command(
    event: &RailEvent,
    row: &ever_now_db::RailCallRow,
) -> Result<Option<MoneyCommand>, String> {
    let wants_refund = matches!(
        event.kind,
        RailEventKind::RefundSettled | RailEventKind::RefundFailed { .. }
    );
    if !wants_refund {
        return Ok(None);
    }

    let command: MoneyCommand = serde_json::from_value(row.command.clone()).map_err(|error| {
        format!(
            "movement `{}` has an unreadable stored command: {error}",
            row.movement_key
        )
    })?;
    let MoneyCommand::Refund { payer, amount, .. } = command else {
        // A refund event against a movement that was not a refund. Refusing beats guessing.
        return Err(format!(
            "rail reported a refund outcome for movement `{}`, which is a `{}`",
            row.movement_key, row.op
        ));
    };

    let (refund_id, key) = resolution_keys(&event.reference, &row.entry_ulid);
    Ok(Some(match event.kind {
        RailEventKind::RefundSettled => MoneyCommand::RefundSettled {
            refund_id,
            amount,
            idempotency_key: key,
        },
        _ => MoneyCommand::RefundFailed {
            refund_id,
            amount,
            payer,
            idempotency_key: key,
        },
    }))
}

fn retryable(error: impl std::fmt::Display) -> JobFailure {
    JobFailure::Retry(error.to_string())
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, MoneyCommand};

    use super::prerequisite;

    /// Removing the `Transfer` arm from `prerequisite` makes the worker call the rail without the
    /// capture reference that funds the transfer. The rail then refuses every seller transfer as
    /// permanent even when the originating capture has already succeeded.
    #[test]
    fn a_transfer_resolves_the_capture_that_funds_it() {
        let command = MoneyCommand::Transfer {
            payee: "01J00000000000000000000001".to_owned(),
            amount: Money::from_minor(5_000, Currency::Usd),
            source_capture: "capture-42".to_owned(),
            idempotency_key: "transfer-7".to_owned(),
        };

        assert_eq!(
            prerequisite(&command),
            Some(("money.captured", "capture-42"))
        );
    }
}
