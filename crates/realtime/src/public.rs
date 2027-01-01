// SPDX-License-Identifier: Apache-2.0
//! What a public subscriber is allowed to see (ruling **D74 §2.14**).
//!
//! `/rt/sse` takes no credential and accepts any topic string, and that is deliberate: a seller's
//! market is public, and the amounts, the slot and the seller are what a watcher is there for. What
//! must not travel on that wire is **who bought**. A signed-in buyer bids as their account ULID —
//! the identifier their sessions, their wallet and every future purchase key on — so a stranger
//! parked on `seller/{handle}` would otherwise harvest stable identifiers and correlate one
//! person's purchases across time.
//!
//! # Why the identifiers are not simply removed at the source
//!
//! The notification plugin resolves its recipients from exactly those fields, and it reads
//! `ever_now_outbox` **directly**. Deleting them where the event is built would silently stop the mail.
//! The two consumers are already on opposite sides of a seam — notify reads the table, public
//! subscribers read the hub, and the relay is the only thing that crosses — so the projection
//! belongs on that crossing. The committed row keeps the whole fact; the hub carries a projection
//! of it.
//!
//! # Deny by default, and why a denylist would have been the wrong shape
//!
//! The obvious fix is a list of fields known to be identities. It is also the fix that fails: the
//! next event type someone adds carries a new identity field, nobody remembers to extend the list,
//! and the leak returns silently. So this is an **allowlist of what is public, per event type**.
//! A field nobody named is dropped, and an **unclassified event type projects to an empty payload**
//! rather than to its raw one.
//!
//! The failure mode that choice buys is the survivable one. Forgetting to classify a field means a
//! page does not update — visible the first time anyone looks at the feature, and fixed by adding a
//! line. Forgetting to redact one means account identifiers on a public socket, discovered by
//! whoever was harvesting them. The projection also logs the unclassified type it emptied, so the
//! omission announces itself rather than waiting to be noticed.
//!
//! # This is a projection, not an authorisation boundary
//!
//! Every topic reachable today is public, and this decides what a *public* subscriber sees. It is
//! not a substitute for authenticating a private lane: a per-account topic would need a credential
//! on the subscription, because a topic string a client can type is not a permission.

use std::collections::HashMap;

use ever_now_core::Event;
use serde_json::{Map, Value};
use tracing::warn;

/// One allowlisted field, pre-split into the keys that reach it.
///
/// Split once at construction rather than per event: the payloads are small but the fan-out is
/// per-viewer, and D64's whole point is that this path scales with viewers.
type FieldPath = Vec<String>;

/// Which payload fields of which event types may reach a public subscriber.
///
/// Deliberately a table of what IS public rather than what is not — see the module docs. An empty
/// projection is a valid projection and publishes nothing but the envelope, which is the correct
/// behaviour for a deployment that has classified nothing.
#[derive(Debug, Clone, Default)]
pub struct PublicProjection {
    rules: HashMap<String, Vec<FieldPath>>,
    /// Array fields whose MEMBERS are not all public, per event type: the members that may travel.
    /// An event whose narrowed array is left empty is withheld from the public stream entirely —
    /// see [`PublicProjection::narrowing`].
    narrowed: HashMap<String, (FieldPath, Vec<String>)>,
}

impl PublicProjection {
    /// A projection that publishes no payload field at all.
    #[must_use]
    pub fn nothing() -> Self {
        Self::default()
    }

    /// Declares the payload fields of one event type as public.
    ///
    /// Fields are dotted paths into the payload (`slot.start`), so an identity nested inside an
    /// otherwise-public object can be left behind while its siblings travel.
    #[must_use]
    pub fn publishing(mut self, event_type: impl Into<String>, fields: &[&str]) -> Self {
        self.rules.insert(
            event_type.into(),
            fields
                .iter()
                .map(|field| field.split('.').map(str::to_owned).collect())
                .collect(),
        );
        self
    }

