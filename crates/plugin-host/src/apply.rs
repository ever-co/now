// SPDX-License-Identifier: Apache-2.0
//! Applying a plugin's effects — the boundary, made real.
//!
//! A plugin returns [`Effects`]; this module is the only thing that turns them into money moved,
//! events published and work enqueued. It is deliberately small and deliberately in the host: the
//! whole architecture's safety claim reduces to the few rules enforced here.
//!
//! # The rules, in the order they are applied
//!
//! 1. **Check every effect against the plugin's declared capabilities first.** If any is
//!    forbidden, *none* are applied. A partially-applied action — money moved, event not
//!    published — is the worst outcome available, and it is the one a per-effect check would
//!    produce.
//! 2. **Apply inside the caller's transaction.** The domain change the plugin already made, the
//!    ledger entries, the outbox rows and the jobs commit together or not at all.
//! 3. **Preserve order.** Money effects are not commutative.
//! 4. **Qualify every money reference with the plugin that asked.** Plugins mint their references
//!    from their callers' idempotency keys, independently of one another; without this, two of
//!    them choosing one string makes the ledger treat two purchases as one.
//!
//! 5. **Enqueue the rail call a money effect owes, in the same transaction.** Which commands owe
//!    one is decided by [`MoneyCommand::rail_op`] in the foundation tier, where the match is
//!    exhaustive and forgetting a new variant is a compile error. Here it could not be: this crate
//!    sees `MoneyCommand` as `#[non_exhaustive]` and the compiler forces a wildcard.
//!
//! # What is deliberately NOT here
//!
//! Talking to a payment gateway. A [`MoneyCommand`] is recorded in the ledger and, where it needs
//! to reach a rail, is enqueued as a job — because a network call inside a database transaction
//! holds locks for the duration of someone else's outage. The worker's handler makes the call.

use ever_now_core::{
    EverNowError, FeeSchedule, JobSpec, Money, MoneyCommand, PlatformEntity, Rail, Result,
};

use crate::fees::SellerLinkage;
use ever_now_ledger::{EntryRecord, NewEntry, Posting};

/// The topic [`EARNINGS_SETTLED`] is published on. Market-agnostic on purpose: the ledger does not
/// know which board a seller stands on, and the signal says nothing a market would refine.
pub const EARNINGS_TOPIC: &str = "earnings";

/// Published whenever a seller's earnings move — a settle credit, or its reversal (D114).
///
/// **A signal to re-read, never a delta to add**, and so it carries no data at all. What a board
/// shows is the server's counted figure (FR-041's partition, which needs the rail), not this
/// entry's amount; and the moment of a release is private conduct of the buyer who did not refuse
/// (the escrow events publish nothing for the same reason), so not even the seller's handle
/// travels. A live board hears "earnings moved" and re-reads what it counts.
pub const EARNINGS_SETTLED: &str = "earnings.settled";

/// The seller an entry moves earnings for, when it is one of the kinds that do
/// ([`ever_now_ledger::EARNED_ENTRY_KINDS`]).
fn moves_earnings(entry: &NewEntry) -> bool {
    ever_now_ledger::EARNED_ENTRY_KINDS.contains(&entry.kind.as_str())
        && entry
            .postings
            .iter()
            .any(|posting| posting.account.starts_with("seller:"))
}
use ever_now_plugin_api::{Capability, Effect, Effects, PluginId};
use sqlx::PgConnection;
use tracing::debug;

/// The account representing money sitting at the payment rail — **any** rail.
///
/// Rail-neutral by design (migration 20260830150000): which rail
/// moved the money is a dimension recorded **on the entry**, so a second rung of D30's ladder is
/// a new `Rail` value, never a second account that every balance query would have to know to sum.
/// The database refuses an entry that posts here without naming its rail.
const RAIL_ACCOUNT: &str = "rail:funds";

/// The contra-account against which holds are recorded. A hold is an obligation, not a receipt, so
/// it nets to zero against this and only [`map_capture`] ever moves real money.
const HOLDS_COUNTERPARTY: &str = "holds:counterparty";

/// A refund the rail has accepted but not yet confirmed. **A liability, not an expense** — the
/// money is still owed to the buyer until it lands.
const REFUNDS_PENDING: &str = "refunds:pending";

/// A refund the rail has confirmed reached the buyer.
///
/// Reclassified from `expense` to `liability`: a refund is the **discharge of an obligation**, not
/// a cost of doing business. Booking it as an expense overstated operating costs by the full value
/// of every refund while leaving the buyer obligation on the books for ever.
const REFUNDS_ISSUED: &str = "refunds:issued";

/// Ever Now's fee taken from the buyer, charged **on top of** the bid (D115: 5%, 3% above $1,000 a
/// month).
///
/// Split from the seller fee rather than pooled, so D32's asymmetric rates are directly auditable —
/// and because a single pooled figure is what let the fee go unposted entirely without anyone
/// noticing a missing number.
const FEES_BUYER: &str = "fees:ever_now:buyer";

/// Ever Now's fee taken from the seller, deducted **from** the bid (D115: 10%, 5% above $1,000 a
/// month).
const FEES_SELLER: &str = "fees:ever_now:seller";

/// The context money is applied under: the fee rates in force, the entity that is merchant of
/// record right now, and the rail this deployment moves money through.
///
/// A parameter because these are configuration the host reads, never values a plugin chooses.
/// The entity and rail are then **stored on every entry** (D66): what matters later is not
/// what the config says today but what it said at the time.
#[derive(Clone)]
pub struct MoneyScope {
    /// The fee schedule in force (D115), read from the `fee_schedule` rows at boot
    /// ([`crate::fees::load_fee_schedule`]); D115's figures until then.
    pub fees: FeeSchedule,
    /// FR-041's linkage, for counting a seller's month toward the Pro rate. `None` where the rail
    /// records no instrument identity: then every sale counts, as it does on the boards.
    pub linkage: Option<std::sync::Arc<dyn SellerLinkage>>,
    /// The legal entity that is merchant of record for new money events (D66).
    pub platform_entity: PlatformEntity,
    /// The rail that executes holds, captures, refunds, transfers and payouts.
    pub rail: Rail,
}

impl core::fmt::Debug for MoneyScope {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MoneyScope")
            .field("fees", &self.fees)
            .field("linkage", &self.linkage.is_some())
            .field("platform_entity", &self.platform_entity)
            .field("rail", &self.rail)
            .finish()
    }
}

impl MoneyScope {
    /// The same scope, pricing under `fees`.
    #[must_use]
    pub fn with_fees(mut self, fees: FeeSchedule) -> Self {
        self.fees = fees;
        self
    }

    /// The same scope, counting a seller's month under FR-041's linkage.
    #[must_use]
    pub fn with_linkage(mut self, linkage: std::sync::Arc<dyn SellerLinkage>) -> Self {
        self.linkage = Some(linkage);
        self
    }

