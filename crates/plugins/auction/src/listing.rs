// SPDX-License-Identifier: Apache-2.0
//! **`listing.updated`: a listing's stored terms changed** (spec 033 FR-015).
//!
//! # Why the whole listing and not a diff
//!
//! Ever Ops mirrors a profile's terms. A consumer handed only "the floor moved" has to have held
//! every earlier event, in order, to know the listing; one that missed a delivery mirrors a wrong
//! price until the next edit. So each event carries the listing AS HELD after the change — the
//! terms a buyer is offered, in the public profile's units — plus `changed`, the names of what moved,
//! and `version`: the same opaque digest the workspace read-back serves and `If-Match` compares, so
//! a consumer can tell an old event from the current state without parsing anything.
//!
//! # Once per committed change, never for a re-save
//!
//! The writers lock the listing, write, and hand [`changed`] what they locked; it reads the row
//! back in the same transaction and compares. Nothing moved — a console re-save, a pause of a paused
//! listing, a sale at the floor with no reset waiting — returns `None`, so nothing is published.
//! Several writes in one transaction (the workspace's listing write with its pause) are compared
//! once, around all of them, so they publish one event. `queue_until` is not a term — every sale
//! moves it, and `time.slot_won` already says so — and is never compared.
//!
//! # Who writes
//!
//! `source` says which surface: `console` (the seller's own routes, whatever credential reached
//! them), `workspace_api` (`/v1/seller-workspace`) or `engine` (the ratchet at a sale, D9, and a
//! pending reset landing at a lapse). The composition root fills `workspace_id`, which is identity's
//! fact and not this plugin's (`ever_now_checkout::sale_facts::fill`).
//!
//! # Public, in part
//!
//! The terms are what the public profile already shows, so `PublicProjection::ever_now_defaults`
//! lets them, the seller and `changed` onto the credential-free stream. The pending reset, the
//! version, the source and the workspace stay off it (FR-021).

use ever_now_core::{Money, PendingEvent, Result};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::operator::StartRule;
use crate::store::{self, ListingRow};

/// The event type.
pub const LISTING_UPDATED: &str = "listing.updated";
/// The `schema_version` it is written at (spec 033 FR-002).
pub const LISTING_SCHEMA_VERSION: u32 = 1;

/// Which surface changed the listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The seller's own routes (`/v1/sellers/{seller}/…`), from the console or with a key.
    Console,
    /// The seller workspace's routes (spec 034).
    WorkspaceApi,
    /// The market itself: the D9 ratchet at a sale, a pending reset landing at a lapse.
    Engine,
}

impl Source {
    /// The wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Console => "console",
            Self::WorkspaceApi => "workspace_api",
            Self::Engine => "engine",
        }
    }
}

/// The listing's version: a digest of every stored term a buyer is offered, so ANY change — a
/// console edit, an API write, a sale's ratchet (D9), a pending reset — moves it, and a write that
/// changes nothing leaves it where it was (spec 034 FR-020). Opaque to callers; compare, never
/// parse. The workspace read-back serves it and `If-Match` compares it; `listing.updated` carries
/// it, so the three can never disagree.
#[must_use]
pub fn version(listing: &ListingRow) -> String {
    let mut canonical = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}",
        listing.block.whole_seconds(),
        listing.floor.minor(),
        listing.floor.currency().code(),
        listing.pending_floor.map_or(-1, Money::minor),
        listing.paused,
        listing.escrow,
        listing.lead_offset.whole_seconds(),
        listing.seller,
    );
    // Appended only off the default, so every version written before the rule existed is unmoved.
    if listing.start_rule != StartRule::Queue {
        canonical.push('|');
        canonical.push_str(listing.start_rule.token());
    }
    // The same for a fixed price (spec 037): an auction listing's version is unmoved by the feature
    // existing, and any change to a fixed price's terms moves it (FR-020's no-op detection).
    if listing.pricing != crate::fixed::Pricing::auction() {
        use core::fmt::Write as _;
        let pricing = &listing.pricing;
        let _ = write!(
            canonical,
            "|{}|{}|{}",
            pricing.mode.token(),
            pricing.list_price.map_or(-1, Money::minor),
            pricing
                .billing_mode
                .map_or("", crate::fixed::BillingMode::token),
        );
        for offer in &pricing.offers {
            let _ = write!(canonical, "|{}:{}", offer.hours, offer.discount_bps);
        }
    }
    // And for a trial (spec 040).
    if let Some(hours) = listing.trial_hours {
        use core::fmt::Write as _;
        let _ = write!(canonical, "|trial:{hours}");
    }
    // And for hours paid out as they are used (spec 039).
    if let Some(days) = listing.settlement.validity_days() {
        use core::fmt::Write as _;
        let _ = write!(canonical, "|pool:{days}");
    }
    let digest = Sha256::digest(canonical.as_bytes());
    digest
        .iter()
        .take(8)
        .fold(String::with_capacity(16), |mut out, byte| {
            use core::fmt::Write as _;
            let _ = write!(out, "{byte:02x}");
            out
        })
}

