// SPDX-License-Identifier: Apache-2.0
//! Operator-issued API keys: the credential an AGENT acts under, and the caps it acts within
//! (D4, D96 §2).
//!
//! # The asymmetry
//!
//! Without this module the only credential the product could issue would be a magic-link
//! SESSION, and a session is the widest authority Ever Now has — it edits the profile, declares the
//! seller kind, resets the floor, buys rank, bids, and starts payout onboarding. So an operator
//! wiring an agent up would have exactly one thing to hand it: the credential that can also move
//! where their money goes.
//! Doc 07 §2.5 names the opposite arrangement "the design's most important safety asymmetry":
//!
//! > spend-control changes, payout destinations, key management, webhook registration — a key must
//! > never be able to widen itself.
//!
//! A key is therefore **narrower than a session by construction**. There is no scope column to set
//! wrong: every key has the same shape, and the widening routes refuse a key outright
//! (`ever_now_api::auth::Credential`). What a key adds over a session is not authority but a
//! LIMIT — two caps the operator had to type before the key existed at all.
//!
//! # The caps, and why they have no defaults
//!
//! D96 §2, verbatim: *"Agent credentials are not issued until the Operator explicitly sets a
//! per-Bid maximum and a per-day maximum… The form may suggest values; it may not pre-fill them
//! into a submittable state."*
//!
//! [`KeyCaps`] therefore has no `Default` implementation and the columns behind it are `NOT NULL`
//! with no default. A caller that has not decided cannot construct one, and a bootstrap that
//! forgot cannot insert one. The suggestion the ruling permits lives in the console's copy, where
//! a human reads it, and never in a value a form would submit unread.
//!
//! # Token discipline, unchanged
//!
//! The same regime as [`crate::mint_token`]: 256 bits from the OS RNG, hex, stored **only** as a
//! SHA-256 hash, raw value out of the process exactly once. The one difference is the human-legible
//! prefix — `ever_now_live_` — which exists so that a key pasted into a log, a bug report or a public
//! repository is recognisable as an Ever Now credential by a secret scanner and by the person who
//! pasted it. That is the whole reason for the prefix, and it is why it is on the RAW value rather
//! than only in the database.

use std::collections::HashMap;

use sqlx::{PgConnection, Row as _};
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

use crate::{Account, mint_token, read_account, token_hash, upstream};
use ever_now_core::{EverNowError, Result};

/// The prefix every raw key carries, so a leaked one is recognisable as an Ever Now credential.
///
/// It is also the discriminator [`crate::keys`]'s callers use to tell a key from a session token
/// without a database round trip: the two credential shapes arrive in the same
/// `Authorization: Bearer` header, and guessing wrong would either look a key up in the session
/// table (401 for a valid key) or a session up here (401 for a valid session).
pub const KEY_PREFIX: &str = "ever_now_live_";

/// How many characters of a raw key the console may show. Long enough to tell two keys apart in a
/// list, far too short to reconstruct the other 64 hex characters from.
pub const KEY_PREFIX_DISPLAY: usize = KEY_PREFIX.len() + 6;

/// The window the per-day cap is counted over.
///
/// A ROLLING 24 hours rather than a calendar day, deliberately. A calendar day resets at an instant
/// the operator did not choose and the agent cannot see, which makes the last minute before
/// midnight worth twice as much as any other minute — a limit with a scheduled hole in it. The
/// rolling window has no hole.
pub const SPEND_WINDOW: Duration = Duration::hours(24);

/// Whether a raw credential is an API key rather than a session token.
#[must_use]
pub fn looks_like_key(raw: &str) -> bool {
    raw.starts_with(KEY_PREFIX)
}

/// The limits an operator set before the key was issued (D4, D96 §2).
///
/// No `Default`, on purpose — see the module note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyCaps {
    /// The most one purchase may be, in minor units of [`Self::currency`].
    pub per_bid_max_minor: i64,
    /// The most this key may spend inside a rolling [`SPEND_WINDOW`].
    pub per_day_max_minor: i64,
    /// D4's optional third control: above this, the key is refused and a human has to act.
    pub approval_threshold_minor: Option<i64>,
    /// The currency the two caps are denominated in. Ever Now converts nothing (D72).
    pub currency: String,
}

