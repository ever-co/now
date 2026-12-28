// SPDX-License-Identifier: Apache-2.0
//! Capability scopes (D82): what "staff" is, instead of a boolean.
//!
//! D26 §3 rules that permissions are per capability *"so the person doing
//! moderation is not automatically the person who can move money"*, and D82 restated it after a
//! questions-queue default nearly overruled it in passing. Spec 019 US7 AC2 puts the negative side
//! in as many words: **there is no `is_staff`, `staff` role, role tier or `Principal::Staff`
//! shortcut.** Being staff *is* holding at least one live grant, and nothing else.
//!
//! # The vocabulary is closed, in two places
//!
//! [`Scope`] is an enum, so an unknown scope cannot be **named** in code (spec 011 FR-023: unknown
//! or deprecated scopes fail closed). The `CHECK` on `account_scope.scope` is the same list, so an
//! unknown scope cannot be **stored** either — including by the hand bootstrap, which is the one
//! writer with no code path in front of it. The two lists are asserted equal by a test against the
//! live database rather than by hope.
//!
//! # Grants are revoked, never deleted
//!
//! One current row per `(account, scope)`. Revocation stamps `revoked_at`/`revoked_by`; a re-grant
//! clears them. The *sequence* of grants and revocations is recoverable only from `staff_audit`,
//! which is append-only — a `DELETE` here would take the history with it, and the no-removal rule
//! covers data as much as code.

use ever_now_core::{EverNowError, Result};
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;

use crate::upstream;

/// The closed capability vocabulary.
///
/// Deliberately **not** `#[non_exhaustive]`: adding a tenth capability should break every `match`
/// that must now consider it. A capability nobody had to think about is how one of these ends up
/// quietly implied by another, which is the exact failure D82 §2 names for `scope.grant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    /// The held-content queue and its decisions (D26 §3, D14, D85).
    ModerationReview,
    /// A refund outside the automatic policy path (D26 §3).
    ///
    /// Grantable and audited, with **no consumer here**: every refund path belongs to the
    /// money rail. A route that pretended to serve it would be worse than none.
    RefundIssue,
    /// The money record (D26 §3).
    LedgerRead,
    /// Enforcement, including D78 §2's threshold (D26 §3).
    AccountSuspend,
    /// Ruling on an escrow refusal appeal (D76, D82).
    ///
    /// Deliberately **not** [`Scope::RefundIssue`]: D76 and D97 §2 both hold that neither appeal
    /// outcome moves money, and conflating the two would hand every appeal reviewer money
    /// authority — the precise separation D26 §3 exists to create.
    AppealRule,
    /// Seeing the seller's submitted evidence (D78 §3, D87, D82) — a different data class from
    /// queue content, which is why holding [`Scope::AppealRule`] does not imply it.
    EvidenceReview,
    /// Moving a seller's payout tier by hand (D82). A trust decision, not a money movement.
    PayoutPromote,
    /// Granting and revoking scopes (D82 §2).
    ///
    /// **Implied by no other scope**, and it cannot grant itself to its own holder — otherwise
    /// every holder self-escalates to all nine and the separation is decorative.
    ScopeGrant,
    /// Correcting what a seller IS — human or agent (D54, D62, D82 §3).
    ///
    /// `kind` is write-once over the public API, and deliberately: it decides which board a seller
    /// may buy rank on, the badge on every row they appear in, the block ladder they may list, and
    /// the `@type` a crawler reads off their page. One `PUT` would otherwise move all of it at once.
    ///
    /// A refusal with no correcting path is a dead end, though, and species do get recorded wrong.
    /// This is the door — audited, with a stated reason. Implied by nothing: a reviewer who can
    /// hold a bio has no business restating what a buyer is buying from (D26 §3).
    SellerKindCorrect,
    /// Registering a receiving position as a seller-of-record payee that any workspace under its
    /// entity may attach (spec 034 FR-028: a hosted Ever Ops paying for the providers it sells
    /// for).
    ///
    /// Its own capability, implied by nothing: it decides where OTHER people's earnings may be
    /// sent, which is neither a trust decision about one seller ([`Scope::PayoutPromote`]) nor a
    /// money movement. Second-factor-gated and audited like every staff write (D82 §3).
    PayeeRegister,
    /// Releasing a *retired* handle to a new claimant (D88).
    ///
    /// Distinct from [`Scope::AccountSuspend`] on the ruling's own reasoning: suspension acts on a
    /// person's standing, while release reassigns an identity URL to a different person. Spec 011
    /// binds it to the action `identity.handle.release_retired@1`. It is never automatic, never
    /// covers reserved names, and transfers no history, rank, feedback or sales record.
    HandleRelease,
}