    /// Narrows an allowlisted array field of one event type to the members that are public, and
    /// WITHHOLDS the event from the public stream when none is left.
    ///
    /// For a field whose values name other fields — `listing.updated`'s `changed` lists which terms
    /// of a listing moved, and one of them, the pending floor reset, is private. Publishing the name
    /// would tell every watcher that the seller has a lower price waiting; publishing an event with
    /// an empty list, or a bare envelope, would tell them the same thing by its timing. So a change
    /// of private terms alone is not a public fact at all: the seller's own endpoint still receives
    /// the whole event, the public wire receives nothing.
    #[must_use]
    pub fn narrowing(
        mut self,
        event_type: impl Into<String>,
        field: &str,
        public_members: &[&str],
    ) -> Self {
        self.narrowed.insert(
            event_type.into(),
            (
                field.split('.').map(str::to_owned).collect(),
                public_members
                    .iter()
                    .map(|member| (*member).to_owned())
                    .collect(),
            ),
        );
        self
    }

    /// Whether the public stream must carry nothing at all for this payload: a narrowed array
    /// (see [`PublicProjection::narrowing`]) with no public member left.
    #[must_use]
    pub fn withholds(&self, event_type: &str, data: &Value) -> bool {
        let Some((path, public)) = self.narrowed.get(event_type) else {
            return false;
        };
        !read(data, path)
            .and_then(Value::as_array)
            .is_some_and(|members| members.iter().any(|member| is_member(member, public)))
    }

    /// Whether this event type has been classified at all.
    ///
    /// Distinct from having no public fields: the escrow gate is classified AND publishes nothing,
    /// which is a decision, while an unclassified type is an omission that `redact` warns about.
    /// A test that could not tell those apart would read the deliberate silence as the accident.
    #[must_use]
    pub fn classifies(&self, event_type: &str) -> bool {
        self.rules.contains_key(event_type)
    }

    /// The public field paths declared for one event type; empty for an unclassified one.
    #[must_use]
    pub fn public_fields(&self, event_type: &str) -> &[Vec<String>] {
        self.rules.get(event_type).map_or(&[], Vec::as_slice)
    }