    /// A scope for tests and self-host defaults: D115's fees, the launch entity, Stripe.
    ///
    /// # Panics
    /// Never — both keys are statically valid, and the expects exist only because the validating
    /// constructors are fallible for runtime input.
    #[must_use]
    #[expect(
        clippy::expect_used,
        reason = "static keys; a panic here would fail every test that touches money"
    )]
    pub fn launch_defaults() -> Self {
        Self {
            fees: FeeSchedule::D115,
            linkage: None,
            platform_entity: PlatformEntity::new("ever-technologies-ltd")
                .expect("static entity key"),
            rail: Rail::new("stripe").expect("static rail key"),
        }
    }

    /// The rail a process uses when nothing names one.
    ///
    /// `fake` and not `stripe`, because a default must describe the build it is in: this build
    /// compiles exactly one rail provider into its composition roots, and stamping `stripe` onto
    /// entries no Stripe ever saw would put a lie in the hash-chained record that outlives it.
    /// A real rail is named explicitly or it is not used.
    pub const DEFAULT_RAIL: &'static str = "fake";

    /// A scope built from the two values a deployment may name, or the defaults.
    ///
    /// # Why both processes must come through here
    ///
    /// The entity and the rail are **stored on every ledger entry** (D66) and both are inputs to
    /// `hash_entry`. The API read neither: it called [`Self::launch_defaults`] unconditionally
    /// while the worker read `EVER_NOW_PLATFORM_ENTITY` and `EVER_NOW_RAIL` from the environment. So
    /// API-posted and worker-posted entries in one deployment already disagreed about the merchant
    /// of record and about which rail moved the money — in the same chain, with no way to tell
    /// afterwards which was true.
    ///
    /// One function, called by both, is what makes "they agree" a property rather than a habit.
    /// Split out from [`Self::from_env`] so it can be tested without mutating a process-global
    /// environment that every other test in the binary shares.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] if either value is not a valid key.
    pub fn from_parts(platform_entity: Option<&str>, rail: Option<&str>) -> Result<Self> {
        let defaults = Self::launch_defaults();
        Ok(Self {
            fees: defaults.fees,
            linkage: None,
            platform_entity: match platform_entity {
                Some(entity) => PlatformEntity::new(entity)?,
                None => defaults.platform_entity,
            },
            rail: Rail::new(rail.unwrap_or(Self::DEFAULT_RAIL))?,
        })
    }

    /// [`Self::from_parts`], reading `EVER_NOW_PLATFORM_ENTITY` and the configured rail
    /// ([`configured_rail`]: `EVER_NOW_RAIL`, or its alias `EVER_NOW_PAYMENTS_PROVIDER`).
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] if either variable holds a value that is not a valid key, or the two
    /// rail variables disagree. Refusing is deliberate: the alternative is booking every entry of
    /// the run under a silently substituted merchant of record.
    pub fn from_env() -> Result<Self> {
        let entity = std::env::var("EVER_NOW_PLATFORM_ENTITY").ok();
        let rail = configured_rail()?;
        Self::from_parts(entity.as_deref(), rail.as_deref())
    }
}

/// The rail this process is configured for, from the environment: `EVER_NOW_RAIL`, or
/// `EVER_NOW_PAYMENTS_PROVIDER` — the name Ever Pay's spec 008 (FR-080) gave the same setting.
///
/// Every reader of the setting comes through here (the money scope, both composition roots), so the
/// alias cannot be honoured by one process and ignored by the other.
///
/// # Errors
/// [`EverNowError::Invalid`] when both are set and disagree.
pub fn configured_rail() -> Result<Option<String>> {
    resolve_rail(
        std::env::var("EVER_NOW_RAIL").ok().as_deref(),
        std::env::var("EVER_NOW_PAYMENTS_PROVIDER").ok().as_deref(),
    )
}

/// [`configured_rail`] over explicit values, for tests that must not touch the environment.
///
/// # Errors
/// [`EverNowError::Invalid`] when both are set and disagree: which provider moves the money is not a
/// question a deployment may answer twice.
pub fn resolve_rail(rail: Option<&str>, alias: Option<&str>) -> Result<Option<String>> {
    let rail = rail.map(str::trim).filter(|v| !v.is_empty());
    let alias = alias.map(str::trim).filter(|v| !v.is_empty());
    match (rail, alias) {
        (Some(rail), Some(alias)) if rail != alias => Err(EverNowError::invalid(format!(
            "EVER_NOW_RAIL is `{rail}` and EVER_NOW_PAYMENTS_PROVIDER is `{alias}`: they name the same \
             setting, so set one, or set both to the same provider"
        ))),
        (Some(value), _) | (None, Some(value)) => Ok(Some(value.to_owned())),
        (None, None) => Ok(None),
    }
}

/// What applying a set of effects did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Applied {
    /// Ledger entries posted.
    pub ledger_entries: usize,
    /// Events written to the outbox.
    pub events: usize,
    /// Jobs enqueued.
    pub jobs: usize,
}

/// One money effect after its immutable ledger entry has been written.
///
/// Rail dispatch is deliberately deferred until every money effect in the set has a record. A
/// capture can then carry the exact entry ids it must compensate if the provider gives a terminal
/// negative answer, including the Settle that was booked beside it.
struct AppliedMoney {
    command: MoneyCommand,
    entry: NewEntry,
    record: EntryRecord,
}

/// Applies a plugin's effects inside the caller's transaction.
///
/// The fee policy is a **parameter, not a constant**, for the same reason the account mapping lives
/// in the host: a plugin that chose its own split could underpay Ever Now while balancing perfectly.
/// Doc 21 ruled fee percentages to be configuration the core reads, which is what makes a change
/// like D32 (buyer 10% → 5%) a config edit rather than a code edit.
///
/// # Errors
/// - [`EverNowError::Forbidden`] if any effect exceeds the plugin's declared capabilities — checked
///   before anything is applied.
/// - [`EverNowError::Money`] if a money command does not produce a balanced ledger entry, or if a
///   settle's buyer fee disagrees with the policy in force.
/// - [`EverNowError::Upstream`] on a storage failure.
pub async fn apply(
    tx: &mut PgConnection,
    plugin: PluginId,
    declared: &[Capability],
    scope: &MoneyScope,
    effects: &Effects,
) -> Result<Applied> {
    // Rule 1: all or nothing, before anything happens.
    effects
        .check_permitted(plugin, declared)
        .map_err(|error| EverNowError::forbidden(error.to_string()))?;

    let mut applied = Applied::default();
    let mut money = Vec::new();

    // Post every money entry first, in its original order. All effects are still inside the one
    // caller transaction; this phase only gives a capture sight of the immutable Settle entry that
    // follows it before its dispatch payload is enqueued.
    for effect in effects.as_slice() {
        if let Effect::Money(command) = effect {
            money.push(apply_money(tx, plugin, scope, command).await?);
            applied.ledger_entries += 1;
        }
    }

    let mut money_iter = money.iter();
    // Apply non-ledger effects and enqueue rail jobs in the plugin's original effect order. This
    // preserves ordering between an implicit money.rail job and any explicit jobs/events while
    // still letting the rail payload name all exact compensation entries.
    for effect in effects.as_slice() {
        match effect {
            Effect::Money(_) => {
                let movement = money_iter.next().ok_or_else(|| {
                    EverNowError::internal("money effect was not recorded during the ledger pass")
                })?;
                let compensations = compensation_entries(movement, &money);
                dispatch_to_rail(
                    tx,
                    plugin,
                    scope,
                    &movement.command,
                    &movement.entry,
                    &movement.record,
                    &compensations,
                )
                .await?;
                // D114: earnings moved, inside the same transaction as the entry that moved them,
                // so the signal exists exactly when the credit does. Not counted in
                // `applied.events`, which reports what the PLUGIN asked for.
                if moves_earnings(&movement.entry) {
                    ever_now_db::OutboxWriter::append(
                        tx,
                        &ever_now_core::PendingEvent::new(
                            EARNINGS_TOPIC,
                            EARNINGS_SETTLED,
                            serde_json::json!({}),
                        ),
                    )
                    .await
                    .map_err(|error| EverNowError::Upstream {
                        service: "outbox".to_owned(),
                        message: error.to_string(),
                    })?;
                }
            }
            Effect::Event(event) => {
                ever_now_db::OutboxWriter::append(tx, event)
                    .await
                    .map_err(|error| EverNowError::Upstream {
                        service: "outbox".to_owned(),
                        message: error.to_string(),
                    })?;
                applied.events += 1;
            }
            Effect::Job(job) => {
                ever_now_db::enqueue_job(tx, job).await.map_err(|error| {
                    EverNowError::Upstream {
                        service: "jobs".to_owned(),
                        message: error.to_string(),
                    }
                })?;
                applied.jobs += 1;
            }
            // `Effect` is `#[non_exhaustive]`, so a variant added later lands here. FAIL rather
            // than skip: silently ignoring an effect a plugin asked for means the plugin believes
            // something happened that did not — and if that effect was money, the belief is
            // expensive. An error aborts the transaction, which is the safe direction.
            other => {
                return Err(EverNowError::internal(format!(
                    "plugin `{plugin}` produced effect {other:?}, which this host cannot apply — \
                     the host is older than the contract it is running"
                )));
            }
        }
    }

    debug!(plugin = plugin.as_str(), ?applied, "effects applied");
    Ok(applied)
}

