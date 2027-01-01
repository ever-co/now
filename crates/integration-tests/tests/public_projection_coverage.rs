// SPDX-License-Identifier: Apache-2.0
//! Every event type the plugins actually publish is classified for the public stream.
//!
//! This test lives here, and not beside the projection, for a tier reason that is the whole point:
//! `ever-now-realtime` sits BELOW the plugins, so it cannot import their event-type constants and
//! its own version of this check compares a hand-copied list of strings against a count in the
//! same file — a test that cannot fail for the reason its name gives. Up here both sides are
//! visible, so the constants are imported by name: rename or delete one and this stops compiling.
//!
//! What it still cannot catch is a BRAND-NEW type nobody adds here. That is deliberate rather than
//! forgotten: the projection denies by default and logs a warning naming the unclassified type, so
//! the runtime guard is the one that needs nobody to remember anything. This test covers the
//! regression that is actually likely — a constant renamed or a classification deleted.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_moderation_api::{MODERATION_HELD, MODERATION_SCREEN_UNAVAILABLE};
use ever_now_plugin_activation::ACCOUNT_ACTIVATED;
use ever_now_plugin_auction::engine::{
    AUCTION_EXTENDED, AUCTION_LAPSED, AUCTION_OPENED, BID_LEADING, CONTACT_EXCHANGE_READY,
    ESCROW_DISPUTED, ESCROW_RELEASED, ESCROW_RESOLVED, SLOT_CANCELLED, SLOT_ENDED, SLOT_STARTED,
    SLOT_WON,
};
use ever_now_plugin_auction::listing::LISTING_UPDATED;
use ever_now_plugin_feedback::FEEDBACK_REVEALED;
use ever_now_plugin_gauzy::writer::NEEDS_CREDENTIALS as GAUZY_NEEDS_CREDENTIALS;
use ever_now_plugin_host::EARNINGS_SETTLED;
use ever_now_plugin_notify::relay::RELAY_MESSAGE;
use ever_now_plugin_ranks::RANK_CLAIMED;
use ever_now_realtime::PublicProjection;
use ever_now_worker::payout_events::PAYOUT_PAID;
use ever_now_worker::refund_events::{REFUND_FAILED, REFUND_SETTLED, REFUND_STARTED};

/// The trial events (spec 033 FR-017): catalogued and classified ahead of spec 040, which writes them,
/// so there is no publisher's constant to import yet — the catalogue's own entries name them.
fn trial_types() -> Vec<&'static str> {
    ever_now_plugin_webhooks::catalogue::CATALOGUE
        .iter()
        .filter(|entry| entry.pending.is_some())
        .map(|entry| entry.event_type)
        .collect()
}

#[test]
fn every_published_event_type_is_classified_for_the_public_stream() {
    let projection = PublicProjection::ever_now_defaults();
    for event_type in [
        SLOT_WON,
        BID_LEADING,
        AUCTION_OPENED,
        AUCTION_LAPSED,
        ESCROW_RELEASED,
        ESCROW_DISPUTED,
        ESCROW_RESOLVED,
        CONTACT_EXCHANGE_READY,
        RELAY_MESSAGE,
        REFUND_STARTED,
        REFUND_SETTLED,
        REFUND_FAILED,
        RANK_CLAIMED,
        EARNINGS_SETTLED,
        MODERATION_HELD,
        MODERATION_SCREEN_UNAVAILABLE,
        // Spec 033: the block's own lifecycle, the extension, the activation and the reveal.
        SLOT_STARTED,
        SLOT_ENDED,
        SLOT_CANCELLED,
        AUCTION_EXTENDED,
        ACCOUNT_ACTIVATED,
        FEEDBACK_REVEALED,
        // Spec 041: a seller's Gauzy connection.
        GAUZY_NEEDS_CREDENTIALS,
        // Spec 033 phase B.
        LISTING_UPDATED,
        PAYOUT_PAID,
    ]
    .into_iter()
    .chain(trial_types())
    {
        assert!(
            projection.classifies(event_type),
            "`{event_type}` is published but not classified — it would travel as a bare envelope, \
             and the day somebody adds an identity to it that envelope is where it would go"
        );
    }

    // The control: the predicate can say no. Without it "classifies everything" would satisfy the
    // loop above while telling us nothing about whether the projection distinguishes anything.
    assert!(
        !projection.classifies("some.type.nobody.publishes"),
        "an unclassified type must report as unclassified, or the assertions above are vacuous"
    );
}