    /// The table Ever Now ships with.
    ///
    /// Every entry is a fact a stranger watching a public page is entitled to: what sold, for how
    /// much, when, and what it now costs to bid. Notice what is absent from the two auction events
    /// — `buyer` and `displaced.bidder`. Those are the account ULIDs D74 §2.14 forbids on a public
    /// topic; they stay in the outbox row, where the notification plugin still reads them.
    #[must_use]
    pub fn ever_now_defaults() -> Self {
        Self::nothing()
            // A sale: the market fact a seller's watchers came for, minus the person who bought it.
            //
            // Version 2 (spec 033) added a great deal beside it — the slot id, the price breakdown,
            // the workspace, the buyer's handle, the operator link — and three of those are public
            // by nature (FR-021): how the sale was made, what kind of seller made it (the badge
            // every board row already shows) and the start the page already renders. Nothing else
            // new travels: `slot_id` joins to the buyer the way the escrow events' ids do, and
            // `ever_ops_link` names a deployment and its internal ids.
            .publishing(
                "time.slot_won",
                &[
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
            )
            // THE BLOCK'S OWN LIFECYCLE PUBLISHES NOTHING. Each names the buyer's account beside
            // the slot, and a block starting, ending or being called off is two parties'
            // business, not the market's. These went out as bare envelopes already, unclassified;
            // classifying them says the silence is decided (spec 033 FR-021), and
            // `time.slot_started` is born into it.
            .publishing("time.slot_started", &[])
            .publishing("time.slot_ended", &[])
            .publishing("time.slot_cancelled", &[])
            // A new leader. `minimum_next_bid_minor` is server configuration (D72 §2.7) and the
            // page cannot derive it, so dropping it would break bidding rather than merely dim it.
            // `displaced.amount_minor` survives while `displaced.bidder` does not: the amount was
            // already published as this topic's previous leader, the bidder never was.
            .publishing(
                "auction.bid_leading",
                &[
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
            )
            // Classified before it is published: `apps/web/src/live/market.js` already subscribes
            // to this type and reads these fields, so the day the engine emits it the page works.
            // The list is taken from that reader, not guessed.
            .publishing(
                "auction.opened",
                &[
                    "auction",
                    "seller",
                    "minimum_next_bid_minor",
                    "currency",
                    "scheduled_close",
                    "slot.start",
                    "slot.end",
                ],
            )
            .publishing("auction.lapsed", &["auction", "seller"])
            // Classified as it has been travelling — a bare envelope — rather than opened up as a
            // side effect of cataloguing it: what the public wire carries is a decision of its
            // own, and spec 033 widens it only where FR-021 says.
            .publishing("auction.extended", &[])
            // THE ESCROW GATE IS PRIVATE, AND PUBLISHES NOTHING PUBLIC. Two reasons:
            //
            // 1. The slot id is a JOIN KEY to the buyer's account. These events carry a slot ULID,
            //    `GET /v1/slots/{id}` is unauthenticated, and its payload names the buyer — so
            //    allowlisting `slot` here would close the leak on this wire and reopen it one hop
            //    later: subscribe to `seller/{handle}`, read a slot id off a release, fetch it,
            //    read the account ULID. Slot ids are ULIDs and unguessable; the stream would be the
            //    only thing disclosing them.
            // 2. Even without the join, "whoever bought slot X refused to confirm the seller
            //    showed up" is one buyer's private conduct, and the release reason says which.
            //    A named seller's prices are the public board (D34); a named buyer's behaviour is
            //    not (D74 §2.14).
            //
            // Listed explicitly with an empty allowlist rather than left unclassified, because
            // unclassified is the loud path — it warns on every event so a forgotten type gets
            // noticed. This silence is deliberate and says so here.
            .publishing("escrow.released", &[])
            .publishing("escrow.disputed", &[])
            .publishing("escrow.resolved", &[])
            // A revealed feedback pair (D5). Three fields, and the two that are missing are the
            // point.
            //
            // `block` is NOT public. A feedback block id **is** a slot id, `GET /v1/slots/{id}` is
            // unauthenticated and names the buyer, so publishing it would close the leak on this
            // wire and reopen it one hop later — the identical hole the escrow classification above
            // exists to shut. `buyer` is not public for the plainer reason: it is an account ULID.
            //
            // What travels is the seller's public rating total, which is exactly what their profile
            // renders, sent as two integers so the page patches values rather than re-deriving a
            // rounded average from a rounded one. Only a REVEALED pair emits this event at all, so
            // nothing on this stream can be early; and a pair that carries no review weight (D5,
            // D57) emits nothing, because no public number moved and an event saying otherwise
            // would tell a seller's watchers that a sale of theirs had been excluded.
            .publishing(
                "feedback.revealed",
                &["seller", "seller_rating_count", "seller_rating_sum"],
            )
            // THE SETTLEMENT CONTACT EXCHANGE IS PRIVATE, AND PUBLISHES NOTHING. The whole point
            // of the event is that a named seller has been given a named buyer's address (D86);
            // its payload is the buyer's account ULID beside the sale, which is the exact pair
            // D74 §2.14 forbids on a wire that takes no credential. It is listed with an empty
            // allowlist rather than left unclassified so the silence is a decision on the record.
            .publishing("slot.contact_exchange_ready", &[])
            // A RELAY MESSAGE PUBLISHES NOTHING. One party's words to the other are not a public
            // fact, and the event does not even carry them — only the message's id. The empty
            // allowlist keeps the id off the wire too: it is the handle to the thread.
            .publishing("slot.relay_message", &[])
            .money_and_listings()
            // A SELLER'S GAUZY CONNECTION PUBLISHES NOTHING. `gauzy.needs_credentials` names a
            // workspace or account, the seller's own Gauzy URL and when their integration stopped:
            // facts about one seller's books, mailed to its owner, and nobody else's business. Its
            // topic (`gauzy/{connection}`) is not one any page subscribes to, and the empty
            // allowlist keeps it that way if one ever does.
            .publishing("gauzy.needs_credentials", &[])
            // An account's activation is a purchase by a person, on a topic named by their
            // account ULID: nothing of it is public.
            .publishing("account.activated", &[])
            // A board claim is public by construction: `seller` here is the handle in the URL, not
            // an account id, and the board patcher sorts on `total_today_minor`.
            //
            // `amount_minor` and `first_claim` are what the board's two counters ADD: the claim's
            // own amount and whether it put a new seller on the board. They were missing, so
            // "claims today" and "paid for rank today" never moved on a live page. Neither is
            // private — `amount_minor` is the difference between two `total_today_minor`s a
            // watcher already sees, and `first_claim` is a row appearing.
            .publishing(
                "rank.claimed",
                &[
                    "seller",
                    "tag",
                    "locale",
                    "market",
                    "day",
                    "amount_minor",
                    "total_today_minor",
                    "first_claim",
                ],
            )
            // D114's re-read signal. Classified, and publishing nothing: it carries nothing, and
            // must keep carrying nothing — see `ever_now_plugin_host::EARNINGS_SETTLED`.
            .publishing("earnings.settled", &[])
            // Moderation publishes NOTHING publicly, and is classified so that its silence is a
            // decision rather than the deny-by-default path warning on every hold.
            //
            // `moderation.held` names a submission id and a surface, and every one of those joins
            // to a seller's handle or an account through `p_moderation.submission`. Fanning that
            // out on an unauthenticated stream would turn `/rt/sse` into a live feed of whose
            // content the screen refused — the reporter/rationale privacy spec 019 FR-026 rules on,
            // inverted. `moderation.screen_unavailable` is worse: it is a real-time announcement
            // that the platform's content defence is down, to anyone who connects.
            .publishing("moderation.held", &[])
            .publishing("moderation.screen_unavailable", &[])
    }

    /// The money facts and the listing's terms, classified (split out of [`Self::ever_now_defaults`],
    /// which is otherwise one table too long to read).
    #[must_use]
    fn money_and_listings(self) -> Self {
        self
        // THE REFUND LIFECYCLE PUBLISHES NOTHING. `money/{payer}` is a topic whose NAME is an
        // account ULID and `/rt/sse` accepts any topic string, so a stranger who has an
        // account id could otherwise watch one person's refunds arrive. The envelope is all
        // they get.
        //
        // Spec 033 (FR-013, FR-021): a refund of a sold slot is also written on the SELLER'S
        // topic — a public topic name — and names the buyer's account beside the slot. The same
        // empty allowlist covers that copy: what a seller's watchers see is that an envelope
        // went by, never whose money came back.
        .publishing("money.refund_started", &[])
        .publishing("money.refund_settled", &[])
        .publishing("money.refund_failed", &[])
        // A listing's terms changed (spec 033 FR-015, FR-021). The terms are what the public
        // profile already shows, so they travel, with the seller and the names of what moved.
        // The pending floor reset (a price the seller has not yet offered), the version, the
        // source and the workspace do not.
        .publishing(
            "listing.updated",
            &[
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
        )
        // …and of `changed`, only the names of public terms: a change of the pending reset alone
        // is withheld from this wire entirely (spec 033). How it is sold and the hourly price are
        // on the public profile as well (spec 037), and without their names here a change of the
        // price alone would never reach a page that shows it (spec 050 FR-007).
        .narrowing(
            "listing.updated",
            "changed",
            &[
                "block_nanos",
                "floor_minor",
                "currency",
                "lead_offset_nanos",
                "escrow",
                "paused",
                "start_rule",
                "mode",
                "list_price_minor",
            ],
        )
        // A payout to the seller of record (spec 033 FR-016): an account, its money and its
        // workspace — nothing of it is public.
        .publishing("payout.paid", &[])
        // A usage report (spec 039 FR-024a): what one buyer's hours went to, which is the seller's
        // and that buyer's business alone.
        .publishing("usage.accepted", &[])
        // A trial application (spec 033 FR-017, emitted by spec 040): an applicant's work
        // e-mail, company and answers, given to ONE seller. Classified before it is written,
        // and silent.
        .publishing("trial.applied", &[])
        .publishing("trial.approved", &[])
        .publishing("trial.declined", &[])
        .publishing("trial.expired", &[])
    }

    /// Whether this event type has been classified.
    #[must_use]
    pub fn knows(&self, event_type: &str) -> bool {
        self.rules.contains_key(event_type)
    }

    /// How many event types this projection classifies.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rules.len()
    }

    /// Whether this projection classifies nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// The public view of one payload: the allowlisted fields, and nothing else.
    ///
    /// An unclassified event type yields an empty object — never the payload it was given.
    #[must_use]
    pub fn project(&self, event_type: &str, data: &Value) -> Value {
        let mut public = Map::new();
        if let Some(paths) = self.rules.get(event_type) {
            for path in paths {
                if let Some(value) = read(data, path) {
                    let value = match self.narrowed.get(event_type) {
                        Some((narrowed, members)) if narrowed == path => narrow(value, members),
                        _ => value.clone(),
                    };
                    graft(&mut public, path, value);
                }
            }
        }
        Value::Object(public)
    }

    /// Rewrites a committed event into what a public subscriber may receive.
    ///
    /// The envelope — `id`, `seq`, `topic`, `type`, `ts` — is untouched: it carries no payload and
    /// a consumer needs all of it to dedupe and to resume. Only `data` is projected.
    #[must_use]
    pub fn redact(&self, mut event: Event) -> PublicEvent {
        if !self.knows(&event.event_type) {
            // Said out loud rather than dropped quietly: this is the deny-by-default path doing
            // its job, and the only thing that turns "the page stopped updating" into a one-line
            // diagnosis is the type name appearing here.
            warn!(
                event_type = %event.event_type,
                topic = %event.topic,
                "unclassified event type published with an empty payload (D74 §2.14)"
            );
        }
        event.data = self.project(&event.event_type, &event.data);
        PublicEvent(event)
    }
}

/// An event that has been through a [`PublicProjection`], and the only thing the hub accepts.
///
/// The field is private to this module, and no constructor is exported. So there is exactly one
/// way to obtain a `PublicEvent` anywhere in the workspace — call [`PublicProjection::redact`] —
/// and `Hub::publish` taking one is what makes "the hub never holds an identity" a fact about the
/// types rather than a promise about everyone's future diligence.
///
/// It exists because a comment cannot hold that promise. With the dispatcher the only publisher
/// by convention, a second publisher — a test helper, an admin tool, a replay tool — would be
/// accepted by the compiler, contradict the comment silently, and put account ULIDs back on an
/// endpoint that takes no credential. The type makes the sentence true instead of softening it.
#[derive(Debug, Clone)]
pub struct PublicEvent(Event);

impl PublicEvent {
    /// The projected event.
    #[must_use]
    pub fn event(&self) -> &Event {
        &self.0
    }

    /// Unwraps the projected event.
    #[must_use]
    pub fn into_event(self) -> Event {
        self.0
    }

    /// Wraps an event without projecting it — **tests within this crate only**.
    ///
    /// Deliberately `cfg(test)` and not a feature: a feature can be switched on by a dependent, and
    /// the whole value of this type is that no dependent can mint one. Integration tests outside
    /// the crate build a `PublicProjection` and go through `redact`, which is what production does
    /// and therefore what a test asserting on stream content should exercise anyway.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn unprojected_for_test(event: Event) -> Self {
        Self(event)
    }
}

/// An array's public members, in order; anything that is not an array narrows to an empty one.
fn narrow(value: &Value, public: &[String]) -> Value {
    Value::Array(
        value
            .as_array()
            .map(|members| {
                members
                    .iter()
                    .filter(|member| is_member(member, public))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default(),
    )
}

fn is_member(member: &Value, public: &[String]) -> bool {
    member
        .as_str()
        .is_some_and(|name| public.iter().any(|allowed| allowed == name))
}

/// Follows a path into a payload.
///
/// A JSON `null` reads as absent. `displaced` is null on the first bid of a round, and grafting it
/// would publish a key whose entire content is the absence of content.
fn read<'a>(data: &'a Value, path: &[String]) -> Option<&'a Value> {
    let mut cursor = data;
    for key in path {
        cursor = cursor.get(key)?;
    }
    (!cursor.is_null()).then_some(cursor)
}

/// Writes one value into the projected payload at its path, creating the objects above it.
fn graft(public: &mut Map<String, Value>, path: &[String], value: Value) {
    let Some((leaf, parents)) = path.split_last() else {
        return;
    };
    let mut cursor = public;
    for key in parents {
        let entry = cursor
            .entry(key.clone())
            .or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(map) = entry else {
            // A path already grafted as a leaf cannot also be a parent. Only a table that names
            // both `a` and `a.b` reaches this, and dropping the child is the fail-closed half.
            return;
        };
        cursor = map;
    }
    cursor.insert(leaf.clone(), value);
}

#[cfg(test)]
mod tests {
    use ever_now_core::Event;
    use serde_json::json;
    use time::macros::datetime;
    use ulid::Ulid;

