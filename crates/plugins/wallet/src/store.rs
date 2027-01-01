// SPDX-License-Identifier: Apache-2.0
//! The wallet's read model: one view over the ledger, and the D3 tier that sets its guard.
//!
//! Same contract as the profiles store: every function takes `&mut PgConnection` so the API can
//! compose a wallet read with whatever else the request does, and the rules live HERE — the one
//! place every caller passes through — rather than in the HTTP layer.
//!
//! **Ever Now holds no stored value (D2).** Nothing in this module keeps a balance; every number in
//! [`WalletView`] is derived from `ledger_posting` at read time. The only thing this plugin owns
//! is the seller's D3 tier, which is not money.

use ever_now_core::{Currency, EverNowError, Result};
use sqlx::{PgConnection, Row};
use time::{Duration, OffsetDateTime};

/// The entry kinds that make up "earned" — **mirrored** from `ever_now_ledger::EARNED_ENTRY_KINDS`.
///
/// Mirrored rather than imported: this plugin depends on `ever-now-ledger` only as a
/// dev-dependency, and no plugin in this workspace has a runtime dependency on it. Adding one to
/// share two string literals is a layering decision of its own, not something to slip into a
/// bug fix. What keeps the two honest is a test in `crates/plugins/wallet/tests/wallet.rs`, which
/// already links both crates and asserts them equal — so a change to one is a red build, not a
/// slow drift between two figures the product presents as the same number.
pub const EARNED_ENTRY_KINDS: [&str; 4] = [
    "money.settled",
    "money.settle_reversed",
    "money.settled_slice",
    "money.slice_reversed",
];

/// The entry kinds that make up "paid out": money that left toward the seller, net of what came
/// back.
///
/// A **family**, like the one above, and for the same reason. `money.transferred` and
/// `money.paid_out` post a positive (debit) leg on the seller; their reversals post a negative
/// one. Netting them means a transfer the rail declined leaves this figure where it started,
/// instead of reporting a payout to a seller who was never paid — which is what the sign test did,
/// and it rendered a "Paid out" row on the dashboard of somebody who had received nothing.
///
/// No counterpart in the ledger crate: `credited_totals` answers one question and this is the
/// other half of the wallet's own arithmetic.
pub const DISBURSEMENT_ENTRY_KINDS: [&str; 4] = [
    "money.paid_out",
    "money.transferred",
    "money.payout_reversed",
    "money.transfer_reversed",
];

/// The entry kinds of money the seller is owed whole, with no fee taken, **mirrored** from
/// `ever_now_ledger::PASS_THROUGH_ENTRY_KINDS` for the reason [`EARNED_ENTRY_KINDS`] is, and held to
/// it by the same test.
///
/// A trial's verification fee (D124). It is the seller's money, so it is in the balance; it is no
/// price of time, so it is not in "earned", which the public boards count with.
pub const TRIAL_FEE_ENTRY_KINDS: [&str; 2] = [
    "money.settled_pass_through",
    "money.settle_pass_through_reversed",
];

/// The payout guard in force for a D3 trust tier, in hours.
///
/// **The ladder lives here and nowhere else** (D3):
///
/// | Tier | | Guard |
/// |---|---|---|
/// | 0 | New seller — Stripe Express KYC is the mandatory baseline | 72 h |
/// | 1 | ID verified — plus a Stripe Identity document check | 24 h |
/// | 2 | Proven — plus N clean sales, no disputes, minimum account age | 0 ("transfer at win") |
///
/// One function rather than a number repeated at each call site, so the wallet a seller reads and
/// the payout job that later moves their money cannot disagree about when it may move.
///
/// An unrecognised tier falls back to the STRICTEST guard, never the loosest: a rung this build
/// does not know about must not buy anybody a faster payout.
#[must_use]
pub const fn guard_hours(tier: i16) -> i64 {
    match tier {
        1 => 24,
        2 => 0,
        _ => 72,
    }
}