impl KeyCaps {
    /// Refuses a set of caps that cannot mean what it says.
    ///
    /// # Errors
    /// [`EverNowError::Invalid`] for a non-positive cap, a day cap below the per-purchase cap, or an
    /// approval threshold above the per-purchase cap (which could never fire, and would therefore
    /// be a control the operator believes they set and that can never act).
    pub fn validate(&self) -> Result<()> {
        if self.per_bid_max_minor <= 0 || self.per_day_max_minor <= 0 {
            return Err(EverNowError::invalid(
                "both caps are amounts in minor units and must be above zero, because a cap of nothing is not a key that can act",
            ));
        }
        if self.per_day_max_minor < self.per_bid_max_minor {
            return Err(EverNowError::invalid(
                "the per-day cap must be at least the per-purchase cap. Otherwise the first purchase the key is allowed would already breach the day",
            ));
        }
        if let Some(threshold) = self.approval_threshold_minor {
            if threshold <= 0 {
                return Err(EverNowError::invalid(
                    "an approval threshold is an amount in minor units and must be above zero",
                ));
            }
            if threshold > self.per_bid_max_minor {
                return Err(EverNowError::invalid(
                    "an approval threshold above the per-purchase cap can never fire. The cap refuses first, so the threshold would be a control you believe you set and that can never act",
                ));
            }
        }
        if self.currency.trim().is_empty() {
            return Err(EverNowError::invalid(
                "caps are money, and money carries its currency. Ever Now converts nothing",
            ));
        }
        Ok(())
    }
}

/// A key as the console lists it. Never carries the raw value: there is no way back to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiKeySummary {
    /// The row's ULID — what a revoke names.
    pub id: String,
    /// The operator's own label.
    pub name: String,
    /// The visible head of the raw key, so a list is readable.
    pub prefix: String,
    /// The caps it acts within.
    pub caps: KeyCaps,
    /// When it was issued.
    pub created_at: OffsetDateTime,
    /// When it last authenticated a request, if ever.
    pub last_used_at: Option<OffsetDateTime>,
    /// When the operator revoked it, if they have.
    pub revoked_at: Option<OffsetDateTime>,
}

/// A freshly issued key. The raw value is in here exactly once, and nowhere else, ever.
#[derive(Debug)]
pub struct IssuedKey {
    /// The row.
    pub summary: ApiKeySummary,
    /// The raw credential — show it once, then drop it.
    pub raw: String,
}

/// Who a live key belongs to, and what it may spend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyIdentity {
    /// The `api_key` row's id — what a spend is attributed to.
    pub key_id: String,
    /// The operator's label for it, for a refusal that names which key was refused.
    pub name: String,
    /// The ACCOUNT the key acts as. D93 §7.1: caps attach to the human, and so does the money —
    /// a key is a narrower way to act as this account, never a second account.
    pub account: Account,
    /// The limits it acts within.
    pub caps: KeyCaps,
}

/// Issues a key for an account.
///
/// **Refuses an account that has never activated** (D93): agent credentials are issued *after* the
/// operator's first successful purchase, and `account.activated_at` is already the row that
/// records it — this reads that fact rather than inventing a second genesis.
///
/// # Errors
/// [`EverNowError::Invalid`] for caps that cannot mean what they say, an empty name, or an account
/// that has not activated; [`EverNowError::Upstream`] on storage failure.
pub async fn issue_api_key(
    tx: &mut PgConnection,
    account_id: &str,
    name: &str,
    caps: &KeyCaps,
    now: OffsetDateTime,
) -> Result<IssuedKey> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(EverNowError::invalid(
            "give the key a name of 1–60 characters, because a list of unnamed keys is a list nobody can revoke confidently",
        ));
    }
    caps.validate()?;
    crate::refuse_workspace_owned(&mut *tx, account_id, "hold an API key").await?;
    if crate::activated_at(&mut *tx, account_id).await?.is_none() {
        return Err(EverNowError::invalid(
            "this account has not activated yet. An agent credential is issued after the operator's first purchase, so activate the account first",
        ));
    }

    let raw = format!("{KEY_PREFIX}{}", mint_token());
    let prefix: String = raw.chars().take(KEY_PREFIX_DISPLAY).collect();
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO api_key
             (id, account_id, name, token_hash, prefix, per_bid_max_minor, per_day_max_minor,
              approval_threshold_minor, currency, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(&id)
    .bind(account_id)
    .bind(name)
    .bind(token_hash(&raw))
    .bind(&prefix)
    .bind(caps.per_bid_max_minor)
    .bind(caps.per_day_max_minor)
    .bind(caps.approval_threshold_minor)
    .bind(&caps.currency)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;

    Ok(IssuedKey {
        summary: ApiKeySummary {
            id,
            name: name.to_owned(),
            prefix,
            caps: caps.clone(),
            created_at: now,
            last_used_at: None,
            revoked_at: None,
        },
        raw,
    })
}