    use super::PublicProjection;

    fn slot_won() -> Event {
        Event::new(
            Ulid::new(),
            1,
            "seller/maria",
            "time.slot_won",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({
                "seller": "maria",
                "buyer": "01M1AKS5P05AQT31GFFXQA9SCS",
                "amount_minor": 9_500,
                "currency": "USD",
                "escrow": false,
                "slot": { "start": "2026-08-29T13:00:00Z", "end": "2026-08-29T13:30:00Z" },
            }),
        )
    }

    /// The disclosure this whole module exists for.
    #[test]
    fn the_buyers_account_id_does_not_survive_projection() {
        let public = PublicProjection::ever_now_defaults()
            .redact(slot_won())
            .into_event();

        assert!(
            public.data.get("buyer").is_none(),
            "the buyer's account id must not reach a public subscriber: {}",
            public.data
        );
    }

    /// **The control.** An empty payload would satisfy the assertion above perfectly, so the facts
    /// a watcher came for are asserted present in the same breath.
    #[test]
    fn the_public_facts_all_survive_projection() {
        let public = PublicProjection::ever_now_defaults()
            .redact(slot_won())
            .into_event();

        assert_eq!(public.data["seller"], "maria");
        assert_eq!(public.data["amount_minor"], 9_500);
        assert_eq!(public.data["currency"], "USD");
        assert_eq!(public.data["escrow"], false);
        assert_eq!(public.data["slot"]["start"], "2026-08-29T13:00:00Z");
        assert_eq!(public.data["slot"]["end"], "2026-08-29T13:30:00Z");
    }