/// Turns a money command into a balanced ledger entry.
///
/// The account mapping is policy and lives here rather than in the plugin, because a plugin that
/// chose its own accounts could route money anywhere while still balancing perfectly.
#[expect(
    clippy::too_many_lines,
    reason = "one exhaustive match over MoneyCommand; every arm must stay visible side by side, \
              because reading them together is how a reviewer checks the account mapping"
)]
async fn apply_money(
    tx: &mut PgConnection,
    plugin: PluginId,
    scope: &MoneyScope,
    command: &MoneyCommand,
) -> Result<AppliedMoney> {
    validate_rail_reference(command)?;
    validate_party_neutrality(command)?;

    // Every account referenced must exist before it is posted to; creating them here keeps a first
    // transaction for a new seller from failing on a missing account.
    //
    // One arm per command, each delegating to a named mapping. The split is not cosmetic: each
    // mapping is a small, separately-readable statement of *which accounts this movement touches
    // and in which direction*, which is the part a reviewer has to check line by line.
    let mut entry = match command {
        // `rail_hold` / `rail_ref` are the WORKER's business (which rail object to adopt); the
        // ledger entry is the same whether the hold was placed by a checkout or off-session.
        MoneyCommand::Hold {
            payer,
            amount,
            idempotency_key,
            rail_hold: _,
        } => map_hold(tx, scope, payer, *amount, idempotency_key).await?,

        MoneyCommand::ReleaseHold {
            hold_id,
            payer,
            amount,
        } => map_release_hold(tx, scope, hold_id, payer, *amount).await?,

        MoneyCommand::Capture {
            hold_id,
            payer,
            amount,
            idempotency_key,
            rail_ref: _,
        } => {
            map_capture(
                tx,
                scope,
                hold_id.as_deref(),
                payer,
                *amount,
                idempotency_key,
            )
            .await?
        }

        MoneyCommand::SettlePlatform {
            capture_id,
            payer,
            amount,
            purpose,
            idempotency_key,
        } => {
            map_settle_platform(
                tx,
                scope,
                capture_id,
                payer,
                *amount,
                purpose,
                idempotency_key,
            )
            .await?
        }

        MoneyCommand::SettlePassThrough {
            capture_id,
            payer,
            payee,
            amount,
            purpose,
            idempotency_key,
        } => {
            let settled = PassThrough {
                capture_id,
                buyer: payer,
                seller: payee,
                amount: *amount,
                idempotency_key,
            };
            map_settle_pass_through(tx, scope, &settled, purpose).await?
        }

        // The one command that names an entry already in the ledger, so it is posted from that entry
        // and not from the accounts the command mentions.
        MoneyCommand::ReversePassThrough {
            capture_id,
            payer,
            payee,
            amount,
            settle_key,
        } => {
            let settled = PassThrough {
                capture_id,
                buyer: payer,
                seller: payee,
                amount: *amount,
                idempotency_key: settle_key,
            };
            let (entry, record) = reverse_pass_through(tx, plugin, scope, &settled).await?;
            return Ok(AppliedMoney {
                command: command.clone(),
                entry,
                record,
            });
        }

        MoneyCommand::SettleSlice {
            capture_id,
            payer,
            payee,
            price,
            buyer_fee,
            idempotency_key,
        } => {
            let slice = Slice {
                capture_id,
                buyer: payer,
                seller: payee,
                price: *price,
                buyer_fee: *buyer_fee,
                idempotency_key,
            };
            map_settle_slice(tx, scope, &slice).await?
        }

        MoneyCommand::ReverseSlice {
            capture_id,
            payer,
            payee,
            price,
            buyer_fee,
            reversed_before,
            slice_key,
            idempotency_key,
        } => {
            let back = Slice {
                capture_id,
                buyer: payer,
                seller: payee,
                price: *price,
                buyer_fee: *buyer_fee,
                idempotency_key,
            };
            map_reverse_slice(tx, plugin, scope, &back, slice_key, *reversed_before).await?
        }

        MoneyCommand::Settle {
            capture_id,
            payer,
            payee,
            bid,
            charged,
            idempotency_key,
        } => {
            map_settle(
                tx,
                scope,
                SettleInputs {
                    capture_id,
                    buyer: payer,
                    seller: payee,
                    bid: *bid,
                    charged: *charged,
                    idempotency_key,
                },
            )
            .await?
        }

        MoneyCommand::Refund {
            capture_id,
            payer,
            amount,
            idempotency_key,
        } => map_refund(tx, scope, capture_id, payer, *amount, idempotency_key).await?,

        MoneyCommand::RefundSettled {
            refund_id,
            amount,
            idempotency_key,
        } => map_refund_settled(tx, scope, refund_id, *amount, idempotency_key).await?,

        MoneyCommand::RefundFailed {
            refund_id,
            payer,
            amount,
            idempotency_key,
        } => map_refund_failed(tx, scope, refund_id, payer, *amount, idempotency_key).await?,

        MoneyCommand::Transfer {
            payee,
            amount,
            source_capture,
            idempotency_key,
        } => map_transfer(tx, scope, payee, *amount, source_capture, idempotency_key).await?,

        MoneyCommand::Payout {
            payee,
            amount,
            idempotency_key,
        } => map_payout(tx, scope, payee, *amount, idempotency_key).await?,

        // `MoneyCommand` is `#[non_exhaustive]`. An unrecognised money command must never be
        // treated as a no-op: that would let a caller believe money moved while nothing was
        // recorded, which is the one failure this whole design exists to prevent.
        other => {
            return Err(EverNowError::money(format!(
                "money command {other:?} has no ledger mapping in this host version"
            )));
        }
    };

    // ── A money reference belongs to ONE plugin ──────────────────────────────
    //
    // Every mapping above builds its reference out of the key the plugin handed down, and every
    // plugin builds that key out of the key ITS caller supplied — the auction `{key}:capture`, the
    // ranks plugin `{key}:capture`, byte for byte. The ledger dedupes on `(kind, reference)` and
    // nothing in that chain said who was asking, so two unrelated purchases whose callers happened
    // to choose the same string were one purchase to the ledger: the second was answered with the
    // first's entries, moved no money, and still reported success. Neither plugin's own replay
    // guard could see it — the auction claims keys in `p_auction.bid_claim`, the ranks plugin in
    // `p_ranks.claim_key`, two independent key spaces in which the other's key is always fresh.
    //
    // Qualified HERE and not in each plugin, because a prefix every plugin must remember to add is
    // a rule the next plugin forgets, and forgetting it is silent. A `PluginId` is `[a-z0-9-]`
    // (`PluginId::is_valid`), so it can never contain the separator and the boundary is
    // unambiguous no matter what a plugin puts on the other side of it.
    if let Some(reference) = entry.reference.take() {
        entry.reference = Some(format!("{plugin}:{reference}"));
    }

    debug!(plugin = plugin.as_str(), kind = %entry.kind, "posting ledger entry");
    let record = ever_now_ledger::post(tx, &entry).await?;
    Ok(AppliedMoney {
        command: command.clone(),
        entry,
        record,
    })
}