fn read_caps(row: &sqlx::postgres::PgRow) -> Result<KeyCaps> {
    Ok(KeyCaps {
        per_bid_max_minor: row.try_get("per_bid_max_minor").map_err(upstream)?,
        per_day_max_minor: row.try_get("per_day_max_minor").map_err(upstream)?,
        approval_threshold_minor: row.try_get("approval_threshold_minor").map_err(upstream)?,
        currency: row.try_get("currency").map_err(upstream)?,
    })
}

/// The identity behind a raw key, or `None` for anything else — unknown, revoked and
/// belonging-to-a-vanished-account all answer alike, exactly as [`crate::session_account`] does,
/// because a caller must not be able to tell them apart.
///
/// Stamps `last_used_at` on the way through. That write is what makes "this key has not been used
/// in three months" answerable in the console, which is the question an operator asks before
/// revoking one.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn key_identity(
    conn: &mut PgConnection,
    raw: &str,
    now: OffsetDateTime,
) -> Result<Option<KeyIdentity>> {
    if !looks_like_key(raw) {
        return Ok(None);
    }
    let row = sqlx::query(
        "UPDATE api_key SET last_used_at = $2
          WHERE token_hash = $1 AND revoked_at IS NULL
      RETURNING id, name, account_id, per_bid_max_minor, per_day_max_minor,
                approval_threshold_minor, currency",
    )
    .bind(token_hash(raw))
    .bind(now)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let key_id: String = row.try_get("id").map_err(upstream)?;
    let name: String = row.try_get("name").map_err(upstream)?;
    let account_id: String = row.try_get("account_id").map_err(upstream)?;
    let caps = read_caps(&row)?;

    let account_row = sqlx::query(
        "SELECT id, email, handle, suspended_at, workspace_id, deactivated_at
               FROM account WHERE id = $1",
    )
    .bind(&account_id)
    .fetch_optional(&mut *conn)
    .await
    .map_err(upstream)?;
    let Some(account_row) = account_row else {
        return Ok(None);
    };
    Ok(Some(KeyIdentity {
        key_id,
        name,
        account: read_account(&account_row)?,
        caps,
    }))
}

/// Every key an account holds, newest first — revoked ones included, because a revoked key is
/// history an operator reads rather than a row that disappears.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn list_api_keys(
    conn: &mut PgConnection,
    account_id: &str,
) -> Result<Vec<ApiKeySummary>> {
    let rows = sqlx::query(
        "SELECT id, name, prefix, per_bid_max_minor, per_day_max_minor, approval_threshold_minor,
                currency, created_at, last_used_at, revoked_at
           FROM api_key WHERE account_id = $1 ORDER BY created_at DESC",
    )
    .bind(account_id)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(ApiKeySummary {
                id: row.try_get("id").map_err(upstream)?,
                name: row.try_get("name").map_err(upstream)?,
                prefix: row.try_get("prefix").map_err(upstream)?,
                caps: read_caps(row)?,
                created_at: row.try_get("created_at").map_err(upstream)?,
                last_used_at: row.try_get("last_used_at").map_err(upstream)?,
                revoked_at: row.try_get("revoked_at").map_err(upstream)?,
            })
        })
        .collect()
}