    /// The envelope is how a consumer dedupes and resumes; redaction is about the payload only.
    #[test]
    fn the_envelope_is_untouched() {
        let original = slot_won();
        let public = PublicProjection::ever_now_defaults()
            .redact(original.clone())
            .into_event();

        assert_eq!(public.id, original.id);
        assert_eq!(public.seq, original.seq);
        assert_eq!(public.topic, original.topic);
        assert_eq!(public.event_type, original.event_type);
        assert_eq!(public.ts, original.ts);
    }

    /// The harder half: an identity nested inside an object whose siblings are public.
    #[test]
    fn an_identity_nested_in_a_public_object_is_left_behind() {
        let event = Event::new(
            Ulid::new(),
            2,
            "seller/maria",
            "auction.bid_leading",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({
                "auction": "01M1AKS5PW5AS4W29BX1MAAK41",
                "seller": "maria",
                "amount_minor": 1_100,
                "minimum_next_bid_minor": 1_200,
                "currency": "USD",
                "scheduled_close": "2026-08-29T13:00:00Z",
                "slot": { "start": "2026-08-29T13:00:00Z", "end": "2026-08-29T13:30:00Z" },
                // The full payload the engine publishes, `charged_minor` and `movement_key`
                // included. A fixture carrying only `bidder` and `amount_minor` would prove
                // nothing about the two fields the outbid mail reads — a test cannot assert the
                // absence of a key its own input never had.
                "displaced": {
                    "bidder": "01M1AKS5RM8VFZ7NBVEDV7W60K",
                    "amount_minor": 1_000,
                    "charged_minor": 1_050,
                    "movement_key": "money.hold_released|auction:01M1AKS5RM8VFZ7NBVEDV7W60K",
                },
            }),
        );

        let public = PublicProjection::ever_now_defaults()
            .redact(event)
            .into_event();

        assert!(
            public.data["displaced"].get("bidder").is_none(),
            "the displaced bidder's account id must not reach a public subscriber: {}",
            public.data
        );
        // What ONE named person paid is not a public fact. The published leader amount is the
        // bid; the charge is the bid plus that buyer's fee, and it is theirs.
        assert!(
            public.data["displaced"].get("charged_minor").is_none(),
            "what the displaced bidder was charged must not reach a public subscriber: {}",
            public.data
        );
        // The movement key is worse than an identifier: it is the handle to a `ever_now_rail_call`
        // row, and `seller/{handle}` is a topic anybody may subscribe to with no credential.
        assert!(
            public.data["displaced"].get("movement_key").is_none(),
            "the movement key must not reach a public subscriber: {}",
            public.data
        );
        assert_eq!(
            public.data["displaced"]["amount_minor"], 1_000,
            "the amount it displaced was already this topic's published leader"
        );
        assert_eq!(
            public.data["minimum_next_bid_minor"], 1_200,
            "server configuration the page cannot derive (D72 §2.7)"
        );
    }