/// Refuses a movement whose payer or payee is a payment rail's identifier rather than one of ours.
///
/// # Why
///
/// D30's neutrality test is *if the trait mentions a provider type, it is wrong*, and `payer` /
/// `payee` are `String` — so nothing in the type stops a caller writing `cus_1` or `acct_1` into
/// the core's vocabulary. No production path does; this is what **prevents** one from starting.
///
/// **It cannot be left to review, because the consequence is unmigratable.** [`map_hold`] builds
/// the ledger account name `holds:pending:{payer}` out of this value. A rail id reaching here does
/// not merely look wrong in a payload: it permanently names an account in the ledger's tree after
/// a Stripe customer object, in immutable hash-chained history that the no-removal rule forbids
/// rewriting, so a rail migration would have to rewrite historical references.
///
/// So it is refused **before** `ensure` creates either account — the same position, and for the
/// same reason, as the empty-reference check above.
///
/// [`MoneyCommand::foreign_party`] carries the rule and why it is stated as an underscore rather
/// than as a list of rail prefixes.
fn validate_party_neutrality(command: &MoneyCommand) -> Result<()> {
    if let Some(party) = command.foreign_party() {
        return Err(EverNowError::money(format!(
            "`{}` names `{party}` as a party, which is a payment rail's identifier and not one of \
             ours — an account id, a handle or a `guest-…`. Refusing before booking: this value \
             becomes a ledger account name, and the ledger is append-only (D30 neutrality; \
             money-path defect 6)",
            command.rail_op().as_str()
        )));
    }
    Ok(())
}

/// Refuses a rail movement whose caller-provided identity is empty before any account or entry is
/// created.
///
/// Qualifying an empty key as `plugin:` does not make it unique: every empty-key movement of that
/// kind would collapse onto the first ledger entry and only one would reach the provider. The raw
/// command is the only place this can be checked before mapping starts mutating the transaction.
fn validate_rail_reference(command: &MoneyCommand) -> Result<()> {
    let reference = match command {
        MoneyCommand::Hold {
            idempotency_key, ..
        }
        | MoneyCommand::Capture {
            idempotency_key, ..
        }
        | MoneyCommand::Refund {
            idempotency_key, ..
        }
        | MoneyCommand::Transfer {
            idempotency_key, ..
        }
        | MoneyCommand::Payout {
            idempotency_key, ..
        } => Some(idempotency_key.as_str()),
        MoneyCommand::ReleaseHold { hold_id, .. } => Some(hold_id.as_str()),
        _ => None,
    };
    if command.rail_op().is_rail_bound() && reference.is_none_or(|value| value.trim().is_empty()) {
        return Err(EverNowError::money(format!(
            "`{}` is rail-bound but carries an empty movement reference; refusing before booking \
             because retries could not be distinguished",
            command.rail_op().as_str()
        )));
    }
    Ok(())
}

/// Exact entries to reverse if this rail movement is definitively refused.
///
/// Every rail-bound movement owns its own optimistic entry. Capture additionally owns any Settle
/// — or platform settle (D93), or fee-free settle (D124) — in the same effect set that names that
/// capture's idempotency key: that allocation is funded by the capture and is equally false when the
/// capture never happens. Entry ids, not amounts or fee inputs, travel to the worker so compensation
/// reads and reverses the immutable stored postings.
fn compensation_entries(movement: &AppliedMoney, all: &[AppliedMoney]) -> Vec<serde_json::Value> {
    if !movement.command.rail_op().is_rail_bound() {
        return Vec::new();
    }

    let mut entries = vec![serde_json::json!({
        "entry_id": movement.record.id,
        "source_kind": movement.entry.kind,
    })];
    if let MoneyCommand::Capture {
        idempotency_key, ..
    } = &movement.command
    {
        entries.extend(all.iter().filter_map(|candidate| match &candidate.command {
            // A parked activation capture must not leave `revenue:ever_now:activation` booked any
            // more than a parked bid capture may leave `seller:{handle}` booked — the platform
            // settle is the same shape of allocation and is compensated by the same rule.
            MoneyCommand::Settle { capture_id, .. }
            | MoneyCommand::SettlePlatform { capture_id, .. }
            | MoneyCommand::SettlePassThrough { capture_id, .. }
                if capture_id == idempotency_key =>
            {
                Some(serde_json::json!({
                    "entry_id": candidate.record.id,
                    "source_kind": candidate.entry.kind,
                }))
            }
            _ => None,
        }));
    }
    entries
}

/// Reverses the exact immutable entries behind a definitively refused rail movement.
///
/// This path is intentionally separate from [`apply`]: a plugin may propose money, but only the
/// worker may report that the provider gave a terminal negative answer. The same capability and
/// plugin-reference checks still apply, so a corrupted job cannot turn an entry id into authority
/// over another plugin's ledger history.
///
/// # Errors
/// [`EverNowError::Forbidden`] if the plugin lacks `MoneyPropose`, an entry is not owned by it, or the
/// source kind is not one of the optimistic rail/settlement kinds; ledger/storage errors otherwise.
pub async fn compensate_terminal_failure(
    tx: &mut PgConnection,
    plugin: PluginId,
    declared: &[Capability],
    entries: &[(i64, String)],
) -> Result<usize> {
    if !declared.contains(&Capability::MoneyPropose) {
        return Err(EverNowError::forbidden(format!(
            "plugin `{plugin}` did not declare money_propose and cannot compensate money"
        )));
    }

    let owner_prefix = format!("{plugin}:");
    for (entry_id, source_kind) in entries {
        let reversal_kind = match source_kind.as_str() {
            "money.hold" => "money.hold_reversed",
            "money.hold_released" => "money.hold_release_reversed",
            "money.captured" => "money.capture_reversed",
            "money.settled" => "money.settle_reversed",
            "money.settled_platform" => "money.settle_platform_reversed",
            PASS_THROUGH => PASS_THROUGH_REVERSED,
            "money.refund_committed" => "money.refund_reversed",
            "money.transferred" => "money.transfer_reversed",
            "money.paid_out" => "money.payout_reversed",
            other => {
                return Err(EverNowError::forbidden(format!(
                    "ledger kind `{other}` is not an optimistic rail movement or its adjacent \
                     settlement and cannot be compensated by the rail worker"
                )));
            }
        };
        ever_now_ledger::reverse_entry(tx, *entry_id, source_kind, &owner_prefix, reversal_kind)
            .await?;
    }
    Ok(entries.len())
}

/// The job kind the worker's rail handler answers to.
pub const RAIL_JOB_KIND: &str = "money.rail";