/// The escrow gate publishes NOTHING to the public stream, and that is load-bearing.
///
/// Its events carry a slot ULID, and `GET /v1/slots/{id}` answers anyone who has one — so a public
/// escrow payload opens what one buyer paid and what became of it. Beyond that, a release reason states
/// whether a named seller's buyer refused to confirm, which is that buyer's private conduct.
#[test]
fn the_escrow_gate_publishes_nothing_public() {
    let projection = PublicProjection::ever_now_defaults();
    for event_type in [
        ESCROW_RELEASED,
        ESCROW_DISPUTED,
        ESCROW_RESOLVED,
        // D86's contact exchange, the relay and the refund lifecycle join the same rule for the
        // same reason: each names a person beside their money or their conduct, and `/rt/sse`
        // takes no credential.
        CONTACT_EXCHANGE_READY,
        RELAY_MESSAGE,
        REFUND_STARTED,
        REFUND_SETTLED,
        REFUND_FAILED,
    ] {
        assert!(
            projection.classifies(event_type),
            "`{event_type}` must be classified explicitly, so its silence is deliberate rather \
             than the deny-by-default path warning on every escrow event"
        );
        assert!(
            projection.public_fields(event_type).is_empty(),
            "`{event_type}` must publish no public field: its slot id joins to the buyer's account"
        );
    }

    // The control: a type that IS public still reports fields, so "empty" above is a fact about
    // escrow rather than about the accessor returning nothing for everybody.
    assert!(
        !projection.public_fields(SLOT_WON).is_empty(),
        "a sale is public — if this is empty the accessor is broken, not the escrow rule"
    );
}

/// The moderation gate publishes NOTHING to the public stream, and that is load-bearing.
///
/// `moderation.held` carries a submission id, and `p_moderation.submission` joins that id to a
/// handle or an account — so a public payload would be a live feed of whose content the screen
/// refused, which is exactly the reporter/rationale privacy spec 019 FR-026 rules on, inverted.
/// `moderation.screen_unavailable` is worse: an unauthenticated announcement that the platform's
/// content defence is currently down.
///
/// Both are still CLASSIFIED, so their silence is a decision rather than the deny-by-default path
/// warning on every hold — and this test can tell those apart, which is the whole point of
/// `classifies` being separate from `public_fields`.
#[test]
fn the_moderation_gate_publishes_nothing_public() {
    let projection = PublicProjection::ever_now_defaults();
    for event_type in [MODERATION_HELD, MODERATION_SCREEN_UNAVAILABLE] {
        assert!(
            projection.classifies(event_type),
            "`{event_type}` must be classified explicitly"
        );
        assert!(
            projection.public_fields(event_type).is_empty(),
            "`{event_type}` must publish no public field"
        );
    }

    // The control: a genuinely public type still reports fields.
    assert!(!projection.public_fields(RANK_CLAIMED).is_empty());
}

/// A seller's Gauzy connection publishes NOTHING public (spec 041): the event
/// names a seller's own books and is mailed to its owner, and that is all.
#[test]
fn the_gauzy_connection_publishes_nothing_public() {
    let projection = PublicProjection::ever_now_defaults();
    assert!(projection.classifies(GAUZY_NEEDS_CREDENTIALS));
    assert!(
        projection.public_fields(GAUZY_NEEDS_CREDENTIALS).is_empty(),
        "`{GAUZY_NEEDS_CREDENTIALS}` must publish no field"
    );
    // The control: a public market fact does publish fields, so `is_empty` is answering.
    assert!(!projection.public_fields(SLOT_WON).is_empty());
}

/// FR-021 (spec 033): of everything `time.slot_won` version 2 added, three facts are public by
/// nature — how the sale was made, what kind of seller made it (the badge every board row shows)
/// and when it starts — and nothing else travels. `time.slot_started` publishes nothing.
///
/// Checked on a version 2 payload as the product writes one, not only on the allowlist: a dotted
/// path that grafted a parent object would pass a list comparison and still put `price` or
/// `ever_ops_link` on the wire.
#[test]
fn a_sale_s_version_2_additions_stay_off_the_public_stream_but_three() {
    let projection = PublicProjection::ever_now_defaults();
    let sale = serde_json::json!({
        "schema_version": 2, "sale": "bid:k:capture", "seller": "maria", "buyer": "01JBUYER",
        "amount_minor": 6000, "currency": "USD", "escrow": true,
        "slot": { "start": "2026-10-30T12:00:00Z", "end": "2026-10-30T13:00:00Z" },
        "scheduled_start": "2026-10-30T12:00:00Z", "starts_kind": "queue",
        "slot_id": "01JSLOT", "sale_type": "buy_now", "seller_handle": "maria",
        "workspace_id": "01JWORKSPACE", "buyer_handle": "sam", "kind": "agent",
        "price": { "amount_minor": 6000, "buyer_fee_minor": 300, "total_charge_minor": 6300,
                   "seller_fee_minor": null, "net_minor": null, "list_price_minor": null,
                   "discount_bps": null, "currency": "USD" },
        "settlement": "block", "first_purchase": true, "managed_by": "ever-ops",
        "provider_ref": "p-1",
        "ever_ops_link": { "instance_url": "https://ops.example.test", "kind": "agent", "ref": "a-1",
                         "provider_ref": "p-1" },
        "team_id": null, "members": [], "risk": null, "engagement_ref": null,
    });
    let public = projection.project(SLOT_WON, &sale);
    let keys: Vec<&str> = public
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    for field in ["sale_type", "kind", "scheduled_start"] {
        assert!(
            keys.contains(&field),
            "`{field}` is public by FR-021: {public}"
        );
    }
    for field in [
        "buyer",
        "buyer_handle",
        "slot_id",
        "sale",
        "workspace_id",
        "price",
        "managed_by",
        "provider_ref",
        "ever_ops_link",
        "members",
        "team_id",
        "first_purchase",
        "starts_kind",
        "seller_handle",
        "settlement",
        "risk",
        "engagement_ref",
        "schema_version",
    ] {
        assert!(
            !keys.contains(&field),
            "`{field}` reached the public stream: {public}"
        );
    }
    // The control: the v1 facts still travel, so the absences above are the allowlist's doing.
    assert!(
        keys.contains(&"amount_minor") && keys.contains(&"seller"),
        "{public}"
    );

    assert!(projection.classifies(SLOT_STARTED));
    assert!(
        projection.public_fields(SLOT_STARTED).is_empty(),
        "a block's start names its buyer and publishes nothing"
    );
}