    /// `displaced` is null on the first bid of a round. A key whose only content is `null` is
    /// noise on the wire; absence says the same thing.
    #[test]
    fn a_null_parent_yields_no_key_at_all() {
        let event = Event::new(
            Ulid::new(),
            3,
            "seller/maria",
            "auction.bid_leading",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({ "seller": "maria", "amount_minor": 1_000, "displaced": null }),
        );

        let public = PublicProjection::ever_now_defaults()
            .redact(event)
            .into_event();

        assert!(public.data.get("displaced").is_none(), "{}", public.data);
        assert_eq!(
            public.data["amount_minor"], 1_000,
            "the round still reports"
        );
    }

    /// **The reason this is an allowlist.** A field added to a classified event tomorrow does not
    /// reach the wire until somebody names it — which is the whole defence against the next
    /// identity field nobody remembers to redact.
    #[test]
    fn a_field_nobody_classified_does_not_reach_the_wire() {
        let mut event = slot_won();
        event.data["referrer_account"] = json!("01M1AKS5RM8VFZ7NBVEDV7W60K");
        event.data["buyer_email"] = json!("someone@example.test");

        let public = PublicProjection::ever_now_defaults()
            .redact(event)
            .into_event();

        assert!(
            public.data.get("referrer_account").is_none(),
            "{}",
            public.data
        );
        assert!(public.data.get("buyer_email").is_none(), "{}", public.data);
        assert_eq!(
            public.data["seller"], "maria",
            "and the classified fields still travel"
        );
    }