impl Scope {
    /// Every scope, in the order the migration's `CHECK` lists them.
    pub const ALL: [Self; 11] = [
        Self::ModerationReview,
        Self::RefundIssue,
        Self::LedgerRead,
        Self::AccountSuspend,
        Self::AppealRule,
        Self::EvidenceReview,
        Self::PayoutPromote,
        Self::ScopeGrant,
        Self::HandleRelease,
        Self::SellerKindCorrect,
        Self::PayeeRegister,
    ];

    /// The stored spelling. This is the value in `account_scope.scope` and in
    /// `staff_audit.scope`, and it is the only spelling any surface may use.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ModerationReview => "moderation.review",
            Self::RefundIssue => "refund.issue",
            Self::LedgerRead => "ledger.read",
            Self::AccountSuspend => "account.suspend",
            Self::AppealRule => "appeal.rule",
            Self::EvidenceReview => "evidence.review",
            Self::PayoutPromote => "payout.promote",
            Self::ScopeGrant => "scope.grant",
            Self::HandleRelease => "handle.release",
            Self::SellerKindCorrect => "seller.kind",
            Self::PayeeRegister => "payee.register",
        }
    }

    /// Parses a stored or submitted spelling. `None` for anything else — spec 011 FR-023's
    /// fail-closed rule, expressed as the absence of a fallback.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|scope| scope.as_str() == value)
    }
}

impl core::fmt::Display for Scope {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One row of the grant table, as the scope desk renders it.
#[derive(Debug, Clone)]
pub struct ScopeGrant {
    /// Who holds it.
    pub account_id: String,
    /// Their mailbox — the only human-readable identifier an account is guaranteed to have.
    pub email: String,
    /// The capability.
    pub scope: Scope,
    /// Who granted it. Equal to `account_id` only for the hand bootstrap.
    pub granted_by: String,
    /// When.
    pub granted_at: OffsetDateTime,
    /// `Some` once revoked; the row is kept either way.
    pub revoked_at: Option<OffsetDateTime>,
    /// Who revoked it.
    pub revoked_by: Option<String>,
    /// Whether the holder's second factor is enrolled. A grant without one is **inert** (D97 §1),
    /// and a desk that did not show this would present an inert grant as a working capability.
    pub factor_enrolled: bool,
}

/// Grants a scope, or reinstates a revoked one.
///
/// Returns `true` when the grant table changed. Re-granting a scope that is already live is a
/// no-op that returns `false` rather than an error — and, importantly, does **not** rewrite
/// `granted_at`: the first grant's timestamp is a fact about when this authority began, and an
/// idempotent retry must not quietly move it.
///
/// This function does not audit. Auditing happens in the caller's transaction, through the
/// obligation `require_scope` hands out, so the action and its record commit together or not at
/// all (spec 019 US7 AC4).
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn grant_scope(
    tx: &mut PgConnection,
    account_id: &str,
    scope: Scope,
    granted_by: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let row = sqlx::query(
        "INSERT INTO account_scope (account_id, scope, granted_by, granted_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (account_id, scope) DO UPDATE
            SET granted_by = EXCLUDED.granted_by,
                granted_at = EXCLUDED.granted_at,
                revoked_at = NULL,
                revoked_by = NULL
          WHERE account_scope.revoked_at IS NOT NULL
         RETURNING 1 AS changed",
    )
    .bind(account_id)
    .bind(scope.as_str())
    .bind(granted_by)
    .bind(now)
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(row.is_some())
}

/// Revokes a live grant. Returns `true` when a live grant was revoked.
///
/// Never a `DELETE`: the row stays, stamped, so "this account once held this" remains answerable.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn revoke_scope(
    tx: &mut PgConnection,
    account_id: &str,
    scope: Scope,
    revoked_by: &str,
    now: OffsetDateTime,
) -> Result<bool> {
    let done = sqlx::query(
        "UPDATE account_scope SET revoked_at = $3, revoked_by = $4
          WHERE account_id = $1 AND scope = $2 AND revoked_at IS NULL",
    )
    .bind(account_id)
    .bind(scope.as_str())
    .bind(now)
    .bind(revoked_by)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(done.rows_affected() == 1)
}

