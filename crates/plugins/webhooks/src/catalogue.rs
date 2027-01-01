// SPDX-License-Identifier: Apache-2.0
//! **The event catalogue: every type an endpoint can receive, in one place** (spec 033 FR-003).
//!
//! An integrator writes a handler per event type, against a shape, and keeps it for years. So each
//! type an endpoint can be sent is listed here with the topic families it is published on, the
//! version of its shape it is written at today, every JSON Schema it has been published under
//! (`contracts/events/<type>.v<n>.schema.json`, embedded, so the `OpenAPI` document serves the same
//! bytes the repository holds) and its public allowlist — what `PublicProjection::ever_now_defaults`
//! lets onto the credential-free stream.
//!
//! # Why the list is strings and not the plugins' constants
//!
//! This plugin sits beside the ones that publish (T4: no sibling edges), so it cannot import
//! `SLOT_WON`. The integration crate can see both sides, and
//! `crates/integration-tests/tests/event_catalogue.rs` holds them level: every publishing constant
//! has an entry, every entry's allowlist IS the projection's, every entry's version is its newest
//! schema file and every schema file has an entry. Rename a constant and that test stops compiling;
//! add a type without an entry and [`unregistered`] names it.
//!
//! # Completeness, measured on what was actually written
//!
//! A list nobody checks against the outbox describes the product its author remembered. So the
//! check is [`unregistered`]: the rows on an endpoint-ownable topic whose type has no entry here.
//! The catalogue test runs the sale lifecycle on real Postgres and requires it to find nothing — and
//! requires it to find the type a deliberately dirty fixture writes, which is what proves it looks.

use ever_now_core::Result;
use sqlx::{PgConnection, Row as _};

use crate::upstream;

/// A topic family an endpoint can own (`store::owned_topics`, `store::workspace_topics`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// `account/{id}` — an account's own lifecycle.
    Account,
    /// `money/{id}` — money facts where the account is the payer (or, later, the payee).
    Money,
    /// `seller/{handle}` — a seller's market.
    Seller,
    /// `workspace/{id}` — facts about a seller workspace itself (spec 034).
    Workspace,
}

impl Family {
    /// Every family an endpoint can own.
    pub const ALL: [Self; 4] = [Self::Account, Self::Money, Self::Seller, Self::Workspace];

    /// The topic prefix, slash included.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Account => "account/",
            Self::Money => "money/",
            Self::Seller => "seller/",
            Self::Workspace => "workspace/",
        }
    }

    /// The family `topic` belongs to, or `None` for a topic no endpoint can own (`board/…`,
    /// `slot/…`, `moderation`, …).
    #[must_use]
    pub fn of(topic: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|family| topic.starts_with(family.prefix()))
    }
}

/// One published version of an event's shape.
#[derive(Debug, Clone, Copy)]
pub struct Schema {
    /// The version, as `data.schema_version` carries it (a missing field reads as 1).
    pub version: u32,
    /// The file under `contracts/events/`.
    pub file: &'static str,
    /// The file's bytes.
    pub json: &'static str,
    /// How a body of THIS version reads in the previous version's shape, for an endpoint pinned to
    /// that one. `None` means the previous schema's own fields — every version so far is a strict
    /// superset of the one before it (`validate-events.cjs` holds that), so dropping what the older
    /// schema does not declare IS the older shape. A version that removes or redefines a field
    /// supplies its converter here.
    pub downgrade: Option<fn(&serde_json::Value) -> serde_json::Value>,
}

/// One catalogued event type.
#[derive(Debug, Clone, Copy)]
pub struct Entry {
    /// The type, as `ever_now_outbox.event_type` and the delivered body's `type` carry it.
    pub event_type: &'static str,
    /// The version written today — `data.schema_version` on every new row. Named `latest` rather
    /// than `version` so `tools/check-migrations-registered.mjs`, which reads every `version:` in a
    /// plugin's sources as a migration's, does not count these as migrations.
    pub latest: u32,
    /// The endpoint-ownable families it is published on.
    pub families: &'static [Family],
    /// One sentence, for the `OpenAPI` `webhooks` object.
    pub summary: &'static str,
    /// The dotted payload paths the public stream carries — `PublicProjection::ever_now_defaults`'s
    /// entry for this type, held equal to it by the catalogue test.
    pub public: &'static [&'static str],
    /// Every version published, oldest first; the last is [`Entry::latest`]'s.
    pub schemas: &'static [Schema],
    /// `None` for a type the product writes today; otherwise who will write it. Its schema is
    /// published ahead of its emitter so an integrator can build the handler first (FR-017), and
    /// the catalogue test holds that nothing writes it yet.
    pub pending: Option<&'static str>,
}