/// The listing as `listing.updated` carries it: the terms in the public profile's units
/// (durations in nanoseconds, as decimal strings — time is the only unit, D31), the pending reset,
/// the start rule, and how it is sold (spec 037: the mode, the hourly list price, the hour-block
/// offers and the billing mode; an auction listing carries `auction`, nulls and no offers), and the
/// trial it offers (spec 040), and how its sales are paid out (spec 039).
#[must_use]
pub fn terms(listing: &ListingRow) -> Value {
    json!({
        "block_nanos": listing.block.whole_nanoseconds().to_string(),
        "floor_minor": listing.floor.minor(),
        "currency": listing.floor.currency().code(),
        "pending_floor_minor": listing.pending_floor.map(Money::minor),
        "lead_offset_nanos": listing.lead_offset.whole_nanoseconds().to_string(),
        "escrow": listing.escrow,
        "paused": listing.paused,
        "start_rule": listing.start_rule.token(),
        "mode": listing.pricing.mode.token(),
        "list_price_minor": listing.pricing.list_price.map(Money::minor),
        "offers": listing
            .pricing
            .offers
            .iter()
            .map(|o| json!({ "hours": o.hours, "discount_bps": o.discount_bps }))
            .collect::<Vec<_>>(),
        "billing_mode": listing.pricing.billing_mode.map(crate::fixed::BillingMode::token),
        "trial_offered": listing.trial_hours.is_some(),
        "trial_hours": listing.trial_hours,
        "settlement": listing.settlement.token(),
        "pool_validity_days": listing.settlement.validity_days(),
    })
}

/// The names of the terms that differ between `before` and `after`, in [`terms`]' order. Every
/// term when there was no listing before.
#[must_use]
pub fn differences(before: Option<&ListingRow>, after: &ListingRow) -> Vec<&'static str> {
    let now = terms(after);
    let then = before.map(terms);
    [
        "block_nanos",
        "floor_minor",
        "currency",
        "pending_floor_minor",
        "lead_offset_nanos",
        "escrow",
        "paused",
        "start_rule",
        "mode",
        "list_price_minor",
        "offers",
        "billing_mode",
        "trial_offered",
        "trial_hours",
        "settlement",
        "pool_validity_days",
    ]
    .into_iter()
    .filter(|name| then.as_ref().is_none_or(|then| then[*name] != now[*name]))
    .collect()
}

/// The event for a change, composed from the listing as it now stands.
#[must_use]
pub fn event(
    after: &ListingRow,
    changed: &[&str],
    source: Source,
    updated_at: OffsetDateTime,
) -> PendingEvent {
    PendingEvent::new(
        format!("seller/{}", after.seller),
        LISTING_UPDATED,
        json!({
            "schema_version": LISTING_SCHEMA_VERSION,
            "seller": after.seller,
            "seller_handle": after.seller,
            // Identity's fact, filled by the composition root before the row is written.
            "workspace_id": Value::Null,
            "listing": terms(after),
            "changed": changed,
            "source": source.token(),
            "version": version(after),
            "updated_at": crate::engine::wire(updated_at),
        }),
    )
}

/// `listing.updated` for whatever the caller's transaction changed since it read `before` — or
/// `None` when nothing a buyer is offered moved (or there is no listing to describe).
///
/// Call it after the last write of the transaction, with the row as it was locked before the
/// first.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn changed(
    conn: &mut PgConnection,
    seller: &str,
    before: Option<&ListingRow>,
    source: Source,
) -> Result<Option<PendingEvent>> {
    let Some(after) = store::read_listing(conn, seller).await? else {
        return Ok(None);
    };
    let changed = differences(before, &after);
    if changed.is_empty() {
        return Ok(None);
    }
    // The transaction's own clock: the instant the store stamped `updated_at` with.
    let updated_at: OffsetDateTime = sqlx::query_scalar("SELECT now()")
        .fetch_one(&mut *conn)
        .await
        .map_err(store::upstream)?;
    Ok(Some(event(&after, &changed, source, updated_at)))
}

#[cfg(test)]
mod tests {
    use core::fmt::Write as _;

    use ever_now_core::{Currency, Money};
    use sha2::{Digest as _, Sha256};
    use time::{Duration, OffsetDateTime};

    use super::{Source, differences, event, version};
    use crate::operator::StartRule;
    use crate::store::ListingRow;