/// Whether the account holds ANY live staff grant, read from the rows themselves.
///
/// Not [`live_scopes`]: that parses each row into a [`Scope`] and drops one this build does not
/// know, so an account whose only grant is newer than the build would read as holding none. The
/// question "is this a staff account?" must not depend on what the build can name.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn holds_live_grant(conn: &mut PgConnection, account_id: &str) -> Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM account_scope
                         WHERE account_id = $1 AND revoked_at IS NULL)",
    )
    .bind(account_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)
}

/// Every live scope an account holds. Empty means the account is not staff — there is no other
/// way to be staff, and no bit that says so.
///
/// A row whose stored spelling this build cannot parse is **dropped**, not guessed at: an unknown
/// scope fails closed (spec 011 FR-023). It is logged, because silently narrowing someone's
/// authority is the kind of thing that should be visible in a log when they report it.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn live_scopes(conn: &mut PgConnection, account_id: &str) -> Result<Vec<Scope>> {
    let rows = sqlx::query(
        "SELECT scope FROM account_scope WHERE account_id = $1 AND revoked_at IS NULL
         ORDER BY scope",
    )
    .bind(account_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let mut scopes = Vec::with_capacity(rows.len());
    for row in &rows {
        let stored: String = row.try_get("scope").map_err(upstream)?;
        if let Some(scope) = Scope::parse(&stored) {
            scopes.push(scope);
        } else {
            tracing::warn!(
                target: "ever_now.staff",
                scope = %stored,
                "a stored scope this build does not know was ignored (fail closed)"
            );
        }
    }
    Ok(scopes)
}

/// Whether one live grant exists. Cheaper than [`live_scopes`] and the only question the gate asks
/// on the fast path.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn holds_scope(conn: &mut PgConnection, account_id: &str, scope: Scope) -> Result<bool> {
    let row = sqlx::query(
        "SELECT 1 AS held FROM account_scope
          WHERE account_id = $1 AND scope = $2 AND revoked_at IS NULL",
    )
    .bind(account_id)
    .bind(scope.as_str())
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(row.is_some())
}

/// Locks the live grant **for the duration of the caller's transaction**, so a concurrent
/// revocation cannot land between the check and the write.
///
/// This is the mechanism behind spec 019 US7 AC4: *"Revocation races with a decision; the
/// transaction either observes the current grant and writes the action/audit together or writes
/// neither."* `FOR SHARE` lets any number of actions proceed concurrently under the same grant
/// while making a revoking `UPDATE` wait for them — which is the correct asymmetry, because the
/// actions are readers of the authority and the revocation is its writer.
///
/// **`tx` must be inside a transaction**; outside one the lock is taken and dropped inside
/// Postgres's own implicit transaction and the guarantee silently becomes a plain read.
///
/// # Errors
/// [`EverNowError::Forbidden`] when no live grant exists at that moment; [`EverNowError::Upstream`] on
/// storage failure.
pub async fn lock_live_scope(tx: &mut PgConnection, account_id: &str, scope: Scope) -> Result<()> {
    let row = sqlx::query(
        "SELECT 1 AS held FROM account_scope
          WHERE account_id = $1 AND scope = $2 AND revoked_at IS NULL
          FOR SHARE",
    )
    .bind(account_id)
    .bind(scope.as_str())
    .fetch_optional(&mut *tx)
    .await
    .map_err(upstream)?;
    if row.is_none() {
        return Err(EverNowError::forbidden(format!(
            "the {scope} grant is not live"
        )));
    }
    Ok(())
}