/// Enqueues the rail call this entry owes, in the transaction that booked it.
///
/// # The defect this closes
///
/// The payment contract has always documented the pipeline as "apply ledgers the command and
/// enqueues a job; the job handler owns the retry, the idempotency key and posting the outcome
/// back". Only the first half existed. `apply_money` posted the entry and returned, and a job was
/// enqueued only when a *plugin* proposed one itself — so a refund was booked in the ledger,
/// recorded on the slot and mailed about, while the buyer's card was credited nothing and
/// `refunds:pending` grew by one full charge that nothing would ever clear.
///
/// # Why the enqueue is in the caller's transaction
///
/// The same rule as the outbox, for the same reason: a dispatch that could exist without the entry
/// that justifies it would move money for a bid that rolled back. Committing together makes
/// "booked" and "owed at the rail" one fact.
///
/// # Why the dedupe key is the entry's ULID
///
/// `post()` returns the **original** entry's ULID when it recognises a replayed reference, so a
/// retried apply produces the *same* dedupe key and the second enqueue is a no-op. That is why no
/// `replayed` flag is needed on the record: the identity of the entry already carries the answer.
///
/// It is also what is sent to the rail as its idempotency key — see the migration for why a
/// caller-chosen reference must never be.
async fn dispatch_to_rail(
    tx: &mut PgConnection,
    plugin: PluginId,
    scope: &MoneyScope,
    command: &MoneyCommand,
    entry: &NewEntry,
    record: &EntryRecord,
    compensation_entries: &[serde_json::Value],
) -> Result<()> {
    let op = command.rail_op();
    if !op.is_rail_bound() {
        return Ok(());
    }

    // A rail-bound movement with no reference cannot be deduplicated by the ledger, which claims
    // idempotency only for entries that carry one. Its ULID would then be fresh on every replay,
    // the dedupe key fresh with it, and one refund would be dispatched to the rail once per retry.
    //
    // Every mapping sets a reference today and none is required to; this is the invariant that
    // makes that a rule instead of a coincidence. Refusing aborts the transaction, so the entry is
    // not booked either — the safe direction, because an unbooked movement is visible as a failed
    // request while an undispatched one is invisible by construction.
    let Some(reference) = entry.reference.as_deref() else {
        return Err(EverNowError::money(format!(
            "`{}` is rail-bound ({}) but carries no reference — it could not be deduplicated, so a \
             replay would move money at the rail a second time. Refusing to book it.",
            entry.kind,
            op.as_str()
        )));
    };

    let movement_key = ever_now_db::rail_calls::movement_key(&entry.kind, reference);
    let dedupe_key = format!("rail-dispatch:{}", record.ulid);

    // The command travels verbatim. The worker re-derives the operation from it with the same
    // `rail_op()` this function used — one classification, two consumers, nothing to drift — and
    // needs the command's own fields (the payer a `RefundFailed` restores, the hold a capture
    // consumes) that no summary would carry.
    let payload = serde_json::json!({
        "command": command,
        "entry_id": record.id,
        "entry_ulid": record.ulid.to_string(),
        "movement_key": movement_key,
        "op": op.as_str(),
        "entity": scope.platform_entity.as_str(),
        "rail": scope.rail.as_str(),
        "plugin": plugin.as_str(),
        // A terminal negative answer reverses these immutable entries by id. Amounts are never
        // recomputed from whatever fee policy happens to be active when the worker runs.
        "compensation_entries": compensation_entries,
    });

    let enqueued =
        ever_now_db::enqueue_job_once(tx, &JobSpec::now(RAIL_JOB_KIND, payload), &dedupe_key)
            .await
            .map_err(|error| EverNowError::Upstream {
                service: "jobs".to_owned(),
                message: error.to_string(),
            })?;

    debug!(
        plugin = plugin.as_str(),
        kind = %entry.kind,
        op = op.as_str(),
        movement_key,
        dispatched = enqueued.is_some(),
        "rail dispatch"
    );
    Ok(())
}

/// A hold moves nothing yet: the money is blocked at the rail, not received. It is recorded so the
/// obligation is visible, as a contra-pair that nets to zero.
async fn map_hold(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    payer: &str,
    amount: Money,
    idempotency_key: &str,
) -> Result<NewEntry> {
    let pending = format!("holds:pending:{payer}");
    ensure(tx, &pending, "asset", amount).await?;
    ensure(tx, HOLDS_COUNTERPARTY, "liability", amount).await?;
    Ok(NewEntry::new(
        "money.hold",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&pending, amount),
            Posting::credit(HOLDS_COUNTERPARTY, amount)?,
        ],
    )
    .via_rail(scope.rail.clone())
    .with_reference(idempotency_key.to_owned()))
}

/// Releasing is the **exact** reversal of the hold: the same two accounts, the same amount, the
/// opposite sides.
///
/// Exactness is the whole point. The pending-hold balance is what says how much of a buyer's money
/// is blocked, and this is the most frequently travelled money path in the product — every lead
/// change on a contested auction releases the previous leader. A release that reverses less than
/// the hold placed leaves a phantom that never clears, and it does so while reporting success.
async fn map_release_hold(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    hold_id: &str,
    payer: &str,
    amount: Money,
) -> Result<NewEntry> {
    let pending = format!("holds:pending:{payer}");
    ensure(tx, &pending, "asset", amount).await?;
    ensure(tx, HOLDS_COUNTERPARTY, "liability", amount).await?;
    Ok(NewEntry::new(
        "money.hold_released",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(HOLDS_COUNTERPARTY, amount),
            Posting::credit(&pending, amount)?,
        ],
    )
    .via_rail(scope.rail.clone())
    .with_reference(hold_id.to_owned()))
}

/// Money captured from a buyer: it has arrived at the rail and is owed onward.
///
/// The credit is an **obligation**, not revenue. Nothing is earned here — a captured bid that is
/// later refunded was never Ever Now's money, which is why the fee is booked at [`map_settle`] and not
/// at capture.
///
/// # Capturing FROM a hold consumes the hold — in the same entry
///
/// A hold is recorded as a contra-pair (`holds:pending:{payer}` / `holds:counterparty`), and a
/// capture against it is that obligation becoming money received: **one event, so one entry**.
/// Booked separately, a crash between the two leaves the books claiming the buyer's money is both
/// held *and* captured. Without this arm the winner's hold survives its own capture at full
/// value, for ever; the auction's close-race test holds it.
///
/// The reversal is for the capture's full amount: this codebase has no partial capture, and if
/// one ever appears this mapping must learn the held amount explicitly rather than assume it.
async fn map_capture(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    hold_id: Option<&str>,
    payer: &str,
    amount: Money,
    idempotency_key: &str,
) -> Result<NewEntry> {
    let payable = format!("payable:{payer}");
    ensure(tx, RAIL_ACCOUNT, "asset", amount).await?;
    ensure(tx, &payable, "liability", amount).await?;

    let mut postings = vec![
        Posting::debit(RAIL_ACCOUNT, amount),
        Posting::credit(&payable, amount)?,
    ];
    if hold_id.is_some() {
        let pending = format!("holds:pending:{payer}");
        ensure(tx, &pending, "asset", amount).await?;
        ensure(tx, HOLDS_COUNTERPARTY, "liability", amount).await?;
        postings.push(Posting::debit(HOLDS_COUNTERPARTY, amount));
        postings.push(Posting::credit(&pending, amount)?);
    }
    Ok(
        NewEntry::new("money.captured", scope.platform_entity.clone(), postings)
            .via_rail(scope.rail.clone())
            .with_reference(idempotency_key.to_owned()),
    )
}