    /// The fail-closed direction, stated as its own test: a type nobody classified is published as
    /// an envelope with no payload, never as the payload it arrived with.
    #[test]
    fn an_unclassified_event_type_projects_to_nothing() {
        let event = Event::new(
            Ulid::new(),
            4,
            "seller/maria",
            "some.future.event",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({ "whoever": "01M1AKS5RM8VFZ7NBVEDV7W60K", "amount_minor": 1_000 }),
        );

        let public = PublicProjection::ever_now_defaults()
            .redact(event)
            .into_event();

        assert_eq!(
            public.data,
            json!({}),
            "an unclassified type must not publish its raw payload"
        );
    }

    /// An unconfigured projection publishes envelopes and nothing else — the safe direction for a
    /// deployment that has classified nothing, and the control for the table actually mattering.
    #[test]
    fn an_empty_projection_publishes_no_payload() {
        let public = PublicProjection::nothing().redact(slot_won()).into_event();

        assert_eq!(public.data, json!({}));
        assert!(PublicProjection::nothing().is_empty());
        assert!(
            !PublicProjection::ever_now_defaults().is_empty(),
            "the defaults must actually classify something"
        );
    }

    /// Every event type the plugins publish today is classified, so none of them is silently
    /// travelling as a bare envelope.
    ///
    /// **This list is hand-written and this crate cannot fix that.** `ever-now-realtime` sits below
    /// the plugins in the tier order, so it cannot import their event-type constants to derive the
    /// list — the version that CAN is in `crates/integration-tests`, where a renamed constant
    /// becomes a compile error. A brand-new type still slips past both, which is what the
    /// deny-by-default warning in `redact` is for: it is the only guard that needs nobody to
    /// remember anything.
    #[test]
    fn every_shipped_event_type_is_classified() {
        let projection = PublicProjection::ever_now_defaults();
        for event_type in [
            "time.slot_won",
            "auction.bid_leading",
            "auction.opened",
            "auction.lapsed",
            "escrow.released",
            "escrow.disputed",
            "escrow.resolved",
            "slot.contact_exchange_ready",
            "slot.relay_message",
            "money.refund_started",
            "money.refund_settled",
            "money.refund_failed",
            "rank.claimed",
            "earnings.settled",
            // A revealed feedback pair (D5). Classified, and carrying only the seller's public
            // rating totals — never the block id, which IS a slot id, and never the buyer.
            "feedback.revealed",
            // Classified, and publishing nothing — the moderation events name a submission that
            // joins to an account, and `screen_unavailable` would announce to the whole internet
            // that the content defence is down.
            "moderation.held",
            "moderation.screen_unavailable",
            // Spec 033: the block's start (new), end and cancellation, the extension and the
            // activation — all of which travelled as bare envelopes, now silent by decision.
            "time.slot_started",
            "time.slot_ended",
            "time.slot_cancelled",
            "auction.extended",
            "account.activated",
            // Spec 033 phase B: the listing's terms, the payout, and the trial events (classified
            // ahead of their emitter).
            "listing.updated",
            "payout.paid",
            "usage.accepted",
            "trial.applied",
            "trial.approved",
            "trial.declined",
            "trial.expired",
            // A seller's Gauzy connection (spec 041): classified, and publishing nothing.
            "gauzy.needs_credentials",
        ] {
            assert!(
                projection.knows(event_type),
                "{event_type} would publish an empty payload"
            );
        }
        // 30: the ten base types, the three refund-lifecycle types, the contact exchange, the
        // relay message, D5's revealed feedback pair, D114's `earnings.settled`, spec 033's five
        // silent lifecycle types, spec 041's `gauzy.needs_credentials`, and spec 033 phase B's
        // `listing.updated`, `payout.paid` and the four trial types, and spec 039's
        // `usage.accepted`. The number is asserted
        // rather than derived so that adding a type without classifying it here is a failing test
        // rather than a silent public field — and it must stay an EQUALITY. A `>=` would keep
        // passing while the very thing it guards went unclassified.
        assert_eq!(projection.len(), 30, "the table above is the whole table");

        // The moderation pair is classified AND silent, which is a different thing from being
        // unclassified. Without this the assertions above would pass just as happily if somebody
        // published the submission id.
        for event_type in ["moderation.held", "moderation.screen_unavailable"] {
            assert!(
                projection.public_fields(event_type).is_empty(),
                "{event_type} must publish no field: its submission id joins to an account"
            );
        }
        // The control: a type that IS public still declares fields, so "empty" above is a fact
        // about moderation rather than about an accessor that returns nothing for everybody.
        assert!(!projection.public_fields("time.slot_won").is_empty());
    }

    /// Projection is idempotent: an already-public payload passes through unchanged. A redacted
    /// event handed back in — a replay, a re-delivery — must not erode further.
    #[test]
    fn projecting_twice_changes_nothing() {
        let projection = PublicProjection::ever_now_defaults();
        let once = projection.redact(slot_won()).into_event();
        let twice = projection.redact(once.clone()).into_event();

        assert_eq!(twice.data, once.data);
    }
}
