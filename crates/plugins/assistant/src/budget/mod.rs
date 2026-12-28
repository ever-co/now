// SPDX-License-Identifier: Apache-2.0
//! Assistant spend (D106; spec 021 FR076–FR081, FR106–FR109).
//!
//! # Integer micro-USD, never the money ledger
//!
//! Model spend is an operating cost, not a user's money, so it lives here as integer USD micros
//! and never touches the ledger (proposal P-021-03). There are no floats anywhere in it, and no
//! currency but USD: D106 approved a USD bucket and no other, so a non-USD bucket is refused, never
//! converted.
//!
//! # The shape, in one paragraph
//!
//! A [`SpendBucketRow`] is one scope's budget for one UTC day — the site's, or one account's. Every
//! assistant request reserves its worst-case estimate against **both** its account bucket and the
//! site bucket before anything is dispatched, one [`SpendReservationRow`] per bucket, and each
//! reservation is closed exactly once with what the provider actually billed. The day a reservation
//! counts against is fixed when it is taken: usage billed after midnight still lands on it. An
//! [`AccountLimitRow`] is a builder-set figure for one account, below the ceiling (D106 item 4).

use ever_now_core::EverNowError;
use sqlx::Row as _;
use sqlx::postgres::PgRow;
use time::{Date, OffsetDateTime, UtcOffset};

pub use crate::attempts::{DispatchPhase, Purpose};
pub use crate::config::SITE_CEILING_MICROS;
use crate::{unknown, upstream};

/// The only currency an assistant bucket may hold (D106 binding constraint 3).
pub const CURRENCY: &str = "USD";

/// The fixed scale of every micros figure (spec 021 `gateway-accounting.schema.json`).
pub const SCALE: &str = "one_currency_unit_equals_1000000_micros";

stored_enum! {
    /// Whose budget a bucket is.
    BucketScope {
        /// One account's.
        Account => "account",
        /// The whole site's.
        Site => "site",
    }
}

stored_enum! {
    /// Where a reservation is in its life.
    ReservationStatus {
        /// Counted against its bucket; nothing sent.
        Reserved => "reserved",
        /// Being dispatched.
        Dispatching => "dispatching",
        /// The provider may or may not have accepted it; a lease holder must find out.
        ProviderAmbiguous => "provider_ambiguous",
        /// Billed usage is being read back.
        Reconciling => "reconciling",
        /// Closed with the actual cost; the remainder released once.
        Closed => "closed",
        /// Released before anything was sent; the actual cost is zero.
        Cancelled => "cancelled",
    }
}

impl ReservationStatus {
    /// Whether the reservation is settled for good.
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Closed | Self::Cancelled)
    }
}

/// The UTC day an instant belongs to — the day a reservation taken at that instant counts against.
///
/// D106 item 2: the day runs midnight to midnight UTC, not a rolling 24 hours and not the server's
/// local day.
#[must_use]
pub fn utc_day(at: OffsetDateTime) -> Date {
    at.to_offset(UtcOffset::UTC).date()
}

/// One scope's budget for one UTC day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendBucketRow {
    /// Opaque ULID.
    pub id: String,
    /// Always [`Purpose::Assistant`].
    pub purpose: Purpose,
    /// Whose budget.
    pub bucket_scope: BucketScope,
    /// The account, for an account bucket; `None` for the site.
    pub account_id: Option<String>,
    /// The UTC day.
    pub utc_day: Date,
    /// The cap, in USD micros: positive and at most [`SITE_CEILING_MICROS`].
    pub cap_micros: i64,
    /// Estimates reserved and not yet closed.
    pub reserved_micros: i64,
    /// Actual cost reconciled so far.
    pub spent_micros: i64,
    /// Created.
    pub created_at: OffsetDateTime,
    /// Last changed.
    pub updated_at: OffsetDateTime,
}