/// The inputs to a settle, grouped.
///
/// Grouped rather than passed as eight parameters because clippy is right twice over: eight
/// arguments is past the point where a caller can get the order wrong unnoticed, and `payer` next
/// to `payee` is a one-character difference guarding a transfer of money between two parties.
/// Naming them `buyer` and `seller` removes the near-miss entirely.
struct SettleInputs<'a> {
    capture_id: &'a str,
    buyer: &'a str,
    seller: &'a str,
    bid: Money,
    charged: Money,
    idempotency_key: &'a str,
}

/// Allocates a captured amount to the seller and to Ever Now's fee, discharging the buyer obligation.
///
/// # Why one entry and not three
///
/// The buyer's obligation, the seller's entitlement and Ever Now's revenue are **three views of one
/// event**. Posted separately they can disagree — a crash between two of them leaves the books
/// claiming money that exists nowhere. Posted together they cannot: the entry balances or it is
/// refused.
///
/// # Why the seller's net is derived by subtraction
///
/// The seller fee is computed once (D115's marginal rule, one round-up) and the net is the bid
/// minus it, so the two halves always sum to exactly the whole. Rounding each side independently is
/// how a fee split quietly creates or destroys a cent — invisibly on one sale, and 10,000 times on
/// 10,000 sales.
///
/// # Why the seller fee is priced HERE, under the chain lock (D115, FR-008)
///
/// The seller's rate depends on what they have already sold this calendar month, so the fee is
/// fixed at settlement, by the settlement's month, from the ledger itself. The month-to-date read
/// and the post must not interleave with another settlement for the same seller, or both price as
/// though the other had not happened; the ledger's chain lock, taken after the account ensures and
/// held to the post, serialises them without adding a lock of its own.
async fn map_settle(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    settle: SettleInputs<'_>,
) -> Result<NewEntry> {
    let SettleInputs {
        capture_id,
        buyer,
        seller: seller_account,
        bid,
        charged,
        idempotency_key,
    } = settle;

    // The buyer fee is what was charged above the bid. Derived from the real capture rather than
    // recomputed from the rate, so the entry reconciles against money that actually moved.
    let buyer_fee = charged.checked_sub(bid)?;

    // Cross-check it against the schedule. The buyer fee was quoted once and frozen at checkout
    // (FR-004) from the buyer's month at THAT moment, so settlement cannot recompute it; it can
    // still refuse a fee no volume could have produced — every legitimate fee lies between the
    // all-Pro and the all-Starter figure for this bid. Outside that range the charge was built
    // under a rate that is not in force: a real upstream bug, and one that would otherwise be
    // silently absorbed into Ever Now's revenue.
    if !scope.fees.buyer.admits(bid, buyer_fee)? {
        return Err(EverNowError::money(format!(
            "capture `{capture_id}` charged a buyer fee of {buyer_fee:?}, outside the schedule in \
             force for a bid of {bid:?} — refusing to settle rather than book the difference as \
             revenue"
        )));
    }

    let payable = format!("payable:{buyer}");
    let seller = format!("seller:{seller_account}");
    ensure(tx, &payable, "liability", charged).await?;
    ensure(tx, &seller, "liability", charged).await?;
    ensure(tx, FEES_BUYER, "revenue", charged).await?;
    ensure(tx, FEES_SELLER, "revenue", charged).await?;

    let seller_fee = seller_fee_now(tx, scope, seller_account, bid).await?;
    let seller_net = bid.checked_sub(seller_fee)?;

    // charged − seller_net − buyer_fee − seller_fee
    //   = (bid + buyer_fee) − (bid − seller_fee) − buyer_fee − seller_fee
    //   = 0, exactly, for every input. The ledger's own balance check is the backstop.
    Ok(NewEntry::new(
        "money.settled",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&payable, charged),
            Posting::credit(&seller, seller_net)?,
            Posting::credit(FEES_BUYER, buyer_fee)?,
            Posting::credit(FEES_SELLER, seller_fee)?,
        ],
    )
    .with_reference(format!("{capture_id}:{idempotency_key}")))
}

/// The fee on a price this seller settles now, from their month so far (D115).
///
/// Takes the chain lock and keeps it to the post, so call it after every [`ensure`] of the entry.
async fn seller_fee_now(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    seller: &str,
    price: Money,
) -> Result<Money> {
    ever_now_ledger::lock_tail(tx).await?;
    let now: time::OffsetDateTime = sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut *tx)
        .await
        .map_err(|error| EverNowError::Upstream {
            service: "postgres".to_owned(),
            message: error.to_string(),
        })?;
    let volume = crate::fees::seller_month_volume(
        tx,
        scope.linkage.as_deref(),
        seller,
        ever_now_core::month_start(now),
    )
    .await?;
    scope.fees.seller.fee(price, volume)
}

/// One part of a sale that is paid out as its time is used, and what a correction takes back of one.
const SLICE: &str = "money.settled_slice";
const SLICE_REVERSED: &str = "money.slice_reversed";

/// A part of a sale: between whom, how much of the price and of the buyer fee, under which key.
struct Slice<'a> {
    capture_id: &'a str,
    buyer: &'a str,
    seller: &'a str,
    price: Money,
    buyer_fee: Money,
    idempotency_key: &'a str,
}

impl Slice<'_> {
    /// Refuses a part that is no part: nothing at all, or a negative side.
    fn check(&self) -> Result<Money> {
        let total = self.price.checked_add(self.buyer_fee)?;
        if self.price.minor() < 0 || self.buyer_fee.minor() < 0 || !total.is_positive() {
            return Err(EverNowError::money(format!(
                "a part of {} and a buyer fee of {} of `{}` moves nothing",
                self.price, self.buyer_fee, self.capture_id
            )));
        }
        Ok(total)
    }

    fn reference(&self) -> String {
        format!("{}:{}", self.capture_id, self.idempotency_key)
    }
}

/// Part of a captured sale becomes its seller's (spec 039 FR-013): [`map_settle`]'s entry, for a slice.
///
/// Nothing here can know how much of the sale was settled before: the plugin that holds the sale
/// draws it under a row lock and takes each slice as the difference of two running totals
/// ([`Money::share_of`]), so they add up to the capture and never past it.
async fn map_settle_slice(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    slice: &Slice<'_>,
) -> Result<NewEntry> {
    let total = slice.check()?;
    let payable = format!("payable:{}", slice.buyer);
    let seller = format!("seller:{}", slice.seller);
    ensure(tx, &payable, "liability", total).await?;
    ensure(tx, &seller, "liability", total).await?;
    ensure(tx, FEES_BUYER, "revenue", total).await?;
    ensure(tx, FEES_SELLER, "revenue", total).await?;
    let seller_fee = seller_fee_now(tx, scope, slice.seller, slice.price).await?;
    Ok(NewEntry::new(
        SLICE,
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&payable, total),
            Posting::credit(&seller, slice.price.checked_sub(seller_fee)?)?,
            Posting::credit(FEES_BUYER, slice.buyer_fee)?,
            Posting::credit(FEES_SELLER, seller_fee)?,
        ],
    )
    .with_reference(slice.reference()))
}