/// FR-021 for phase B (spec 033): the refund copies, the payout and the trial events publish
/// nothing; a listing change publishes the terms the public profile already shows, the seller and
/// what moved — and not the pending reset, the version, the source or the workspace.
#[test]
fn phase_b_s_types_publish_what_fr_021_allows_and_nothing_else() {
    let projection = PublicProjection::ever_now_defaults();
    let trials = trial_types();
    assert_eq!(trials.len(), 4, "{trials:?}");
    for event_type in [REFUND_STARTED, REFUND_SETTLED, REFUND_FAILED, PAYOUT_PAID]
        .into_iter()
        .chain(trials)
    {
        assert!(projection.classifies(event_type), "`{event_type}`");
        assert!(
            projection.public_fields(event_type).is_empty(),
            "`{event_type}` names an account beside its money or an applicant's answers"
        );
    }
    // The seller's copy of a refund, as written: on a public topic, and nothing of it travels.
    let copy = serde_json::json!({
        "schema_version": 2, "movement_key": "money.refund_committed|auction:k", "payer": "01JB",
        "amount_minor": 6300, "currency": "USD", "slot_id": "01JSLOT", "sale": "bid:k:capture",
        "seller": "maria", "buyer": "01JB", "reason": "cancellation", "minutes_refunded": null,
    });
    assert_eq!(
        projection.project(REFUND_STARTED, &copy),
        serde_json::json!({}),
        "the seller's copy of a refund leaked onto the public stream"
    );

    let change = serde_json::json!({
        "schema_version": 1, "seller": "maria", "seller_handle": "maria",
        "workspace_id": "01JWORKSPACE",
        "listing": { "block_nanos": "3600000000000", "floor_minor": 8000, "currency": "USD",
                     "pending_floor_minor": 5000, "lead_offset_nanos": "0", "escrow": true,
                     "paused": false, "start_rule": "queue" },
        "changed": ["floor_minor", "pending_floor_minor"], "source": "engine",
        "version": "4f1c0a9be27d3c55", "updated_at": "2026-10-31T09:12:44Z",
    });
    let public = projection.project(LISTING_UPDATED, &change);
    for (path, expected) in [
        ("/seller", serde_json::json!("maria")),
        ("/listing/floor_minor", serde_json::json!(8000)),
        ("/listing/block_nanos", serde_json::json!("3600000000000")),
        ("/listing/paused", serde_json::json!(false)),
        // Only the public names: the pending reset moved too, and that stays private.
        ("/changed", serde_json::json!(["floor_minor"])),
    ] {
        assert_eq!(public.pointer(path), Some(&expected), "{path}: {public}");
    }
    assert!(
        !projection.withholds(LISTING_UPDATED, &change),
        "a public term moved"
    );
    // How it is sold and the hourly price are on the public profile too: a change of one of them
    // alone is news to a page that shows it (spec 050).
    for name in ["mode", "list_price_minor"] {
        let mut price_only = change.clone();
        price_only["changed"] = serde_json::json!([name]);
        assert!(
            !projection.withholds(LISTING_UPDATED, &price_only),
            "a change of `{name}` alone would never reach an open page"
        );
        assert_eq!(
            projection.project(LISTING_UPDATED, &price_only)["changed"],
            serde_json::json!([name])
        );
    }
    // A floor reset recorded and nothing else: no public term moved, so the public stream carries
    // nothing for it at all — even the name would say a lower price is waiting.
    let mut reset_only = change.clone();
    reset_only["changed"] = serde_json::json!(["pending_floor_minor"]);
    assert!(
        projection.withholds(LISTING_UPDATED, &reset_only),
        "a private-only listing change would cross the public stream"
    );
    assert_eq!(
        projection.project(LISTING_UPDATED, &reset_only)["changed"],
        serde_json::json!([])
    );
    for path in [
        "/listing/pending_floor_minor",
        "/version",
        "/source",
        "/workspace_id",
        "/seller_handle",
        "/updated_at",
        "/schema_version",
    ] {
        assert!(
            public.pointer(path).is_none(),
            "`{path}` reached the public stream: {public}"
        );
    }
}