/// A seller's money as the wallet page renders it.
///
/// The field names ARE the wire contract of `GET /v1/my/wallet`; renaming one is an API change.
#[derive(Debug, Clone, serde::Serialize)]
pub struct WalletView {
    /// The seller whose wallet this is.
    pub handle: String,
    /// The currency every amount below is denominated in. Read off the postings, never assumed
    /// (D72: Ever Now converts nothing, anywhere).
    pub currency: Currency,
    /// Everything ever settled TO this seller for work sold, less any settlement later unwound.
    /// A payout never reduces it: "earned on Ever Now" is a fact about sales, not about a bank
    /// transfer. Nor does a REFUSED payout raise it — see [`EARNED_ENTRY_KINDS`].
    pub earned_minor: i64,
    /// Everything that has ever left toward this seller **and stayed gone**, as a positive number.
    /// A transfer the rail declined is reversed, and the pair nets to nothing here rather than
    /// leaving this figure claiming money that came back.
    pub paid_out_minor: i64,
    /// The fees of paid trials, less any given back. The seller's in full, and apart from
    /// [`WalletView::earned_minor`] because a trial's fee is not a price of time (D124).
    pub trial_fees_minor: i64,
    /// `earned + trial_fees − paid_out`: what the ledger still records as owed to this seller.
    pub balance_minor: i64,
    /// The part of the balance still inside the D3 guard window for [`WalletView::tier`], capped
    /// at [`WalletView::balance_minor`]: money that has already been paid out cannot also be held.
    pub held_minor: i64,
    /// **The part of the balance a buyer has refused, and which is therefore frozen** — D76's
    /// "the seller is not paid while this is open", stated on the panel where that money is
    /// displayed.
    ///
    /// A refusal moves no money (`crates/api/src/slots.rs`: *"No money moves here, ever"*), so
    /// this figure cannot be derived from the ledger the other four are derived from. It is
    /// composed by the caller out of `p_auction`'s disputed, settled sales — see
    /// [`wallet_with_refusals`], which is the only function that can set it.
    ///
    /// Zero on the plain [`wallet`] read, which is what makes that function's silence honest
    /// rather than wrong: it says "this read did not ask about refusals", not "there are none".
    pub frozen_minor: i64,
    /// How many sales that frozen money came from — a count, so the sentence beside the figure can
    /// say "one sale" rather than making the seller work out whether it is one or five.
    pub frozen_slots: i64,
    /// `balance − (held ∪ frozen)` — what a payout could move once the rail exists.
    ///
    /// It is a UNION and not a sum: a sale that settled an hour ago and was refused this morning
    /// is inside its payout guard *and* frozen, and subtracting it twice would tell the seller
    /// that other, perfectly good money is unavailable. [`wallet_with_refusals`] does the
    /// inclusion–exclusion; the plain [`wallet`] read has an empty frozen set and the identity
    /// collapses to `balance − held`, exactly as before.
    pub available_minor: i64,
    /// The seller's D3 trust tier: `0` new, `1` ID-verified, `2` proven.
    pub tier: i16,
    /// The guard in force for [`WalletView::tier`], in hours — see [`guard_hours`].
    pub guard_hours: i64,
}

fn upstream(error: impl core::fmt::Display) -> EverNowError {
    EverNowError::Upstream {
        service: "postgres".to_owned(),
        message: error.to_string(),
    }
}

/// The seller's stored D3 tier, or `0` for a seller nobody has assessed yet.
///
/// A missing row IS tier 0 (D3's "New seller" baseline), so reading the tier of a seller who has
/// never been through KYC does not write one.
///
/// # Errors
/// [`EverNowError::Upstream`] on a storage failure.
pub async fn tier(conn: &mut PgConnection, handle: &str) -> Result<i16> {
    let row = sqlx::query("SELECT tier FROM p_wallet.seller WHERE handle = $1")
        .bind(handle)
        .fetch_optional(&mut *conn)
        .await
        .map_err(upstream)?;
    row.map_or(Ok(0), |row| row.try_get("tier").map_err(upstream))
}