/// Revokes one key, scoped to the account that holds it so no id can be guessed across accounts.
///
/// Idempotent, and never a DELETE — the row and its spend history stay.
///
/// # Errors
/// [`EverNowError::NotFound`] when the account holds no such key; [`EverNowError::Upstream`] on storage
/// failure.
pub async fn revoke_api_key(
    conn: &mut PgConnection,
    account_id: &str,
    key_id: &str,
    now: OffsetDateTime,
) -> Result<()> {
    let updated = sqlx::query(
        "UPDATE api_key SET revoked_at = COALESCE(revoked_at, $3)
          WHERE id = $1 AND account_id = $2",
    )
    .bind(key_id)
    .bind(account_id)
    .bind(now)
    .execute(&mut *conn)
    .await
    .map_err(upstream)?;
    if updated.rows_affected() == 0 {
        return Err(EverNowError::not_found(format!(
            "no key `{key_id}` on this account"
        )));
    }
    Ok(())
}

/// What this key has spent inside the rolling window ending at `now`.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn spend_in_window(
    conn: &mut PgConnection,
    key_id: &str,
    currency: &str,
    now: OffsetDateTime,
) -> Result<i64> {
    let total: Option<i64> = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::bigint FROM api_key_spend
          WHERE api_key_id = $1 AND currency = $2 AND occurred_at > $3",
    )
    .bind(key_id)
    .bind(currency)
    .bind(now - SPEND_WINDOW)
    .fetch_one(&mut *conn)
    .await
    .map_err(upstream)?;
    Ok(total.unwrap_or(0))
}

/// What one key has been counted for, in the currency its caps are set in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeySpend {
    /// Inside the rolling [`SPEND_WINDOW`]: what its daily cap is read against.
    pub window_minor: i64,
    /// Since it was issued.
    pub total_minor: i64,
}

/// The spend of every key an account holds, by key id. A key that spent nothing is not in the map.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn spend_by_key(
    conn: &mut PgConnection,
    account_id: &str,
    now: OffsetDateTime,
) -> Result<HashMap<String, KeySpend>> {
    let rows: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT k.id,
                COALESCE(SUM(s.amount_minor) FILTER (WHERE s.occurred_at > $2), 0)::bigint,
                SUM(s.amount_minor)::bigint
           FROM api_key k
           JOIN api_key_spend s ON s.api_key_id = k.id AND s.currency = k.currency
          WHERE k.account_id = $1
          GROUP BY k.id",
    )
    .bind(account_id)
    .bind(now - SPEND_WINDOW)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    let spends = rows.into_iter().map(|(id, window_minor, total_minor)| {
        let spend = KeySpend {
            window_minor,
            total_minor,
        };
        (id, spend)
    });
    Ok(spends.collect())
}

/// Records a spend against a key.
///
/// **Call this in the SAME transaction as the purchase it counts.** A spend recorded outside the
/// purchase's transaction is a cap that a crash between the two can silently raise — and it raises
/// it in the direction of spending more, which is the direction that costs the operator money.
///
/// # Errors
/// [`EverNowError::Upstream`] on storage failure.
pub async fn record_spend(
    tx: &mut PgConnection,
    key_id: &str,
    amount_minor: i64,
    currency: &str,
    lane: &str,
    reference: Option<&str>,
    now: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO api_key_spend (id, api_key_id, amount_minor, currency, lane, reference, occurred_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(Ulid::new().to_string())
    .bind(key_id)
    .bind(amount_minor)
    .bind(currency)
    .bind(lane)
    .bind(reference)
    .bind(now)
    .execute(&mut *tx)
    .await
    .map_err(upstream)?;
    Ok(())
}

/// Why a capped credential was refused a purchase.
///
/// A distinct type rather than a string, so the three reasons cannot be conflated at a call site:
/// an operator debugging an agent needs to know whether to raise a cap, wait, or approve
/// something by hand, and those are three different actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapRefusal {
    /// One purchase is larger than the per-purchase cap.
    PerPurchase {
        /// What was asked for.
        amount_minor: i64,
        /// What the operator allowed.
        limit_minor: i64,
    },
    /// The purchase would take the rolling window past the per-day cap.
    PerDay {
        /// What was asked for.
        amount_minor: i64,
        /// Already spent in the window.
        spent_minor: i64,
        /// What the operator allowed.
        limit_minor: i64,
    },
    /// Above the operator's human-approval threshold.
    ApprovalRequired {
        /// What was asked for.
        amount_minor: i64,
        /// The line above which a person has to act.
        threshold_minor: i64,
    },
    /// The purchase is in a currency the caps are not denominated in.
    Currency {
        /// The purchase's currency.
        asked: String,
        /// The caps' currency.
        capped: String,
    },
}