/// Takes part of a slice back from its seller (spec 039 FR-015).
///
/// The slice is read from the ledger, under the reference [`map_settle_slice`] gave it, so the two
/// parties and the ceiling are what was booked and not what the command says. The seller fee returns
/// in the proportion of the price that returns, over a running total and rounded up: whole when the
/// whole slice is back, in however many steps, and never more than it was.
async fn map_reverse_slice(
    tx: &mut PgConnection,
    plugin: PluginId,
    scope: &MoneyScope,
    back: &Slice<'_>,
    slice_key: &str,
    reversed_before: Money,
) -> Result<NewEntry> {
    let total = back.check()?;
    let reference = format!("{plugin}:{}:{slice_key}", back.capture_id);
    let booked = ever_now_ledger::booked_entry(tx, SLICE, &reference)
        .await?
        .ok_or_else(|| {
            EverNowError::money(format!(
                "no slice is booked as `{reference}`, so there is none to take back"
            ))
        })?;
    let payable = format!("payable:{}", back.buyer);
    let seller = format!("seller:{}", back.seller);
    let credited = |account: &str| -> Result<Money> {
        let leg = booked
            .postings
            .iter()
            .find(|leg| leg.account == account)
            .ok_or_else(|| {
                EverNowError::money(format!(
                    "the slice booked as `{reference}` names no `{account}`; it is not taken back"
                ))
            })?;
        Money::zero(leg.amount.currency()).checked_sub(leg.amount)
    };
    credited(&payable)?;
    let seller_fee = credited(FEES_SELLER)?;
    let price = credited(&seller)?.checked_add(seller_fee)?;
    let reversed_after = reversed_before.checked_add(back.price)?;
    if reversed_before.minor() < 0
        || reversed_after.checked_gt(price)?
        || back.buyer_fee.checked_gt(credited(FEES_BUYER)?)?
    {
        return Err(EverNowError::money(format!(
            "the slice booked as `{reference}` was {price}; {reversed_after} of it cannot be taken \
             back"
        )));
    }
    let fee_back = if price.is_zero() {
        seller_fee
    } else {
        seller_fee
            .share_of_rounded_up(reversed_after.minor(), price.minor())?
            .checked_sub(seller_fee.share_of_rounded_up(reversed_before.minor(), price.minor())?)?
    };
    ensure(tx, &payable, "liability", total).await?;
    ensure(tx, &seller, "liability", total).await?;
    Ok(NewEntry::new(
        SLICE_REVERSED,
        scope.platform_entity.clone(),
        vec![
            Posting::credit(&payable, total)?,
            Posting::debit(&seller, back.price.checked_sub(fee_back)?),
            Posting::debit(FEES_BUYER, back.buyer_fee),
            Posting::debit(FEES_SELLER, fee_back),
        ],
    )
    .with_reference(back.reference()))
}

/// A captured PLATFORM charge becomes Ever Now's revenue in one entry (D93: the Account Activation
/// SKU has no seller, no buyer fee and no seller fee).
///
/// Deliberately not [`map_settle`]: that arm cross-checks `charged − bid` against the buyer
/// schedule in force and would refuse an activation as a fee mismatch, because D93 rules that
/// there IS no fee. Rank claims settle here too (D115: a $5 rank costs $5, purpose `ranks`). The whole captured amount discharges the buyer's obligation and lands in
/// `revenue:ever_now:{purpose}`, which keeps activation revenue separate from marketplace fees in
/// every report — "what did we earn from activations" is a question D93's
/// own arithmetic asks, and pooling it into `fees:ever_now:buyer` would make it unanswerable.
async fn map_settle_platform(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    capture_id: &str,
    payer: &str,
    amount: Money,
    purpose: &str,
    idempotency_key: &str,
) -> Result<NewEntry> {
    if purpose.is_empty()
        || !purpose
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(EverNowError::money(format!(
            "platform settle purpose `{purpose}` must be lowercase letters, digits and hyphens — \
             it names a revenue account"
        )));
    }
    let payable = format!("payable:{payer}");
    let revenue = format!("revenue:ever_now:{purpose}");
    ensure(tx, &payable, "liability", amount).await?;
    ensure(tx, &revenue, "revenue", amount).await?;
    Ok(NewEntry::new(
        "money.settled_platform",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&payable, amount),
            Posting::credit(&revenue, amount)?,
        ],
    )
    .with_reference(format!("{capture_id}:{idempotency_key}")))
}

/// The entry of a charge owed whole to its payee, and the one that undoes it. In neither
/// `ever_now_ledger::EARNED_ENTRY_KINDS` nor any fee: a trial's fee is not a price of time, so it
/// counts toward no month, no badge and no board (spec 040 FR-013).
const PASS_THROUGH: &str = "money.settled_pass_through";
const PASS_THROUGH_REVERSED: &str = "money.settle_pass_through_reversed";

/// A fee-free settlement: what it allocates, between whom, and under which key.
struct PassThrough<'a> {
    capture_id: &'a str,
    buyer: &'a str,
    seller: &'a str,
    amount: Money,
    idempotency_key: &'a str,
}

/// A captured charge becomes its payee's in one entry, whole (spec 040 FR-012, D124).
///
/// Every other sale pays two fees, so leaving them out is an exemption and this is where it is
/// granted: by the purpose, against the list in `ever_now_core`, and never because a plugin asked. A
/// plugin that could name its own purpose could sell time with no fee on it.
async fn map_settle_pass_through(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    settled: &PassThrough<'_>,
    purpose: &str,
) -> Result<NewEntry> {
    if !ever_now_core::PASS_THROUGH_PURPOSES.contains(&purpose) {
        return Err(EverNowError::money(format!(
            "a charge is settled without a fee only for {}; `{purpose}` is not one of them",
            ever_now_core::PASS_THROUGH_PURPOSES.join(", ")
        )));
    }
    if !settled.amount.is_positive() {
        return Err(EverNowError::money(format!(
            "a fee-free settlement of {} settles nothing",
            settled.amount
        )));
    }
    let payable = format!("payable:{}", settled.buyer);
    let seller = format!("seller:{}", settled.seller);
    ensure(tx, &payable, "liability", settled.amount).await?;
    ensure(tx, &seller, "liability", settled.amount).await?;
    Ok(NewEntry::new(
        PASS_THROUGH,
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&payable, settled.amount),
            Posting::credit(&seller, settled.amount)?,
        ],
    )
    .with_reference(format!(
        "{}:{}",
        settled.capture_id, settled.idempotency_key
    )))
}

/// Takes a fee-free settlement back from its payee, exactly (spec 040 FR-016).
///
/// The entry is found under the reference [`map_settle_pass_through`] gave it, qualified with the
/// plugin that booked it, and its stored postings are negated, so nothing here is recomputed. The
/// command's own parties and amount are checked against those postings first: a caller that names
/// other ones is asking about another settlement, and is refused rather than answered with this one.
///
/// Undoing it twice posts once. So does a reversal the rail's refusal already made, because both
/// write the reference `ever_now_ledger::reverse_entry` derives from the entry they undo.
async fn reverse_pass_through(
    tx: &mut PgConnection,
    plugin: PluginId,
    scope: &MoneyScope,
    settled: &PassThrough<'_>,
) -> Result<(NewEntry, EntryRecord)> {
    let owner = format!("{plugin}:");
    let reference = format!("{owner}{}:{}", settled.capture_id, settled.idempotency_key);
    let booked = ever_now_ledger::booked_entry(tx, PASS_THROUGH, &reference)
        .await?
        .ok_or_else(|| {
            EverNowError::money(format!(
                "no fee-free settlement is booked as `{reference}`, so there is none to undo"
            ))
        })?;
    let expected = [
        Posting::debit(format!("payable:{}", settled.buyer), settled.amount),
        Posting::credit(format!("seller:{}", settled.seller), settled.amount)?,
    ];
    if booked.postings != expected {
        return Err(EverNowError::money(format!(
            "the settlement booked as `{reference}` moved another amount or names other parties; \
             it is not undone"
        )));
    }
    let record =
        ever_now_ledger::reverse_entry(tx, booked.id, PASS_THROUGH, &owner, PASS_THROUGH_REVERSED)
            .await?;
    let entry = NewEntry::new(
        PASS_THROUGH_REVERSED,
        scope.platform_entity.clone(),
        vec![
            Posting::credit(&expected[0].account, settled.amount)?,
            Posting::debit(&expected[1].account, settled.amount),
        ],
    );
    Ok((entry, record))
}