impl Entry {
    /// The schema of the version written today.
    #[must_use]
    pub fn current(&self) -> Option<&Schema> {
        self.schemas
            .iter()
            .find(|schema| schema.version == self.latest)
    }

    /// The schema of `version`, if it was published.
    #[must_use]
    pub fn schema(&self, version: u32) -> Option<&Schema> {
        self.schemas.iter().find(|schema| schema.version == version)
    }
}

macro_rules! schema {
    ($version:literal, $file:literal) => {
        Schema {
            version: $version,
            file: $file,
            json: include_str!(concat!("../../../../contracts/events/", $file)),
            downgrade: None,
        }
    };
}

/// The seller-topic families every sale-lifecycle event is published on.
const SELLER: &[Family] = &[Family::Seller];

/// Every event type an endpoint can receive.
pub static CATALOGUE: &[Entry] = &[
    Entry {
        event_type: "time.slot_won",
        latest: 2,
        families: SELLER,
        summary: "A block was sold: the sale, its slot, its price, and the seller's kind, team, operator and workspace. Never the buyer's e-mail.",
        public: &[
            "auction",
            "seller",
            "amount_minor",
            "currency",
            "escrow",
            "slot.start",
            "slot.end",
            "sale_type",
            "kind",
            "scheduled_start",
        ],
        schemas: &[
            schema!(1, "time.slot_won.v1.schema.json"),
            schema!(2, "time.slot_won.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "time.slot_started",
        latest: 1,
        families: SELLER,
        summary: "A purchased block's time has begun. Never for a block cancelled before its start.",
        public: &[],
        schemas: &[schema!(1, "time.slot_started.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "time.slot_ended",
        latest: 2,
        families: SELLER,
        summary: "A purchased block's time has passed, and the buyer's window to refuse it is open.",
        public: &[],
        schemas: &[
            schema!(1, "time.slot_ended.v1.schema.json"),
            schema!(2, "time.slot_ended.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "time.slot_cancelled",
        latest: 2,
        families: SELLER,
        summary: "A purchased block will not happen: the buyer cancelled it before it started and the whole charge is refunded (why buyer_cancelled), the seller called a paid trial off and its whole fee is refunded (why seller_cancelled), or its payment's capture was declined and no money moved (why capture_declined).",
        public: &[],
        schemas: &[
            schema!(1, "time.slot_cancelled.v1.schema.json"),
            schema!(2, "time.slot_cancelled.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "slot.contact_exchange_ready",
        latest: 2,
        families: SELLER,
        summary: "The capture succeeded: read the buyer's contact back from the workspace API from now on.",
        public: &[],
        schemas: &[
            schema!(1, "slot.contact_exchange_ready.v1.schema.json"),
            schema!(2, "slot.contact_exchange_ready.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "escrow.released",
        latest: 2,
        families: SELLER,
        summary: "Escrowed money was released to the seller.",
        public: &[],
        schemas: &[
            schema!(1, "escrow.released.v1.schema.json"),
            schema!(2, "escrow.released.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "escrow.disputed",
        latest: 2,
        families: SELLER,
        summary: "The buyer refused release; the seller is not paid while the dispute stands.",
        public: &[],
        schemas: &[
            schema!(1, "escrow.disputed.v1.schema.json"),
            schema!(2, "escrow.disputed.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "escrow.resolved",
        latest: 2,
        families: SELLER,
        summary: "A dispute was resolved: released to the seller, or refunded to the buyer.",
        public: &[],
        schemas: &[
            schema!(1, "escrow.resolved.v1.schema.json"),
            schema!(2, "escrow.resolved.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "feedback.revealed",
        latest: 2,
        families: SELLER,
        summary: "A double-blind feedback pair was revealed, with the seller's new rating totals.",
        public: &["seller", "seller_rating_count", "seller_rating_sum"],
        schemas: &[
            schema!(1, "feedback.revealed.v1.schema.json"),
            schema!(2, "feedback.revealed.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "auction.bid_leading",
        latest: 1,
        families: SELLER,
        summary: "A new bid leads the seller's open auction.",
        public: &[
            "auction",
            "seller",
            "amount_minor",
            "minimum_next_bid_minor",
            "currency",
            "scheduled_close",
            "slot.start",
            "slot.end",
            "displaced.amount_minor",
        ],
        schemas: &[schema!(1, "auction.bid_leading.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "auction.extended",
        latest: 1,
        families: SELLER,
        summary: "A bid inside the quiet period moved the auction's close.",
        public: &[],
        schemas: &[schema!(1, "auction.extended.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "auction.lapsed",
        latest: 1,
        families: SELLER,
        summary: "An auction closed with no bids.",
        public: &["auction", "seller"],
        schemas: &[schema!(1, "auction.lapsed.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "rank.claimed",
        latest: 1,
        families: SELLER,
        summary: "Rank was bought on a board, heard on the seller's own topic.",
        public: &[
            "seller",
            "tag",
            "locale",
            "market",
            "day",
            "amount_minor",
            "total_today_minor",
            "first_claim",
        ],
        schemas: &[schema!(1, "rank.claimed.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "account.activated",
        latest: 1,
        families: &[Family::Account],
        summary: "The account bought its activation.",
        public: &[],
        schemas: &[schema!(1, "account.activated.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "money.refund_started",
        latest: 2,
        families: REFUND,
        summary: "A refund was accepted by the rail and is on its way to the payer. A refund of a sold slot is also told to its seller: the same body, on the seller's topic.",
        public: &[],
        schemas: &[
            schema!(1, "money.refund_started.v1.schema.json"),
            schema!(2, "money.refund_started.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "money.refund_settled",
        latest: 2,
        families: REFUND,
        summary: "The rail confirmed the refund reached the payer. A refund of a sold slot is also told to its seller.",
        public: &[],
        schemas: &[
            schema!(1, "money.refund_settled.v1.schema.json"),
            schema!(2, "money.refund_settled.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "money.refund_failed",
        latest: 2,
        families: REFUND,
        summary: "The rail could not return the money; the payer is still owed it. A refund of a sold slot is also told to its seller.",
        public: &[],
        schemas: &[
            schema!(1, "money.refund_failed.v1.schema.json"),
            schema!(2, "money.refund_failed.v2.schema.json"),
        ],
        pending: None,
    },
    Entry {
        event_type: "listing.updated",
        latest: 1,
        families: SELLER,
        summary: "A listing's terms changed: the whole listing as held, the terms that moved, who moved them and the listing's version. Never for a save that changed nothing.",
        public: &[
            "seller",
            "listing.block_nanos",
            "listing.floor_minor",
            "listing.currency",
            "listing.lead_offset_nanos",
            "listing.escrow",
            "listing.paused",
            "listing.start_rule",
            "changed",
        ],
        schemas: &[schema!(1, "listing.updated.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "payout.paid",
        latest: 1,
        families: &[Family::Money, Family::Workspace],
        summary: "Ever Now paid the seller of record: the payment rail accepted a transfer of a sale's net to the payee's connected account. Not the payment processor's own bank payout. The lines sum to the amount.",
        public: &[],
        schemas: &[schema!(1, "payout.paid.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "usage.accepted",
        latest: 1,
        families: SELLER,
        summary: "A usage report's final version was accepted: the day's minutes, the version it replaces and the sales they are drawn from. Once per version; a provisional report publishes nothing.",
        public: &[],
        schemas: &[schema!(1, "usage.accepted.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "trial.applied",
        latest: 1,
        families: TRIAL,
        summary: "Somebody applied for a trial of the seller's profile.",
        public: &[],
        schemas: &[schema!(1, "trial.applied.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "trial.approved",
        latest: 1,
        families: TRIAL,
        summary: "The seller approved a trial: the held start, the frozen fee and the pay-by.",
        public: &[],
        schemas: &[schema!(1, "trial.approved.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "trial.declined",
        latest: 1,
        families: TRIAL,
        summary: "The seller declined a trial application.",
        public: &[],
        schemas: &[schema!(1, "trial.declined.v1.schema.json")],
        pending: None,
    },
    Entry {
        event_type: "trial.expired",
        latest: 1,
        families: TRIAL,
        summary: "A trial application expired, undecided or unpaid; any held start is released.",
        public: &[],
        schemas: &[schema!(1, "trial.expired.v1.schema.json")],
        pending: None,
    },
];

/// The trial events are the seller's, and its workspace's (spec 040 FR-010).
const TRIAL: &[Family] = &[Family::Seller, Family::Workspace];

/// A refund is the payer's fact, and its seller's when it returns a sold slot (spec 033 FR-013).
const REFUND: &[Family] = &[Family::Money, Family::Seller];

/// The catalogue entry for `event_type`, if it has one.
#[must_use]
pub fn entry(event_type: &str) -> Option<&'static Entry> {
    CATALOGUE
        .iter()
        .find(|entry| entry.event_type == event_type)
}

/// One outbox row an endpoint could be sent that the catalogue does not describe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unregistered {
    /// The outbox row.
    pub id: String,
    /// Where it was published.
    pub topic: String,
    /// The type nobody catalogued.
    pub event_type: String,
}

/// The completeness check (FR-003): rows after `after` on an endpoint-ownable topic whose type has
/// no [`CATALOGUE`] entry, oldest first. `topics` narrows it to those topics; empty means every
/// ownable one.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn unregistered(
    conn: &mut PgConnection,
    after: &str,
    topics: &[String],
) -> Result<Vec<Unregistered>> {
    let types: Vec<&str> = CATALOGUE.iter().map(|entry| entry.event_type).collect();
    let prefixes: Vec<String> = Family::ALL
        .iter()
        .map(|family| format!("{}%", family.prefix()))
        .collect();
    let rows = sqlx::query(
        "SELECT id, topic, event_type FROM ever_now_outbox
          WHERE id > $1
            AND topic LIKE ANY($2)
            AND (cardinality($3::TEXT[]) = 0 OR topic = ANY($3))
            AND event_type <> ALL($4)
          ORDER BY id
          LIMIT 1000",
    )
    .bind(after)
    .bind(&prefixes)
    .bind(topics)
    .bind(&types)
    .fetch_all(&mut *conn)
    .await
    .map_err(upstream)?;
    rows.iter()
        .map(|row| {
            Ok(Unregistered {
                id: row.try_get("id").map_err(upstream)?,
                topic: row.try_get("topic").map_err(upstream)?,
                event_type: row.try_get("event_type").map_err(upstream)?,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{CATALOGUE, Family, entry};

    #[test]
    fn every_entry_has_its_current_schema_and_a_family_an_endpoint_can_own() {
        assert!(!CATALOGUE.is_empty());
        for entry in CATALOGUE {
            let current = entry
                .current()
                .unwrap_or_else(|| panic!("{} has no v{} schema", entry.event_type, entry.latest));
            assert_eq!(
                current.file,
                format!("{}.v{}.schema.json", entry.event_type, entry.latest),
            );
            let parsed: serde_json::Value =
                serde_json::from_str(current.json).expect("the schema is JSON");
            assert_eq!(
                parsed["$id"],
                format!("urn:ever-now:events:{}:v{}", entry.event_type, entry.latest),
                "{} embeds the wrong file",
                entry.event_type
            );
            assert!(!entry.families.is_empty(), "{}", entry.event_type);
            // Oldest first, current last: the OpenAPI document and the docs read the last.
            assert_eq!(
                entry.schemas.last().map(|schema| schema.version),
                Some(entry.latest)
            );
        }
        // The control: a type nobody catalogued has no entry.
        assert!(entry("some.type.nobody.publishes").is_none());
        assert!(entry("time.slot_won").is_some());
    }

    #[test]
    fn a_family_is_read_off_the_topic_prefix_and_public_places_have_none() {
        assert_eq!(Family::of("seller/maria"), Some(Family::Seller));
        assert_eq!(Family::of("money/01J"), Some(Family::Money));
        assert_eq!(Family::of("workspace/01J"), Some(Family::Workspace));
        assert_eq!(Family::of("account/01J"), Some(Family::Account));
        // Places, not owners: no endpoint can be addressed these.
        assert_eq!(Family::of("boards/en/human"), None);
        assert_eq!(Family::of("slot/01J"), None);
        assert_eq!(Family::of("sellers/maria"), None);
    }
}