impl CapRefusal {
    /// The stable machine-readable name, which is the part an agent branches on.
    ///
    /// `cap_exceeded` is the string `docs/product/agents-on-ever-now.md` already names in its error
    /// vocabulary; the two others are named for what they are, because `cap_exceeded` would be a
    /// lie for an approval threshold (nothing is exhausted) and for a currency mismatch (no cap was
    /// reached at all).
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match *self {
            Self::PerPurchase { .. } | Self::PerDay { .. } => "cap_exceeded",
            Self::ApprovalRequired { .. } => "approval_required",
            Self::Currency { .. } => "cap_currency_mismatch",
        }
    }

    /// The sentence a human operator reads in a log. Says what to DO, because every one of these
    /// has a different remedy and a refusal that omits it just moves the puzzle.
    #[must_use]
    pub fn message(&self) -> String {
        match *self {
            Self::PerPurchase {
                amount_minor,
                limit_minor,
            } => format!(
                "cap_exceeded: this purchase is {amount_minor} and this key's per-purchase cap is \
                 {limit_minor} (minor units). Raise the cap in the web console, because a key cannot raise \
                 its own."
            ),
            Self::PerDay {
                amount_minor,
                spent_minor,
                limit_minor,
            } => format!(
                "cap_exceeded: this key has spent {spent_minor} in the last 24 hours and this \
                 purchase of {amount_minor} would pass its per-day cap of {limit_minor} (minor \
                 units). Wait for the window to roll, or raise the cap in the web console."
            ),
            Self::ApprovalRequired {
                amount_minor,
                threshold_minor,
            } => format!(
                "approval_required: {amount_minor} is above the {threshold_minor} threshold this \
                 key's operator set for human approval (minor units). A person has to make this \
                 purchase, signed in."
            ),
            Self::Currency {
                ref asked,
                ref capped,
            } => format!(
                "cap_currency_mismatch: this purchase is in {asked} and this key's caps are set in \
                 {capped}. Ever Now converts nothing, so a cap in one currency cannot bound a purchase \
                 in another. Issue a key whose caps are in {asked}."
            ),
        }
    }
}

