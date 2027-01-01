// SPDX-License-Identifier: Apache-2.0
//! `ever-now-core` — the foundation tier.
//!
//! Domain vocabulary every other tier shares: money, identity, the event envelope, the ports the
//! core depends on, and the error type. **Tier 0**: it depends on third-party crates only, never
//! on another Ever Now crate.
//!
//! It also deliberately contains no database driver, no HTTP router and no async runtime. That is
//! asserted by a test rather than assumed, because the property is easy to lose by accident and
//! expensive to recover.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "assertions in tests are the point; a failed expect IS the test failing"
    )
)]

pub mod entity;
pub mod error;
pub mod event;
pub mod fees;
pub mod handle;
pub mod idempotency;
pub mod money;
pub mod money_position;
pub mod ports;
pub mod principal;
pub mod slot;
pub mod web_origin;

pub use entity::{PlatformEntity, Rail};
pub use error::{EverNowError, Result};
pub use event::{Event, EventType, Topic};
pub use fees::{FeeBand, FeeSchedule, month_start, previous_month_start};
pub use handle::{
    handle_skeleton, is_claimable_handle, is_well_formed_handle, profile_path, profile_url,
    reserved_confusable,
};
pub use idempotency::{
    ConflictReason, ReplayConflict, RequestFingerprint, check_replay, key_label,
};
pub use money::{Currency, Money};
pub use money_position::{MoneyPosition, ReturnKind};
pub use ports::{
    Announcement, Announcements, Clock, EventPublisher, JobSpec, Jobs, MoneyCommand, OutboxSource,
    PASS_THROUGH_PURPOSES, PendingEvent, RailOp,
};
pub use principal::{AccountId, Principal};
pub use slot::{MinimumSale, Rate, SellerKind, SlotDuration, SlotPreset, slot_window, utc_stamp};
pub use web_origin::{DEFAULT_ORIGIN, ORIGIN_VAR, normalise_origin, origin_digest, resolve_origin};