/// Records the tier an assessment granted, stamping every rung of the ladder it certifies.
///
/// The only writer of a tier. Nothing a seller can do reaches this: tier 1 is the outcome of a
/// Stripe Identity check and tier 2 the outcome of a history assessment, which is what makes the
/// faster payout mean anything.
///
/// D3's ladder is CUMULATIVE — tier 2 is tier 1 plus a clean history — so granting a rung stamps
/// the rungs it implies. `COALESCE` keeps the ORIGINAL date where one exists: when a seller proved
/// their identity is a fact, not a field for a later assessment to refresh.
///
/// # Errors
/// [`EverNowError::Invalid`] for a tier outside D3's ladder; [`EverNowError::Upstream`] on storage.
pub async fn set_tier(
    conn: &mut PgConnection,
    handle: &str,
    tier: i16,
    now: OffsetDateTime,
) -> Result<()> {
    if !(0..=2).contains(&tier) {
        return Err(EverNowError::invalid(
            "a payout tier is 0 (new), 1 (ID-verified) or 2 (proven). D3's ladder has no other \
             rungs",
        ));
    }
    let id_verified_at = (tier >= 1).then_some(now);
    let proven_at = (tier >= 2).then_some(now);
    sqlx::query(
        "INSERT INTO p_wallet.seller (handle, tier, id_verified_at, proven_at, updated_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (handle) DO UPDATE SET
             tier           = $2,
             id_verified_at = COALESCE(seller.id_verified_at, $3),
             proven_at      = COALESCE(seller.proven_at, $4),
             updated_at     = $5",
    )
    .bind(handle)
    .bind(tier)
    .bind(id_verified_at)
    .bind(proven_at)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// A seller's wallet, computed from the ledger at `now`.
///
/// `now` is a parameter rather than a call to the clock because the guard window is the whole
/// point of this function: a caller must be able to ask "what would this look like in 73 hours?"
/// without waiting 73 hours.
///
/// # What the numbers mean
///
/// The seller's money is the liability account `seller:{handle}` (see `plugin-host::apply`).
/// Credits to it are NEGATIVE postings and debits positive — the ledger's convention, mirrored
/// from `ever_now_ledger::credited_totals` rather than restated, so a change to that convention
/// breaks both together instead of leaving this one quietly inverted.
///
/// 🔑 **Which ENTRIES count is the question, not which sign.** Both figures are netted over a
/// family of kinds — [`EARNED_ENTRY_KINDS`] and [`DISBURSEMENT_ENTRY_KINDS`] — because
/// `reverse_entry` negates every leg, so a reversal's sign is the opposite of its meaning: a
/// refused payout posts a credit and is not an earning. The two lists are mirrored from the
/// ledger's rather than shared, because this plugin has `ever-now-ledger` as a dev-dependency only
/// and a runtime edge from a plugin to the ledger is an architecture decision, not a detail. The
/// pairing is asserted in `crates/plugins/wallet/tests/wallet.rs`, which links both crates — the
/// same idiom the refusal-refund constant uses.
///
/// `held` is the earned entries whose `occurred_at` is still inside the guard window. The guard
/// attaches to the settled money, never to the slot that produced it (D50): measuring a 72-hour
/// hold against a six-minute block would be absurd.
///
/// # Errors
/// [`EverNowError::Invalid`] if this seller's account somehow carries postings in more than one
/// currency — a summed mixed-currency balance is the worst bug this code could ship, so it refuses
/// rather than adds; [`EverNowError::Upstream`] on a storage failure.
///
/// That refusal is a BACKSTOP, not a live path: `ledger_posting_currency_matches` already rejects
/// a posting whose currency differs from its account's, so today the state cannot be reached. It
/// is written anyway because the trigger is the thing that would be removed, and the failure mode
/// it prevents — silently adding units that are not comparable (D72) — is invisible in the output.
pub async fn wallet(
    conn: &mut PgConnection,
    handle: &str,
    now: OffsetDateTime,
) -> Result<WalletView> {
    wallet_with_refusals(conn, handle, now, &[]).await
}

/// One sale the seller has been credited for and the buyer has since refused.
///
/// The wallet plugin may not read `p_auction` (D21.1), and a refusal writes nothing to the ledger
/// this module derives everything else from — so the caller composes these from the auction
/// plugin's own `store::frozen_by_refusal` and the fee policy in force, and hands them in. The
/// reconciliation needs *how much* is frozen and *when it settled*, so money that is inside its
/// payout guard AND frozen is subtracted once rather than twice. A sale credited in parts as its hours
/// are used (spec 039) is one of these per part, which is why each names its sale.
#[derive(Debug, Clone)]
pub struct Refusal {
    /// The sale, which a seller is told the number of.
    pub slot_id: String,
    /// The seller's NET on that sale — what the ledger actually credited `seller:{handle}`, not
    /// the bid and not the charge. Composed with the same `Money::split_rate` the applier used, so
    /// this figure and the credit it describes can never round apart.
    pub net_minor: i64,
    /// When that credit was posted. Read against the same guard cutoff `held` is measured with.
    pub settled_at: OffsetDateTime,
}

/// One credit whose payout guard counts from a later moment than the credit itself: a trial's fee, from
/// the trial's START (spec 040 FR-015), and used hours, from the day after their report (spec 039
/// FR-016). Only the auction plugin knows that moment, so the caller hands it in, as it does a
/// [`Refusal`].
#[derive(Debug, Clone, Copy)]
pub struct GuardedLater {
    /// The seller's part, as the ledger credited it.
    pub amount_minor: i64,
    /// When that credit was posted.
    pub settled_at: OffsetDateTime,
    /// When its guard starts to count.
    pub guard_from: OffsetDateTime,
}

/// [`wallet_with`], for a caller with no credit guarded later to hand in.
///
/// # Errors
/// Same as [`wallet`].
pub async fn wallet_with_refusals(
    conn: &mut PgConnection,
    handle: &str,
    now: OffsetDateTime,
    refusals: &[Refusal],
) -> Result<WalletView> {
    wallet_with(conn, handle, now, refusals, &[]).await
}

/// [`wallet`], plus the refusals and the later guards the caller found — the read `GET /v1/my/wallet`
/// performs.
///
/// # Why a refusal changes `available` and not `held`
///
/// They answer different questions and a seller acts on both. `held` is *"this money is new"* and
/// resolves by waiting; `frozen` is *"a buyer says this sale did not happen"* and resolves only
/// when somebody decides. Folding the second into the first would tell a seller their money
/// becomes payable in 72 hours when it may never become payable at all — which is the sentence
/// this function exists to stop the panel printing.
///
/// `available` must exclude both, because it is what a payout may move and D76 is unambiguous that
/// a refused sale is not paid out. It is computed by inclusion–exclusion: a sale can be inside its
/// guard window and refused at the same time, so `balance − held − frozen` would double-subtract
/// and understate what the seller may draw.
///
/// A trial's fee is held until the guard has passed since the trial STARTED. One that was credited
/// inside the guard is already in the ledger's own sum, so only the others are added here.
///
/// # Errors
/// Same as [`wallet`].
pub async fn wallet_with(
    conn: &mut PgConnection,
    handle: &str,
    now: OffsetDateTime,
    refusals: &[Refusal],
    later: &[GuardedLater],
) -> Result<WalletView> {
    let tier = tier(&mut *conn, handle).await?;
    let guard = guard_hours(tier);
    let cutoff = now - Duration::hours(guard);
    let account = format!("seller:{handle}");

    // LEFT JOIN from the account so an account that exists but has never been posted to still
    // yields its currency; `GROUP BY` on the posting currency is what surfaces a mixed account as
    // more than one row instead of silently summing across units.
    let rows = sqlx::query(
        "SELECT COALESCE(p.currency, a.currency) AS currency,
                COALESCE(SUM(CASE WHEN e.kind = ANY($3) THEN -p.amount_minor ELSE 0 END), 0)
                    ::bigint AS earned,
                COALESCE(SUM(CASE WHEN e.kind = ANY($4) THEN  p.amount_minor ELSE 0 END), 0)
                    ::bigint AS paid_out,
                COALESCE(SUM(CASE WHEN e.kind = ANY($5) THEN -p.amount_minor ELSE 0 END), 0)
                    ::bigint AS trial_fees,
                COALESCE(SUM(CASE WHEN (e.kind = ANY($3) OR e.kind = ANY($5))
                                       AND e.occurred_at > $2
                                  THEN -p.amount_minor ELSE 0 END), 0)::bigint AS held
         FROM ledger_account a
         LEFT JOIN ledger_posting p ON p.account_id = a.id
         LEFT JOIN ledger_entry   e ON e.id = p.entry_id
         WHERE a.key = $1
         GROUP BY COALESCE(p.currency, a.currency)",
    )
    .bind(&account)
    .bind(cutoff)
    .bind(&EARNED_ENTRY_KINDS[..])
    .bind(&DISBURSEMENT_ENTRY_KINDS[..])
    .bind(&TRIAL_FEE_ENTRY_KINDS[..])
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;

    if rows.len() > 1 {
        let mut codes = rows
            .iter()
            .map(|row| row.try_get::<String, _>("currency").map_err(upstream))
            .collect::<Result<Vec<_>>>()?;
        codes.sort_unstable();
        return Err(EverNowError::invalid(format!(
            "`{account}` holds postings in {} — refusing to sum a mixed-currency balance; Ever Now \
             converts nothing (D72)",
            codes.join(" and ")
        )));
    }

    let (currency, earned_minor, trial_fees_minor, paid_out_minor, inside_guard) =
        match rows.first() {
            // No ledger account at all: this seller has never been paid anything. USD here is not an
            // assumption about their money — they have none — it is the only currency the corpus
            // settles in (D72).
            None => (Currency::Usd, 0, 0, 0, 0),
            Some(row) => (
                Currency::from_code(&row.try_get::<String, _>("currency").map_err(upstream)?)?,
                row.try_get::<i64, _>("earned").map_err(upstream)?,
                row.try_get::<i64, _>("trial_fees").map_err(upstream)?,
                row.try_get::<i64, _>("paid_out").map_err(upstream)?,
                row.try_get::<i64, _>("held").map_err(upstream)?,
            ),
        };

    let balance_minor = earned_minor
        .saturating_add(trial_fees_minor)
        .saturating_sub(paid_out_minor);
    // A zero guard is the ABSENCE of a window (D3 tier 2, "transfer at win"), not a window of zero
    // length. Treating it as the latter would let a few milliseconds of skew between this clock
    // and the database's hold money from the one seller who was promised none would be held.
    //
    // A credit whose guard has not started to count is the exception at every tier: a trial's fee
    // moves at the trial's start, and used hours a day after their report, so "transfer at win" does
    // not apply to either.
    let waiting = guarded_later(later, cutoff, guard);
    let inside_window = if guard == 0 { 0 } else { inside_guard }.saturating_add(waiting);
    // What the ledger still owes; a negative balance would be an over-payment to investigate, never
    // an amount to render as holdable.
    let owed = balance_minor.max(0);
    // HELD CANNOT EXCEED WHAT IS STILL OWED. `inside_window` counts credits by their age, and a
    // payout drawn against credits still inside their window leaves it counting money that has
    // already left — a wallet reporting a hold larger than its balance is describing somebody
    // else's money. Capping here rather than flooring `available` afterwards is what keeps the
    // identity the wire promises: available = balance − held.
    // 🔑 `clamp`, not `min`, and the LOWER bound matters. `inside_window` is a NET over
    // a window rather than a sum of credits: a sale that settled before the window opened and was
    // unwound inside it makes it NEGATIVE.
    //
    // A negative hold does not merely render as "−$80.00 held". It reaches the overlap term twenty
    // lines below as `…clamp(0, held_minor.min(frozen_minor))`, whose bounds then cross — and
    // Rust's `clamp` PANICS on that. `GET /v1/my/wallet` 500s for that seller, on the page where
    // their money is, and keeps doing it: the state is in an append-only ledger.
    //
    // The upper cap is unchanged and is kept for its own reason, stated above.
    // `frozen_total.clamp(0, owed)` a few lines down is the same idiom for the same reason.
    let held_minor = inside_window.clamp(0, owed);

    // ── what a refusal freezes ──────────────────────────────────────────────
    //
    // Capped at what is still owed for the same reason `held` is: a wallet reporting a freeze
    // larger than its balance is describing somebody else's money. Saturating adds because these
    // are summed amounts from another schema and an overflow must not wrap into a negative freeze.
    let frozen_total = refusals
        .iter()
        .fold(0_i64, |sum, refusal| sum.saturating_add(refusal.net_minor));
    let frozen_minor = frozen_total.clamp(0, owed);
    let frozen_slots = sales_of(refusals);
    // The overlap: money that is inside its payout guard AND under an open refusal. A zero guard
    // is the absence of a window (tier 2), so nothing can be inside it — the same rule
    // `inside_window` follows above, restated here rather than inferred, because a guard of zero
    // treated as a window of zero length would make this term flicker on clock skew.
    let both = if guard == 0 {
        0
    } else {
        refusals
            .iter()
            .filter(|refusal| refusal.settled_at > cutoff)
            .fold(0_i64, |sum, refusal| sum.saturating_add(refusal.net_minor))
            .clamp(0, held_minor.min(frozen_minor))
    };
    // `held ∪ frozen` = held + frozen − both. Clamped to what is owed so the identity the wire
    // promises — available = balance − unavailable — holds at both ends.
    let unavailable = held_minor
        .saturating_add(frozen_minor)
        .saturating_sub(both)
        .clamp(0, owed);
    let available_minor = owed - unavailable;

    Ok(WalletView {
        handle: handle.to_owned(),
        currency,
        earned_minor,
        trial_fees_minor,
        paid_out_minor,
        balance_minor,
        held_minor,
        frozen_minor,
        frozen_slots,
        available_minor,
        tier,
        guard_hours: guard,
    })
}

/// What of `later` is still waiting and is not counted already: a credit younger than the guard is in
/// the ledger's own sum.
fn guarded_later(later: &[GuardedLater], cutoff: OffsetDateTime, guard: i64) -> i64 {
    later
        .iter()
        .filter(|credit| credit.guard_from > cutoff && (guard == 0 || credit.settled_at <= cutoff))
        .fold(0, |sum, credit| sum.saturating_add(credit.amount_minor))
}

/// How many sales the refusals are of.
fn sales_of(refusals: &[Refusal]) -> i64 {
    let sales: std::collections::HashSet<&str> = refusals
        .iter()
        .map(|refusal| refusal.slot_id.as_str())
        .collect();
    i64::try_from(sales.len()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::guard_hours;

    /// D3's ladder, pinned. These three numbers are quoted in the seller-facing copy and scheduled
    /// against by any payout job; a silent change to one is a promise silently broken.
    #[test]
    fn the_ladder_is_the_three_rungs_d3_names() {
        assert_eq!(guard_hours(0), 72, "tier 0 — new seller");
        assert_eq!(guard_hours(1), 24, "tier 1 — ID verified");
        assert_eq!(guard_hours(2), 0, "tier 2 — proven, transfer at win");
    }

    #[test]
    fn an_unknown_rung_gets_the_strictest_guard_not_the_loosest() {
        assert_eq!(guard_hours(7), 72);
        assert_eq!(guard_hours(-1), 72);
    }
}