    fn listing() -> ListingRow {
        ListingRow {
            seller: "maria".to_owned(),
            block: Duration::hours(1),
            floor: Money::from_minor(6_000, Currency::Usd),
            pending_floor: None,
            paused: false,
            escrow: true,
            lead_offset: Duration::ZERO,
            queue_until: OffsetDateTime::UNIX_EPOCH,
            start_rule: StartRule::Queue,
            pricing: crate::fixed::Pricing::auction(),
            trial_hours: None,
            settlement: crate::pool::Settlement::Block,
        }
    }

    #[test]
    fn a_re_save_differs_in_nothing_and_a_one_field_change_in_that_field() {
        let held = listing();
        // The re-save, and the queue moving under a sale: neither is a term.
        let mut sold = held.clone();
        sold.queue_until = OffsetDateTime::UNIX_EPOCH + Duration::days(1);
        assert!(differences(Some(&held), &held).is_empty());
        assert!(differences(Some(&held), &sold).is_empty());
        assert_eq!(version(&held), version(&sold));
        // The control: one field, one name, a new version.
        let mut raised = held.clone();
        raised.floor = Money::from_minor(6_500, Currency::Usd);
        assert_eq!(differences(Some(&held), &raised), vec!["floor_minor"]);
        assert_ne!(version(&held), version(&raised));
        // A listing created is every term.
        assert_eq!(differences(None, &held).len(), 16);
    }

    #[test]
    fn a_pool_moves_the_version_and_a_block_listing_keeps_its_own() {
        let held = listing();
        let mut pooled = held.clone();
        pooled.settlement = crate::pool::Settlement::Pool { validity_days: 90 };
        assert_eq!(
            differences(Some(&held), &pooled),
            vec!["settlement", "pool_validity_days"]
        );
        assert_ne!(version(&held), version(&pooled));
        let mut longer = pooled.clone();
        longer.settlement = crate::pool::Settlement::Pool { validity_days: 120 };
        assert_eq!(
            differences(Some(&pooled), &longer),
            vec!["pool_validity_days"]
        );
        assert_ne!(version(&pooled), version(&longer));
    }

    #[test]
    fn a_trial_moves_the_version_and_a_listing_that_offers_none_keeps_its_own() {
        let held = listing();
        let mut trial = held.clone();
        trial.trial_hours = Some(4);
        assert_eq!(
            differences(Some(&held), &trial),
            vec!["trial_offered", "trial_hours"]
        );
        assert_ne!(version(&held), version(&trial));
        let mut shorter = trial.clone();
        shorter.trial_hours = Some(2);
        assert_eq!(differences(Some(&trial), &shorter), vec!["trial_hours"]);
        assert_ne!(version(&trial), version(&shorter));
    }

    /// Spec 037 on `listing.updated`: a pricing-only edit is a change — it is
    /// named, the version moves — while an auction listing's version is the one it had before
    /// the feature existed.
    #[test]
    fn a_pricing_only_edit_is_named_and_moves_the_version() {
        use crate::fixed::{HourOffer, ListingMode};
        let held = listing();
        let mut fixed = held.clone();
        fixed.pricing.mode = ListingMode::FixedPrice;
        fixed.pricing.list_price = Some(Money::from_minor(2_900, Currency::Usd));
        assert_eq!(
            differences(Some(&held), &fixed),
            vec!["mode", "list_price_minor"]
        );
        assert_ne!(version(&held), version(&fixed));
        let mut offered = fixed.clone();
        offered.pricing.offers = vec![HourOffer {
            hours: 10,
            discount_bps: 1_000,
        }];
        assert_eq!(differences(Some(&fixed), &offered), vec!["offers"]);
        assert_ne!(version(&fixed), version(&offered));
        // An auction listing's version is the digest it had before the feature existed: the
        // canonical string with no pricing suffix.
        let before_n6 = Sha256::digest(b"3600|6000|USD|-1|false|true|0|maria");
        let expected = before_n6
            .iter()
            .take(8)
            .fold(String::new(), |mut out, byte| {
                let _ = write!(out, "{byte:02x}");
                out
            });
        assert_eq!(version(&held), expected);
    }

    #[test]
    fn the_event_carries_the_whole_listing_and_names_its_source() {
        let held = listing();
        let event = event(
            &held,
            &["paused"],
            Source::WorkspaceApi,
            OffsetDateTime::UNIX_EPOCH,
        );
        assert_eq!(event.topic, "seller/maria");
        assert_eq!(event.data["listing"]["block_nanos"], "3600000000000");
        assert_eq!(event.data["listing"]["floor_minor"], 6_000);
        assert_eq!(event.data["changed"], serde_json::json!(["paused"]));
        assert_eq!(event.data["source"], "workspace_api");
        assert_eq!(event.data["version"], version(&held));
        assert!(event.data["workspace_id"].is_null());
    }
}