impl SpendBucketRow {
    /// Reads a `SELECT * FROM p_assistant.spend_bucket` row.
    ///
    /// # Errors
    /// [`EverNowError::Upstream`] for a column that cannot be read, [`EverNowError::Internal`] for a
    /// stored value outside its closed set.
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        usd_micros(row, "spend_bucket")?;
        let purpose: String = row.try_get("purpose").map_err(upstream)?;
        let scope: String = row.try_get("bucket_scope").map_err(upstream)?;
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            purpose: Purpose::parse(&purpose)
                .ok_or_else(|| unknown("spend_bucket.purpose", &purpose))?,
            bucket_scope: BucketScope::parse(&scope)
                .ok_or_else(|| unknown("spend_bucket.bucket_scope", &scope))?,
            account_id: row.try_get("account_id").map_err(upstream)?,
            utc_day: row.try_get("utc_day").map_err(upstream)?,
            cap_micros: row.try_get("cap_micros").map_err(upstream)?,
            reserved_micros: row.try_get("reserved_micros").map_err(upstream)?,
            spent_micros: row.try_get("spent_micros").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
            updated_at: row.try_get("updated_at").map_err(upstream)?,
        })
    }
}

/// A builder-set daily spend limit for one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLimitRow {
    /// The account.
    pub account_id: String,
    /// The limit, in USD micros: positive and at most [`SITE_CEILING_MICROS`].
    pub daily_cap_micros: i64,
    /// Created.
    pub created_at: OffsetDateTime,
    /// Last changed.
    pub updated_at: OffsetDateTime,
}

impl AccountLimitRow {
    /// Reads a `SELECT * FROM p_assistant.account_limit` row.
    ///
    /// # Errors
    /// As [`SpendBucketRow::decode`].
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        let purpose: String = row.try_get("purpose").map_err(upstream)?;
        if Purpose::parse(&purpose).is_none() {
            return Err(unknown("account_limit.purpose", &purpose));
        }
        let currency: String = row.try_get("currency").map_err(upstream)?;
        if currency != CURRENCY {
            return Err(unknown("account_limit.currency", &currency));
        }
        Ok(Self {
            account_id: row.try_get("account_id").map_err(upstream)?,
            daily_cap_micros: row.try_get("daily_cap_micros").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
            updated_at: row.try_get("updated_at").map_err(upstream)?,
        })
    }
}

/// Who may reconcile a reservation, until when, and under which generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lease {
    /// The holder, an opaque ULID.
    pub owner_id: String,
    /// Monotonic: a stale holder's write names an old generation and is refused.
    pub generation: i64,
    /// When another holder may take it.
    pub expires_at: OffsetDateTime,
}

/// One estimate counted against one bucket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpendReservationRow {
    /// Opaque ULID.
    pub id: String,
    /// The request it pays for.
    pub attempt_group_id: String,
    /// The bucket it counts against.
    pub bucket_id: String,
    /// The bucket's scope.
    pub bucket_scope: BucketScope,
    /// The UTC day it counts against, fixed when taken.
    pub utc_day: Date,
    /// The worst-case estimate, fixed when taken.
    pub estimated_micros: i64,
    /// What the provider billed, once known.
    pub actual_micros: Option<i64>,
    /// The part of the estimate given back.
    pub released_micros: i64,
    /// Where it is in its life.
    pub status: ReservationStatus,
    /// How far the request got.
    pub dispatch_phase: DispatchPhase,
    /// The provider's id for the attempt.
    pub provider_attempt_id: Option<String>,
    /// The reconciliation lease, when one is held.
    pub lease: Option<Lease>,
    /// When reconciliation must have happened by.
    pub reconciliation_due_at: Option<OffsetDateTime>,
    /// Created.
    pub created_at: OffsetDateTime,
    /// Last changed.
    pub updated_at: OffsetDateTime,
}