/// A refund **committed** — the rail has accepted it, but it has not landed yet.
///
/// Posted as pending rather than issued because a refund can and does fail (an expired or closed
/// card is a documented outcome). Booking it as complete at this point is what made the ledger
/// claim a buyer had been repaid while Ever Now still held the money.
async fn map_refund(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    capture_id: &str,
    payer: &str,
    amount: Money,
    idempotency_key: &str,
) -> Result<NewEntry> {
    let payable = format!("payable:{payer}");
    ensure(tx, &payable, "liability", amount).await?;
    ensure(tx, REFUNDS_PENDING, "liability", amount).await?;
    Ok(NewEntry::new(
        "money.refund_committed",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&payable, amount),
            Posting::credit(REFUNDS_PENDING, amount)?,
        ],
    )
    .via_rail(scope.rail.clone())
    .with_reference(format!("{capture_id}:{idempotency_key}")))
}

/// The rail confirmed the refund reached the buyer: pending becomes issued.
async fn map_refund_settled(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    refund_id: &str,
    amount: Money,
    idempotency_key: &str,
) -> Result<NewEntry> {
    ensure(tx, REFUNDS_PENDING, "liability", amount).await?;
    ensure(tx, REFUNDS_ISSUED, "liability", amount).await?;
    Ok(NewEntry::new(
        "money.refund_settled",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(REFUNDS_PENDING, amount),
            Posting::credit(REFUNDS_ISSUED, amount)?,
        ],
    )
    .via_rail(scope.rail.clone())
    .with_reference(format!("{refund_id}:{idempotency_key}")))
}

/// The rail **rejected** the refund: the obligation to the buyer is restored.
///
/// This is the arm whose absence made the books lie. Without it a failed refund left the ledger
/// asserting the buyer had their money back while it sat, unmoved, at the rail.
async fn map_refund_failed(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    refund_id: &str,
    payer: &str,
    amount: Money,
    idempotency_key: &str,
) -> Result<NewEntry> {
    let payable = format!("payable:{payer}");
    ensure(tx, REFUNDS_PENDING, "liability", amount).await?;
    ensure(tx, &payable, "liability", amount).await?;
    Ok(NewEntry::new(
        "money.refund_failed",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(REFUNDS_PENDING, amount),
            Posting::credit(&payable, amount)?,
        ],
    )
    .via_rail(scope.rail.clone())
    .with_reference(format!("{refund_id}:{idempotency_key}")))
}

/// A tranche of settled money moving toward a seller at the rail, against a named capture.
async fn map_transfer(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    payee: &str,
    amount: Money,
    source_capture: &str,
    idempotency_key: &str,
) -> Result<NewEntry> {
    let seller = format!("seller:{payee}");
    ensure(tx, RAIL_ACCOUNT, "asset", amount).await?;
    ensure(tx, &seller, "liability", amount).await?;
    Ok(NewEntry::new(
        "money.transferred",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&seller, amount),
            Posting::credit(RAIL_ACCOUNT, amount)?,
        ],
    )
    .via_rail(scope.rail.clone())
    .with_reference(format!("{source_capture}:{idempotency_key}")))
}

/// Money actually leaving for the seller's bank — the end of D3's trust ladder.
///
/// Kept distinct from [`map_settle`] because "owed" and "paid" are different facts, and the gap
/// between them is the **undisbursed balance** that D1's pro-rata refund protection is drawn from.
/// Merge the two and that number stops existing.
async fn map_payout(
    tx: &mut PgConnection,
    scope: &MoneyScope,
    payee: &str,
    amount: Money,
    idempotency_key: &str,
) -> Result<NewEntry> {
    let seller = format!("seller:{payee}");
    ensure(tx, &seller, "liability", amount).await?;
    ensure(tx, RAIL_ACCOUNT, "asset", amount).await?;
    Ok(NewEntry::new(
        "money.paid_out",
        scope.platform_entity.clone(),
        vec![
            Posting::debit(&seller, amount),
            Posting::credit(RAIL_ACCOUNT, amount)?,
        ],
    )
    .via_rail(scope.rail.clone())
    .with_reference(idempotency_key.to_owned()))
}

/// Creates an account if it does not exist, **in the currency of the money about to be posted**.
///
/// A literal `"USD"` here would make a EUR capture silently post into a USD account: not a crash, just a wrong number, which is the worse failure. Taking it from the
/// amount makes the account's currency a consequence of the money rather than an assumption about
/// it.
async fn ensure(tx: &mut PgConnection, key: &str, kind: &str, amount: Money) -> Result<()> {
    ever_now_ledger::ensure_account(tx, key, kind, amount.currency().code()).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use ever_now_core::{Currency, Money, MoneyCommand, PendingEvent};
    use ever_now_plugin_api::{Capability, Effects, PluginId};
    use serde_json::json;

    const AUCTION: PluginId = PluginId::new("auction");

    /// `EVER_NOW_PAYMENTS_PROVIDER` (Ever Pay spec 008's spelling) names the same setting as
    /// `EVER_NOW_RAIL`: either alone selects, both equal select, both different refuse.
    #[test]
    fn the_payments_provider_alias_names_the_same_rail_or_refuses() {
        use super::resolve_rail;
        let picked = |rail, alias| resolve_rail(rail, alias).ok().flatten();
        assert_eq!(picked(Some("ever-pay"), None).as_deref(), Some("ever-pay"));
        assert_eq!(picked(None, Some("ever-pay")).as_deref(), Some("ever-pay"));
        assert_eq!(
            picked(Some("ever-pay"), Some("ever-pay")).as_deref(),
            Some("ever-pay")
        );
        assert!(matches!(resolve_rail(None, None), Ok(None)));
        assert!(matches!(resolve_rail(Some(" "), None), Ok(None)));
        assert!(
            resolve_rail(Some("stripe"), Some("ever-pay"))
                .is_err_and(|refused| refused.to_string().contains("EVER_NOW_PAYMENTS_PROVIDER")),
            "two different providers must refuse, never pick one"
        );
    }

    /// The capability check runs before any storage is touched, which is why it can be tested
    /// with no database at all — and why a forbidden set cannot have applied half of itself.
    #[test]
    fn a_forbidden_effect_is_refused_before_anything_is_applied() {
        let effects = Effects::none()
            .event(PendingEvent::new(
                "profile:maria",
                "time.bid_placed",
                json!({}),
            ))
            .money(MoneyCommand::Transfer {
                payee: "seller-1".into(),
                amount: Money::from_minor(9_000, Currency::Usd),
                source_capture: "ch_1".into(),
                idempotency_key: "k".into(),
            });

        // Declares DbOwnSchema (so the event alone would be fine) but not MoneyPropose.
        let error = effects
            .check_permitted(AUCTION, &[Capability::DbOwnSchema])
            .expect_err("must be refused");
        assert!(error.to_string().contains("MoneyPropose"), "got {error}");
    }
}