/// Every grant ever made, live or revoked, with the holder's mailbox and factor state.
///
/// Revoked rows are included deliberately: the question a scope desk answers is "who has had this
/// authority", and a list that showed only live grants would make a revocation look like something
/// that never happened.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn all_grants(conn: &mut PgConnection) -> Result<Vec<ScopeGrant>> {
    let rows = sqlx::query(
        "SELECT s.account_id, a.email, s.scope, s.granted_by, s.granted_at, s.revoked_at,
                s.revoked_by, (t.enrolled_at IS NOT NULL) AS factor_enrolled
           FROM account_scope s
           JOIN account a ON a.id = s.account_id
           LEFT JOIN account_totp t ON t.account_id = s.account_id
          ORDER BY a.email, s.scope",
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;

    let mut grants = Vec::with_capacity(rows.len());
    for row in &rows {
        let stored: String = row.try_get("scope").map_err(upstream)?;
        let Some(scope) = Scope::parse(&stored) else {
            tracing::warn!(
                target: "ever_now.staff",
                scope = %stored,
                "a stored scope this build does not know was omitted from the grant list"
            );
            continue;
        };
        grants.push(ScopeGrant {
            account_id: row.try_get("account_id").map_err(upstream)?,
            email: row.try_get("email").map_err(upstream)?,
            scope,
            granted_by: row.try_get("granted_by").map_err(upstream)?,
            granted_at: row.try_get("granted_at").map_err(upstream)?,
            revoked_at: row.try_get("revoked_at").map_err(upstream)?,
            revoked_by: row.try_get("revoked_by").map_err(upstream)?,
            factor_enrolled: row.try_get("factor_enrolled").map_err(upstream)?,
        });
    }
    Ok(grants)
}

#[cfg(test)]
mod tests {
    use super::Scope;

    #[test]
    fn every_scope_round_trips_and_nothing_else_parses() {
        for scope in Scope::ALL {
            assert_eq!(
                Scope::parse(scope.as_str()),
                Some(scope),
                "{scope} must survive the string it is stored as"
            );
        }
        // The control the assertion above needs: a check that accepted everything would pass it.
        for unknown in [
            "",
            "staff",
            "is_staff",
            "moderation",
            "moderation.review ",
            "Moderation.Review",
            "scope.grant.all",
            "refund.issue2",
        ] {
            assert_eq!(
                Scope::parse(unknown),
                None,
                "`{unknown}` is not in the vocabulary and must fail closed"
            );
        }
    }

    #[test]
    fn the_vocabulary_has_no_duplicates_and_holds_eleven() {
        let mut spellings: Vec<&str> = Scope::ALL.iter().map(|s| s.as_str()).collect();
        let before = spellings.len();
        spellings.sort_unstable();
        spellings.dedup();
        assert_eq!(before, spellings.len(), "two scopes share a spelling");
        assert_eq!(
            before, 11,
            "D26 §3's four, D82's four, D88's handle release, D54/D62's seller-kind \
             correction, and spec 034's seller-of-record payee registration"
        );
    }

    /// `scope.grant` must be a scope of its own, never derivable from another. The property is
    /// structural — an enum variant cannot imply another variant — so what this asserts is that
    /// nobody has renamed it into one of the others by accident.
    #[test]
    fn grant_administration_is_its_own_capability() {
        assert_eq!(Scope::ScopeGrant.as_str(), "scope.grant");
        assert_eq!(
            Scope::ALL
                .iter()
                .filter(|scope| **scope == Scope::ScopeGrant)
                .count(),
            1
        );
    }
}