impl SpendReservationRow {
    /// Reads a `SELECT * FROM p_assistant.spend_reservation` row.
    ///
    /// # Errors
    /// As [`SpendBucketRow::decode`].
    pub fn decode(row: &PgRow) -> Result<Self, EverNowError> {
        usd_micros(row, "spend_reservation")?;
        let purpose: String = row.try_get("purpose").map_err(upstream)?;
        if Purpose::parse(&purpose).is_none() {
            return Err(unknown("spend_reservation.purpose", &purpose));
        }
        let scope: String = row.try_get("bucket_scope").map_err(upstream)?;
        let status: String = row.try_get("status").map_err(upstream)?;
        let phase: String = row.try_get("dispatch_phase").map_err(upstream)?;
        let owner: Option<String> = row.try_get("lease_owner_id").map_err(upstream)?;
        let generation: Option<i64> = row.try_get("lease_generation").map_err(upstream)?;
        let expires: Option<OffsetDateTime> = row.try_get("lease_expires_at").map_err(upstream)?;
        let lease = match (owner, generation, expires) {
            (None, None, None) => None,
            (Some(owner_id), Some(generation), Some(expires_at)) => Some(Lease {
                owner_id,
                generation,
                expires_at,
            }),
            _ => {
                return Err(EverNowError::Internal(
                    "p_assistant.spend_reservation holds a partial lease".to_owned(),
                ));
            }
        };
        Ok(Self {
            id: row.try_get("id").map_err(upstream)?,
            attempt_group_id: row.try_get("attempt_group_id").map_err(upstream)?,
            bucket_id: row.try_get("bucket_id").map_err(upstream)?,
            bucket_scope: BucketScope::parse(&scope)
                .ok_or_else(|| unknown("spend_reservation.bucket_scope", &scope))?,
            utc_day: row.try_get("utc_day").map_err(upstream)?,
            estimated_micros: row.try_get("estimated_micros").map_err(upstream)?,
            actual_micros: row.try_get("actual_micros").map_err(upstream)?,
            released_micros: row.try_get("released_micros").map_err(upstream)?,
            status: ReservationStatus::parse(&status)
                .ok_or_else(|| unknown("spend_reservation.status", &status))?,
            dispatch_phase: DispatchPhase::parse(&phase)
                .ok_or_else(|| unknown("spend_reservation.dispatch_phase", &phase))?,
            provider_attempt_id: row.try_get("provider_attempt_id").map_err(upstream)?,
            lease,
            reconciliation_due_at: row.try_get("reconciliation_due_at").map_err(upstream)?,
            created_at: row.try_get("created_at").map_err(upstream)?,
            updated_at: row.try_get("updated_at").map_err(upstream)?,
        })
    }
}

/// Refuses a row whose currency or scale is not the one this crate's arithmetic assumes.
fn usd_micros(row: &PgRow, table: &str) -> Result<(), EverNowError> {
    let currency: String = row.try_get("currency").map_err(upstream)?;
    if currency != CURRENCY {
        return Err(unknown(&format!("{table}.currency"), &currency));
    }
    let scale: String = row.try_get("scale").map_err(upstream)?;
    if scale != SCALE {
        return Err(unknown(&format!("{table}.scale"), &scale));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use time::macros::{date, datetime};

    use super::{BucketScope, ReservationStatus, utc_day};

    #[test]
    fn the_day_is_the_utc_day_whatever_offset_the_clock_reports() {
        assert_eq!(
            utc_day(datetime!(2026-09-17 23:59:59.999 UTC)),
            date!(2026 - 09 - 17)
        );
        assert_eq!(
            utc_day(datetime!(2026-09-18 00:00:00 UTC)),
            date!(2026 - 09 - 18)
        );
        // 01:30 in Sofia on the 18th is still the 17th in UTC — the local date is the wrong answer.
        assert_eq!(
            utc_day(datetime!(2026-09-18 01:30 +03:00)),
            date!(2026 - 09 - 17)
        );
    }

    #[test]
    fn only_closed_and_cancelled_are_terminal() {
        let terminal: Vec<_> = ReservationStatus::ALL
            .iter()
            .filter(|status| status.is_terminal())
            .collect();
        assert_eq!(
            terminal,
            [&ReservationStatus::Closed, &ReservationStatus::Cancelled]
        );
    }

    #[test]
    fn there_is_no_guest_bucket() {
        // D105 item 5: the guest bucket went with guest chat.
        assert_eq!(BucketScope::ALL, &[BucketScope::Account, BucketScope::Site]);
        assert_eq!(BucketScope::parse("guest"), None);
    }
}