/// Decides whether a purchase fits inside a key's caps.
///
/// Pure, and separate from the two reads it needs, so the whole decision is unit-testable without
/// Postgres — the arithmetic is the part that must not be wrong, and the part a database-gated
/// test would leave unrun on every machine without one.
///
/// Order matters and is deliberate: currency first (a mismatch makes every comparison below
/// meaningless), then the per-purchase cap, then approval, then the rolling day. An operator
/// debugging a refusal is told the FIRST reason it could not proceed, not an arbitrary one.
#[must_use]
pub fn check_caps(
    caps: &KeyCaps,
    amount_minor: i64,
    currency: &str,
    spent_in_window_minor: i64,
) -> Option<CapRefusal> {
    if !currency.eq_ignore_ascii_case(&caps.currency) {
        return Some(CapRefusal::Currency {
            asked: currency.to_owned(),
            capped: caps.currency.clone(),
        });
    }
    if amount_minor > caps.per_bid_max_minor {
        return Some(CapRefusal::PerPurchase {
            amount_minor,
            limit_minor: caps.per_bid_max_minor,
        });
    }
    if let Some(threshold) = caps.approval_threshold_minor
        && amount_minor > threshold
    {
        return Some(CapRefusal::ApprovalRequired {
            amount_minor,
            threshold_minor: threshold,
        });
    }
    // Saturating, because the sum of two i64 amounts is the one arithmetic here that a hostile or
    // merely wrong caller could overflow — and an overflow that wrapped NEGATIVE would read as
    // "well under the cap", which is the failure direction that spends the operator's money.
    if spent_in_window_minor.saturating_add(amount_minor) > caps.per_day_max_minor {
        return Some(CapRefusal::PerDay {
            amount_minor,
            spent_minor: spent_in_window_minor,
            limit_minor: caps.per_day_max_minor,
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{CapRefusal, KeyCaps, check_caps, looks_like_key};

    fn caps() -> KeyCaps {
        KeyCaps {
            per_bid_max_minor: 5_000,
            per_day_max_minor: 20_000,
            approval_threshold_minor: None,
            currency: "USD".to_owned(),
        }
    }

    #[test]
    fn a_purchase_inside_both_caps_is_allowed() {
        // The control every refusal below is worth nothing without: a guard that refused
        // everything would pass all four of them.
        assert_eq!(check_caps(&caps(), 4_999, "USD", 10_000), None);
    }

    #[test]
    fn a_purchase_over_the_per_purchase_cap_is_refused() {
        let refusal = check_caps(&caps(), 5_001, "USD", 0).expect("refused");
        assert_eq!(refusal.code(), "cap_exceeded");
        assert!(matches!(refusal, CapRefusal::PerPurchase { .. }));
    }

    #[test]
    fn the_cap_is_a_maximum_and_not_an_exclusive_bound() {
        // Exactly the cap is allowed; one minor unit more is not. Off-by-one here would either
        // give the operator a limit one cent below what they typed, or one cent above it.
        assert_eq!(check_caps(&caps(), 5_000, "USD", 0), None);
        assert!(check_caps(&caps(), 5_001, "USD", 0).is_some());
    }

    #[test]
    fn the_rolling_window_refuses_the_purchase_that_would_cross_the_day() {
        let refusal = check_caps(&caps(), 5_000, "USD", 15_001).expect("refused");
        assert_eq!(refusal.code(), "cap_exceeded");
        assert!(matches!(refusal, CapRefusal::PerDay { .. }));
        // And the control: the same purchase against a window that leaves exactly enough room.
        assert_eq!(check_caps(&caps(), 5_000, "USD", 15_000), None);
    }

    #[test]
    fn an_approval_threshold_refuses_before_the_cap_does() {
        let mut caps = caps();
        caps.approval_threshold_minor = Some(1_000);
        let refusal = check_caps(&caps, 1_001, "USD", 0).expect("refused");
        assert_eq!(refusal.code(), "approval_required");
        // Below the threshold it is an ordinary allowed purchase — without this the test would
        // pass against a key that refused everything above zero.
        assert_eq!(check_caps(&caps, 1_000, "USD", 0), None);
    }

    #[test]
    fn a_purchase_in_another_currency_is_refused_rather_than_converted() {
        let refusal = check_caps(&caps(), 100, "EUR", 0).expect("refused");
        assert_eq!(refusal.code(), "cap_currency_mismatch");
        // Case is not a currency difference.
        assert_eq!(check_caps(&caps(), 100, "usd", 0), None);
    }

    #[test]
    fn an_overflowing_window_total_refuses_rather_than_wrapping_negative() {
        // The failure direction that costs money: i64 addition that wrapped would compare as far
        // below the cap and admit the purchase.
        let refusal = check_caps(&caps(), 5_000, "USD", i64::MAX).expect("refused");
        assert!(matches!(refusal, CapRefusal::PerDay { .. }));
    }

    #[test]
    fn caps_that_cannot_mean_what_they_say_are_refused() {
        let mut caps = caps();
        caps.per_day_max_minor = 4_999;
        assert!(
            caps.validate().is_err(),
            "a day cap below the per-purchase cap"
        );

        let mut caps = super::KeyCaps {
            per_bid_max_minor: 0,
            ..caps.clone()
        };
        assert!(caps.validate().is_err(), "a zero per-purchase cap");

        caps = super::KeyCaps {
            per_bid_max_minor: 5_000,
            per_day_max_minor: 20_000,
            approval_threshold_minor: Some(9_000),
            currency: "USD".to_owned(),
        };
        assert!(
            caps.validate().is_err(),
            "a threshold above the per-purchase cap can never fire"
        );

        // The control: the ordinary shape validates.
        assert!(
            super::KeyCaps {
                per_bid_max_minor: 5_000,
                per_day_max_minor: 20_000,
                approval_threshold_minor: Some(2_500),
                currency: "USD".to_owned(),
            }
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn a_session_token_is_not_mistaken_for_a_key() {
        assert!(looks_like_key("ever_now_live_abc123"));
        // A raw session token is 64 hex characters and carries no prefix at all.
        assert!(!looks_like_key(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ));
    }
}
