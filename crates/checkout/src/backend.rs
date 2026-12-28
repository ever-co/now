// SPDX-License-Identifier: Apache-2.0
//! The seam between the checkout paths and a rail's persistence.
//!
//! [`ever_now_payments_api::CheckoutRail`] is the network half: prepare, inspect, void, verify.
//! This trait is the storage half: which rail object an Ever Now account maps to, which delivery has
//! already been processed, which hosted page belongs to which checkout. The contract crate
//! cannot carry it (it sits below the database tier), so it lives here — rail-neutral in its
//! vocabulary, with one implementation per rail that owns a schema.
//!
//! Every method takes the caller's connection, so a mapping is written in the same transaction
//! as the booking that needed it.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use ever_now_core::{PlatformEntity, Result};
use ever_now_payments_api::{
    CheckoutRail, Notification, NotificationAudience, PayeeStanding, RailRef,
};
use ever_now_plugin_payments_fake::FakeRail;
use sqlx::PgConnection;
use time::OffsetDateTime;

/// What recording a delivery decided — the rail-neutral twin of the plugin's own answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeliveryClaim {
    /// This caller holds the delivery and should process it.
    Proceed,
    /// Already processed: answer as a replay, do nothing.
    Replayed {
        /// The outcome recorded then.
        outcome: String,
    },
    /// Another handler holds it right now: ask the rail to try later.
    InFlight,
}

/// A payer as the checkout knows them: an account, or an address that has none yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PayerIdentity<'a> {
    /// A signed-in buyer, or one the notification just minted.
    Account(&'a str),
    /// A signed-out buyer, known only by the address they typed (normalised).
    Pending(&'a str),
}

/// The instrument a payment was made with, as the storage half needs to remember it.
///
/// Two fields, because they answer different questions and a wash-trade check needs the second
/// one. `reference` is the rail's id for the SAVED instrument, which is per-payer: the same
/// physical card saved by two accounts is two references, so a linkage rule keyed on it reads one
/// party as two strangers. `identity` is the rail's own derived identity for the CARD behind it —
/// the same string across payers, and never the provider's identifier itself (FR-043) — which is what D10 means by "board credit only from distinct payment
/// fingerprints" and what spec 019 FR-040 means by "shared payment instrument".
///
/// `identity` is `None` when the rail did not say or cannot: an unexpanded charge, a method that
/// is not a card, a rail with no such notion. That means UNKNOWN and **never "distinct"** — a rule
/// that reads an absent identity as evidence of distinctness grants board credit for missing data,
/// which is the silent pass the whole defence exists to prevent.
#[derive(Debug, Clone, Copy)]
pub struct PayerInstrument<'a> {
    /// The rail's reference for the saved instrument — per-payer.
    pub reference: &'a RailRef,
    /// The rail's own identity for the card behind it — the same across payers, where it has one.
    ///
    /// A rail-side derivation, never the provider's identifier as the provider states it: FR-043
    /// forbids storing a reusable provider identifier, so a rail that has one digests it before
    /// this point. Equality is all this carries and all a linkage rule needs.
    pub identity: Option<&'a str>,
}

/// A payee's receiving position and standing, as last recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PayeeRecord {
    /// The position on the rail.
    pub position: RailRef,
    /// Whether the rail would pay out to it.
    pub can_receive: bool,
    /// Whether the payee finished onboarding.
    pub onboarding_complete: bool,
    /// Why payouts are blocked, if they are.
    pub blocked_reason: Option<String>,
    /// What the rail still wants.
    pub outstanding: Vec<String>,
    /// When the rail last said so.
    pub last_read_at: Option<OffsetDateTime>,
}

/// On what footing a workspace may route payouts to a payee (spec 034 FR-026).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrantKind {
    /// The workspace's own payee, onboarded by its owner (FR-027).
    Own,
    /// A payee staff registered as seller of record, attached by the owner (spec 034 FR-028).
    SellerOfRecord,
}

impl GrantKind {
    /// The stored and wire spelling.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::SellerOfRecord => "seller_of_record",
        }
    }

    /// Parses a stored spelling; `None` for anything else.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        [Self::Own, Self::SellerOfRecord]
            .into_iter()
            .find(|kind| kind.token() == token)
    }
}

/// A payee a workspace may route payouts to, with its standing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantedPayee {
    /// The payee's position and standing — one KYC record for every account routed to it.
    pub record: PayeeRecord,
    /// Own or seller of record.
    pub kind: GrantKind,
    /// The seller-of-record label, when it is one.
    pub label: Option<String>,
    /// The account that onboarded it and holds its KYC record.
    pub holder_account_id: String,
    /// When the workspace was granted it.
    pub granted_at: OffsetDateTime,
    /// How many of the workspace's accounts are routed to it.
    pub routed_accounts: i64,
}

/// A payee staff registered as attachable by any workspace under its entity (FR-028).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredPayee {
    /// The payee's position and standing.
    pub record: PayeeRecord,
    /// The name a workspace owner chooses it by.
    pub label: String,
    /// When staff registered it.
    pub registered_at: OffsetDateTime,
}

/// What routing an account's payouts decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteOutcome {
    /// Routed there now; `changed` is false when it already was.
    Routed {
        /// Whether the route moved.
        changed: bool,
    },
    /// The workspace holds no live grant of that payee (FR-033).
    NotAttached,
}

/// What revoking a workspace's grant of a payee decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevokeOutcome {
    /// Revoked.
    Revoked,
    /// The workspace held no live grant of it.
    NotGranted,
    /// Refused while this many of the workspace's accounts are routed to it (FR-033).
    InUse {
        /// The accounts still routed there.
        accounts: i64,
    },
}

/// The opaque id a payee is named by above the rail: the workspace API and the console never see
/// the rail's own identifier for a receiving position.
///
/// A digest of the entity and the position, so it is stable across workspaces (one
/// seller-of-record payee attached by many has one id) and needs no column of its own.
#[must_use]
pub fn payee_id(entity: &PlatformEntity, position: &RailRef) -> String {
    use sha2::{Digest as _, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(entity.as_str().as_bytes());
    hasher.update([0]);
    hasher.update(position.id.as_bytes());
    let digest = hasher.finalize();
    let mut id = String::with_capacity(6 + 24);
    id.push_str("payee_");
    for byte in &digest[..12] {
        use core::fmt::Write as _;
        let _ = write!(id, "{byte:02x}");
    }
    id
}

/// The storage half of a rail with a checkout surface.
#[async_trait]
pub trait CheckoutBackend: Send + Sync + 'static {
    /// The rail's network half.
    fn rail(&self) -> Arc<dyn CheckoutRail>;

    /// The rail's payer object for this person, if one is already on file.
    async fn payer_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
    ) -> Result<Option<RailRef>>;

    /// Remembers the rail's payer object for this person. For an account, the instrument and the
    /// mandate captured with it are recorded when given.
    ///
    /// The instrument carries the card's own identity alongside its reference — see
    /// [`PayerInstrument`] for why the reference alone cannot stand in for it.
    async fn remember_payer(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
        position: &RailRef,
        instrument: Option<PayerInstrument<'_>>,
        mandate_accepted_at: Option<OffsetDateTime>,
    ) -> Result<()>;

    /// Which `(seller, buyer)` pairs the rail's records say are the SAME PARTY — FR-040's linkage.
    ///
    /// # What this is allowed to decide, and on what
    ///
    /// Spec 019 FR-040 limits linkage to three grounds: a shared payment instrument, a verified
    /// identity, or accountable operator evidence. IP, domain and device may be observations but
    /// *"cannot alone create the D57 exclusion"* — so this answers from what the rail actually
    /// knows about instruments, and a rail that knows nothing answers nothing.
    ///
    /// The consequence is FR-041's: a sale from a linked buyer preserves every money, fee and
    /// fulfilment fact and earns ZERO board credit. It is a seller paying themselves through a
    /// second account, and the board is the one thing they must not be able to buy that way.
    ///
    /// # Why the seller is named by HANDLE
    ///
    /// Because that is what a board row has. The mapping from handle to whatever the rail keys its
    /// records on is the rail's own business — it owns a schema and this trait is the door to it —
    /// and pushing a lookup up into the composition would put a second, guessable copy of that
    /// mapping in a crate with no right to it.
    ///
    /// # Why a whole page at once
    ///
    /// A board renders twenty-five rows. Asking per seller would be twenty-five extra reads on the
    /// most-visited page in the product, for a question whose answer is one join — and a rule that
    /// makes the home page slower every time it is enforced is a rule somebody will eventually
    /// propose enforcing less often.
    ///
    /// # Errors
    /// Storage failure. Not "nobody is linked": a rail that could not answer must say so, because a
    /// caller that treats an error as an empty set grants board credit whenever the database
    /// hiccups — which is precisely the direction this rule must never fail in.
    async fn linked_parties(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        sellers: &[String],
        buyers: &[String],
    ) -> Result<HashSet<(String, String)>>;

    /// Whether this deployment can decide linkage AT ALL.
    ///
    /// `false` means [`Self::linked_parties`] will answer "nobody" for every question, not because
    /// nobody is linked but because nothing was ever recorded to compare — a rail with no
    /// instrument identity configured, or none at all.
    ///
    /// It exists because those two states are indistinguishable downstream and mean opposite
    /// things. A board that quietly credits every sale because the linkage input is empty looks
    /// exactly like a board where every seller is honest, and the difference is only visible from
    /// here.
    fn linkage_ready(&self) -> bool;

    /// The payee mapping for an account.
    async fn payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<PayeeRecord>>;

    /// Remembers a freshly created receiving position for an account. First one wins.
    async fn remember_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        position: &RailRef,
    ) -> Result<()>;

    /// Stores what the rail last said about a position.
    async fn update_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        standing: &PayeeStanding,
        now: OffsetDateTime,
    ) -> Result<()>;

    /// The account behind a receiving position.
    async fn account_for_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<Option<String>>;

    /// Where an account's payouts go: its route when its workspace set one, else its own payee
    /// (spec 034 FR-029). `None` when it has neither.
    async fn payout_position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>>;

    /// Registers the payee `holder_account_id` onboarded as a seller-of-record payee (FR-028).
    /// `None` when the holder has no payee under the entity.
    async fn register_seller_of_record(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        holder_account_id: &str,
        label: &str,
        registered_by: &str,
        now: OffsetDateTime,
    ) -> Result<Option<RailRef>>;

    /// Every seller-of-record payee registered under `entity`.
    async fn sellers_of_record(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
    ) -> Result<Vec<RegisteredPayee>>;

    /// Grants a workspace the right to route payouts to a payee. Idempotent.
    #[expect(
        clippy::too_many_arguments,
        reason = "one grant row: who, what, to whom, on what footing, by whom, when"
    )]
    async fn grant_payee(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        kind: GrantKind,
        granted_by: &str,
        now: OffsetDateTime,
    ) -> Result<()>;

    /// Revokes a workspace's grant of a payee, refused while any of its accounts is routed there.
    async fn revoke_payee_grant(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        revoked_by: &str,
        now: OffsetDateTime,
    ) -> Result<RevokeOutcome>;

    /// The payees a workspace holds live grants of.
    async fn workspace_payees(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        workspace_id: &str,
    ) -> Result<Vec<GrantedPayee>>;

    /// Routes an account's payouts to a payee its workspace holds a grant of (FR-032, FR-033).
    #[expect(
        clippy::too_many_arguments,
        reason = "one route row: which account, of which workspace, to where, by whom, when"
    )]
    async fn route_account(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        workspace_id: &str,
        position: &RailRef,
        set_by: &str,
        now: OffsetDateTime,
    ) -> Result<RouteOutcome>;

    /// The payee an account's payouts are routed to, if a route is set.
    async fn account_route(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>>;

    /// Records a delivery and claims it (the handler's first transaction).
    async fn claim_delivery(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        audience: NotificationAudience,
        notification: &Notification,
        payload_digest: &str,
        now: OffsetDateTime,
    ) -> Result<DeliveryClaim>;

    /// Marks a delivery processed with its outcome.
    async fn finish_delivery(
        &self,
        conn: &mut PgConnection,
        event_id: &str,
        outcome: &str,
        now: OffsetDateTime,
    ) -> Result<()>;

    /// Releases a delivery's claim without processing it.
    async fn release_delivery(
        &self,
        conn: &mut PgConnection,
        event_id: &str,
        note: &str,
    ) -> Result<()>;

    /// Records which checkout a hosted page belongs to.
    async fn record_hosted(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
        checkout_id: &str,
    ) -> Result<()>;

    /// The checkout a hosted page belongs to.
    async fn hosted_checkout(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
    ) -> Result<Option<String>>;

    /// Records the payment a hosted page produced.
    async fn hosted_completed(
        &self,
        conn: &mut PgConnection,
        session: &RailRef,
        payment: &RailRef,
        now: OffsetDateTime,
    ) -> Result<()>;

    /// The checkouts whose hosted pages belong to this payer, newest first.
    ///
    /// For a rail whose "the payer saved a method" delivery names the payer and not the page
    /// (Ever Pay): the delivery reads these checkouts back instead of matching none. A rail whose
    /// deliveries name the page or the payment needs none, hence the empty default.
    async fn payer_checkouts(
        &self,
        _conn: &mut PgConnection,
        _payer: &RailRef,
    ) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    /// The buyer pressed Pay on a checkout that a card they saved before pays (no page of its
    /// own): records that from now on it is a commitment, the way a completed page is. `false`
    /// when `payment` is no such checkout — every rail without saved-card checkouts, hence the
    /// default.
    async fn confirm_saved_method(
        &self,
        _conn: &mut PgConnection,
        _payment: &RailRef,
        _now: OffsetDateTime,
    ) -> Result<bool> {
        Ok(false)
    }
}

/// What the WORKER asks a rail's persistence for: the instrument to charge a payer with, and the
/// position to pay a payee at. Resolved in the dispatcher's first transaction, handed to the rail
/// opaque (`PayerRef.instrument`, `PayeeRef.position`).
#[async_trait]
pub trait RailDirectory: Send + Sync + 'static {
    /// The saved instrument an account may be charged with off-session, if it has one with a
    /// mandate (D93).
    async fn instrument(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>>;

    /// The receiving position of a seller, named by HANDLE (the ledger's `seller:{handle}`).
    async fn position(
        &self,
        conn: &mut PgConnection,
        entity: &PlatformEntity,
        handle: &str,
    ) -> Result<Option<RailRef>>;
}

/// The directory of a rail that keeps nothing: the fake ignores instruments and positions.
#[derive(Debug, Default)]
pub struct NoDirectory;

#[async_trait]
impl RailDirectory for NoDirectory {
    async fn instrument(
        &self,
        _conn: &mut PgConnection,
        _entity: &PlatformEntity,
        _account_id: &str,
    ) -> Result<Option<RailRef>> {
        Ok(None)
    }

    async fn position(
        &self,
        _conn: &mut PgConnection,
        _entity: &PlatformEntity,
        _handle: &str,
    ) -> Result<Option<RailRef>> {
        Ok(None)
    }
}

/// In-memory persistence over the fake rail — enough for every handler to be exercised against
/// Postgres with no network, and for the self-host demo.
///
/// Process-local like the fake rail itself: a deployment on the fake runs exactly one process
/// per role, and the API's checkout backend is its own instance. The delivery guard, the payer
/// and payee maps and the hosted-page map live here rather than in a table because the fake's
/// payments do too.
#[derive(Debug)]
pub struct FakeBackend {
    rail: Arc<FakeRail>,
    state: Mutex<FakeState>,
}

#[derive(Debug, Default)]
struct FakeState {
    /// Delivery id → (processed outcome, or `None` while claimed).
    deliveries: HashMap<String, Option<String>>,
    payers: HashMap<String, RailRef>,
    /// Payer key → the instrument last remembered for them, and the card behind it.
    instruments: HashMap<String, (String, Option<String>)>,
    /// `entity:seller` → the buyers a test has declared to be that seller.
    links: HashMap<String, std::collections::HashSet<String>>,
    /// Set when a test declares this deployment records no card identity AT ALL — FR-040's
    /// unconfigured rail, which is a different statement from "these buyers are strangers".
    ///
    /// Defaults to `false`, so the fake is ready unless a test says otherwise. See
    /// [`FakeBackend::record_no_card_identity`] for why the default cannot be the other way round.
    no_card_identity: bool,
    payees: HashMap<String, PayeeRecord>,
    /// `entity:position` → the seller-of-record label and when it was registered.
    sellers_of_record: HashMap<String, (String, OffsetDateTime)>,
    /// Every grant ever made, revoked ones included — the Stripe table's shape.
    grants: Vec<FakeGrant>,
    /// `entity:account` → the position its payouts are routed to.
    routes: HashMap<String, RailRef>,
    /// Account id → its workspace, as routes need to count a workspace's routed accounts.
    route_workspaces: HashMap<String, String>,
    hosted: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct FakeGrant {
    entity: String,
    position: RailRef,
    workspace_id: String,
    kind: GrantKind,
    granted_at: OffsetDateTime,
    revoked: bool,
}

impl FakeBackend {
    /// Wraps a fake rail.
    #[must_use]
    pub fn new(rail: Arc<FakeRail>) -> Self {
        Self {
            rail,
            state: Mutex::new(FakeState::default()),
        }
    }

    /// The fake rail itself, for tests that drive its settlement hooks.
    #[must_use]
    pub fn fake(&self) -> Arc<FakeRail> {
        Arc::clone(&self.rail)
    }

    /// The instrument last remembered for a payer, as `(reference, card identity)`.
    ///
    /// Exists so a test can assert the card identity SURVIVED the journey from the rail's answer
    /// to the storage half. The value is carried by hand through three crates, and a field that
    /// is threaded but never read is indistinguishable from one that is dropped.
    #[must_use]
    pub fn instrument_of(
        &self,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
    ) -> Option<(String, Option<String>)> {
        self.lock()
            .instruments
            .get(&Self::payer_key(entity, payer))
            .cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Declares that `buyers` are the SAME PARTY as `seller` — FR-040's linkage, as a test states it.
    ///
    /// There is deliberately no inference here. A fake that derived linkage from, say, a shared
    /// e-mail prefix would make every linkage test pass against a rule that reads something else,
    /// and a fake that derived none would make every one of them pass vacuously. A test says who is
    /// who, and the rule is then asked what it does about it.
    pub fn link(&self, entity: &PlatformEntity, seller_handle: &str, buyers: &[&str]) {
        let key = Self::link_key(entity, seller_handle);
        self.lock()
            .links
            .entry(key)
            .or_default()
            .extend(buyers.iter().map(|buyer| (*buyer).to_owned()));
    }

    /// Declares that this deployment records no card identity at all — the unconfigured rail.
    ///
    /// The opposite statement to [`FakeBackend::link`], and it has to be said out loud for the same
    /// reason that one does. A fake that answered "not ready" whenever no link had been declared
    /// would make every linkage test pass vacuously; a fake with no way to say it at all leaves the
    /// degraded path — the one where a rule cannot run — reachable in production and unreachable in
    /// tests. That gap is how the boards came to publish a withheld earnings figure computed from a
    /// map that was never read.
    pub fn record_no_card_identity(&self) {
        self.lock().no_card_identity = true;
    }

    fn link_key(entity: &PlatformEntity, seller_handle: &str) -> String {
        format!("{entity}:{seller_handle}")
    }

    /// How many of `workspace_id`'s accounts are routed to `position`.
    fn routed_to(
        state: &FakeState,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
    ) -> i64 {
        let prefix = format!("{entity}:");
        let count = state
            .routes
            .iter()
            .filter(|(key, routed)| {
                *routed == position
                    && key.strip_prefix(&prefix).is_some_and(|account| {
                        state.route_workspaces.get(account).map(String::as_str)
                            == Some(workspace_id)
                    })
            })
            .count();
        i64::try_from(count).unwrap_or(i64::MAX)
    }

    fn payer_key(entity: &PlatformEntity, payer: PayerIdentity<'_>) -> String {
        match payer {
            PayerIdentity::Account(id) => format!("{entity}:account:{id}"),
            PayerIdentity::Pending(email) => format!("{entity}:pending:{email}"),
        }
    }
}

#[async_trait]
impl CheckoutBackend for FakeBackend {
    fn rail(&self) -> Arc<dyn CheckoutRail> {
        Arc::clone(&self.rail) as Arc<dyn CheckoutRail>
    }

    async fn payer_position(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
    ) -> Result<Option<RailRef>> {
        Ok(self
            .lock()
            .payers
            .get(&Self::payer_key(entity, payer))
            .cloned())
    }

    async fn remember_payer(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        payer: PayerIdentity<'_>,
        position: &RailRef,
        instrument: Option<PayerInstrument<'_>>,
        _mandate_accepted_at: Option<OffsetDateTime>,
    ) -> Result<()> {
        let key = Self::payer_key(entity, payer);
        let state = &mut *self.lock();
        state
            .payers
            .entry(key.clone())
            .or_insert_with(|| position.clone());
        if let Some(instrument) = instrument {
            // Last write wins, unlike the payer position above. The Stripe store fills a blank
            // and never overwrites a value; the fake deliberately does NOT copy that rule, so a
            // test that means to assert the filling behaviour has to assert it against the store
            // that implements it rather than against a stand-in that agrees by construction.
            state.instruments.insert(
                key,
                (
                    instrument.reference.id.clone(),
                    instrument.identity.map(str::to_owned),
                ),
            );
        }
        Ok(())
    }

    async fn linked_parties(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        sellers: &[String],
        buyers: &[String],
    ) -> Result<HashSet<(String, String)>> {
        let state = self.lock();
        let mut pairs = HashSet::new();
        for seller in sellers {
            let Some(linked) = state.links.get(&Self::link_key(entity, seller)) else {
                continue;
            };
            for buyer in buyers.iter().filter(|buyer| linked.contains(*buyer)) {
                pairs.insert((seller.clone(), buyer.clone()));
            }
        }
        Ok(pairs)
    }

    fn linkage_ready(&self) -> bool {
        // The fake is ready by construction: a test that declares a link means it, and one that
        // declares none means "these are strangers" rather than "nothing was recorded". The real
        // rail's answer is a configuration fact; this one is the test's own statement — including
        // the statement that nothing is recorded, which a test makes explicitly.
        !self.lock().no_card_identity
    }

    async fn payee(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<PayeeRecord>> {
        Ok(self
            .lock()
            .payees
            .get(&format!("{entity}:{account_id}"))
            .cloned())
    }

    async fn remember_payee(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        position: &RailRef,
    ) -> Result<()> {
        self.lock()
            .payees
            .entry(format!("{entity}:{account_id}"))
            .or_insert_with(|| PayeeRecord {
                position: position.clone(),
                can_receive: false,
                onboarding_complete: false,
                blocked_reason: None,
                outstanding: Vec::new(),
                last_read_at: None,
            });
        Ok(())
    }

    async fn update_payee(
        &self,
        _conn: &mut PgConnection,
        _entity: &PlatformEntity,
        standing: &PayeeStanding,
        now: OffsetDateTime,
    ) -> Result<()> {
        for record in self.lock().payees.values_mut() {
            if record.position == standing.position {
                record.can_receive = standing.can_receive;
                record.onboarding_complete = standing.onboarding_complete;
                standing
                    .blocked_reason
                    .clone_into(&mut record.blocked_reason);
                standing.outstanding.clone_into(&mut record.outstanding);
                record.last_read_at = Some(now);
            }
        }
        Ok(())
    }

    async fn account_for_position(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
    ) -> Result<Option<String>> {
        let prefix = format!("{entity}:");
        Ok(self
            .lock()
            .payees
            .iter()
            .find(|(key, record)| key.starts_with(&prefix) && &record.position == position)
            .and_then(|(key, _)| key.strip_prefix(&prefix).map(str::to_owned)))
    }

    async fn payout_position(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>> {
        let key = format!("{entity}:{account_id}");
        let state = self.lock();
        Ok(state
            .routes
            .get(&key)
            .or_else(|| state.payees.get(&key).map(|record| &record.position))
            .cloned())
    }

    async fn register_seller_of_record(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        holder_account_id: &str,
        label: &str,
        _registered_by: &str,
        now: OffsetDateTime,
    ) -> Result<Option<RailRef>> {
        let state = &mut *self.lock();
        let Some(record) = state.payees.get(&format!("{entity}:{holder_account_id}")) else {
            return Ok(None);
        };
        let position = record.position.clone();
        let key = format!("{entity}:{}", position.id);
        let registered_at = state.sellers_of_record.get(&key).map_or(now, |(_, at)| *at);
        state
            .sellers_of_record
            .insert(key, (label.trim().to_owned(), registered_at));
        Ok(Some(position))
    }

    async fn sellers_of_record(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
    ) -> Result<Vec<RegisteredPayee>> {
        let state = self.lock();
        let prefix = format!("{entity}:");
        let mut registered: Vec<RegisteredPayee> = state
            .payees
            .iter()
            .filter(|(key, _)| key.starts_with(&prefix))
            .filter_map(|(_, record)| {
                let (label, at) = state
                    .sellers_of_record
                    .get(&format!("{entity}:{}", record.position.id))?;
                Some(RegisteredPayee {
                    record: record.clone(),
                    label: label.clone(),
                    registered_at: *at,
                })
            })
            .collect();
        registered.sort_by(|a, b| {
            (a.registered_at, &a.record.position.id).cmp(&(b.registered_at, &b.record.position.id))
        });
        Ok(registered)
    }

    async fn grant_payee(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        kind: GrantKind,
        _granted_by: &str,
        now: OffsetDateTime,
    ) -> Result<()> {
        let state = &mut *self.lock();
        let live = state.grants.iter().any(|grant| {
            !grant.revoked
                && grant.entity == entity.as_str()
                && &grant.position == position
                && grant.workspace_id == workspace_id
        });
        if !live {
            state.grants.push(FakeGrant {
                entity: entity.as_str().to_owned(),
                position: position.clone(),
                workspace_id: workspace_id.to_owned(),
                kind,
                granted_at: now,
                revoked: false,
            });
        }
        Ok(())
    }

    async fn revoke_payee_grant(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        position: &RailRef,
        workspace_id: &str,
        _revoked_by: &str,
        _now: OffsetDateTime,
    ) -> Result<RevokeOutcome> {
        let state = &mut *self.lock();
        let routed = Self::routed_to(state, entity, position, workspace_id);
        let Some(grant) = state.grants.iter_mut().find(|grant| {
            !grant.revoked
                && grant.entity == entity.as_str()
                && &grant.position == position
                && grant.workspace_id == workspace_id
        }) else {
            return Ok(RevokeOutcome::NotGranted);
        };
        if routed > 0 {
            return Ok(RevokeOutcome::InUse { accounts: routed });
        }
        grant.revoked = true;
        Ok(RevokeOutcome::Revoked)
    }

    async fn workspace_payees(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        workspace_id: &str,
    ) -> Result<Vec<GrantedPayee>> {
        let state = self.lock();
        let prefix = format!("{entity}:");
        let mut granted: Vec<GrantedPayee> = state
            .grants
            .iter()
            .filter(|grant| {
                !grant.revoked
                    && grant.entity == entity.as_str()
                    && grant.workspace_id == workspace_id
            })
            .filter_map(|grant| {
                let (key, record) = state.payees.iter().find(|(key, record)| {
                    key.starts_with(&prefix) && record.position == grant.position
                })?;
                Some(GrantedPayee {
                    record: record.clone(),
                    kind: grant.kind,
                    label: state
                        .sellers_of_record
                        .get(&format!("{entity}:{}", grant.position.id))
                        .map(|(label, _)| label.clone()),
                    holder_account_id: key.strip_prefix(&prefix).unwrap_or(key).to_owned(),
                    granted_at: grant.granted_at,
                    routed_accounts: Self::routed_to(&state, entity, &grant.position, workspace_id),
                })
            })
            .collect();
        granted.sort_by(|a, b| {
            (a.granted_at, &a.record.position.id).cmp(&(b.granted_at, &b.record.position.id))
        });
        Ok(granted)
    }

    async fn route_account(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
        workspace_id: &str,
        position: &RailRef,
        _set_by: &str,
        _now: OffsetDateTime,
    ) -> Result<RouteOutcome> {
        let state = &mut *self.lock();
        let granted = state.grants.iter().any(|grant| {
            !grant.revoked
                && grant.entity == entity.as_str()
                && &grant.position == position
                && grant.workspace_id == workspace_id
        });
        if !granted {
            return Ok(RouteOutcome::NotAttached);
        }
        let key = format!("{entity}:{account_id}");
        let changed = state.routes.get(&key) != Some(position);
        state.routes.insert(key, position.clone());
        state
            .route_workspaces
            .insert(account_id.to_owned(), workspace_id.to_owned());
        Ok(RouteOutcome::Routed { changed })
    }

    async fn account_route(
        &self,
        _conn: &mut PgConnection,
        entity: &PlatformEntity,
        account_id: &str,
    ) -> Result<Option<RailRef>> {
        Ok(self
            .lock()
            .routes
            .get(&format!("{entity}:{account_id}"))
            .cloned())
    }

    async fn claim_delivery(
        &self,
        _conn: &mut PgConnection,
        _entity: &PlatformEntity,
        _audience: NotificationAudience,
        notification: &Notification,
        _payload_digest: &str,
        _now: OffsetDateTime,
    ) -> Result<DeliveryClaim> {
        let mut state = self.lock();
        Ok(match state.deliveries.get(&notification.event_id) {
            Some(Some(outcome)) => DeliveryClaim::Replayed {
                outcome: outcome.clone(),
            },
            Some(None) => DeliveryClaim::InFlight,
            None => {
                state.deliveries.insert(notification.event_id.clone(), None);
                DeliveryClaim::Proceed
            }
        })
    }

    async fn finish_delivery(
        &self,
        _conn: &mut PgConnection,
        event_id: &str,
        outcome: &str,
        _now: OffsetDateTime,
    ) -> Result<()> {
        self.lock()
            .deliveries
            .insert(event_id.to_owned(), Some(outcome.to_owned()));
        Ok(())
    }

    async fn release_delivery(
        &self,
        _conn: &mut PgConnection,
        event_id: &str,
        _note: &str,
    ) -> Result<()> {
        self.lock().deliveries.remove(event_id);
        Ok(())
    }

    async fn record_hosted(
        &self,
        _conn: &mut PgConnection,
        session: &RailRef,
        checkout_id: &str,
    ) -> Result<()> {
        self.lock()
            .hosted
            .entry(session.id.clone())
            .or_insert_with(|| checkout_id.to_owned());
        Ok(())
    }

    async fn hosted_checkout(
        &self,
        _conn: &mut PgConnection,
        session: &RailRef,
    ) -> Result<Option<String>> {
        Ok(self.lock().hosted.get(&session.id).cloned())
    }

    async fn hosted_completed(
        &self,
        _conn: &mut PgConnection,
        _session: &RailRef,
        _payment: &RailRef,
        _now: OffsetDateTime,
    ) -> Result<()> {
        Ok(())
    }
}

#[cfg(feature = "stripe")]
pub use stripe_backend::{StripeBackend, StripeDirectory};

#[cfg(feature = "stripe")]
mod stripe_backend {
    //! The Stripe rail's persistence: the plugin's own schema, queried through the plugin.

    use std::sync::Arc;

    use async_trait::async_trait;
    use ever_now_core::{PlatformEntity, Result};
    use ever_now_payments_api::{
        CheckoutRail, Notification, NotificationAudience, PayeeStanding, RailRef,
    };
    use ever_now_plugin_payments_stripe::{StripeRail, store};
    use sqlx::PgConnection;
    use time::OffsetDateTime;

    use std::collections::HashSet;

    use super::{
        CheckoutBackend, DeliveryClaim, GrantKind, GrantedPayee, PayeeRecord, PayerIdentity,
        PayerInstrument, RailDirectory, RegisteredPayee, RevokeOutcome, RouteOutcome,
    };

    /// The Stripe backend: the rail plus its schema.
    #[derive(Debug)]
    pub struct StripeBackend {
        rail: Arc<StripeRail>,
    }

    impl StripeBackend {
        /// Wraps an initialised Stripe rail.
        #[must_use]
        pub fn new(rail: Arc<StripeRail>) -> Self {
            Self { rail }
        }

        /// The rail itself.
        #[must_use]
        pub fn stripe(&self) -> Arc<StripeRail> {
            Arc::clone(&self.rail)
        }
    }

    fn reference(rail: &StripeRail, id: String) -> RailRef {
        RailRef::new(rail.rail_key().clone(), id)
    }

    fn record_of(rail: &StripeRail, row: store::PayeeRow) -> PayeeRecord {
        PayeeRecord {
            position: reference(rail, row.connected_account),
            can_receive: row.can_receive,
            onboarding_complete: row.onboarding_complete,
            blocked_reason: row.blocked_reason,
            outstanding: row.outstanding,
            last_read_at: row.last_read_at,
        }
    }

    #[async_trait]
    impl CheckoutBackend for StripeBackend {
        fn rail(&self) -> Arc<dyn CheckoutRail> {
            Arc::clone(&self.rail) as Arc<dyn CheckoutRail>
        }

        async fn payer_position(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            payer: PayerIdentity<'_>,
        ) -> Result<Option<RailRef>> {
            let customer = match payer {
                PayerIdentity::Account(id) => {
                    store::customer_for_account(conn, entity.as_str(), id)
                        .await?
                        .map(|row| row.customer)
                }
                PayerIdentity::Pending(email) => {
                    store::customer_pending(conn, entity.as_str(), email).await?
                }
            };
            Ok(customer.map(|customer| reference(&self.rail, customer)))
        }

        async fn remember_payer(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            payer: PayerIdentity<'_>,
            position: &RailRef,
            instrument: Option<PayerInstrument<'_>>,
            mandate_accepted_at: Option<OffsetDateTime>,
        ) -> Result<()> {
            match payer {
                PayerIdentity::Account(id) => {
                    store::remember_customer(
                        conn,
                        entity.as_str(),
                        id,
                        &position.id,
                        instrument.map(|i| i.reference.id.as_str()),
                        mandate_accepted_at,
                    )
                    .await?;
                    if let Some(instrument) = instrument {
                        // The card's identity is recorded beside its reference, because the
                        // reference alone cannot answer the question a wash-trade check asks: a
                        // `pm_…` id is per-customer, so the same card saved by two accounts is two
                        // ids and reads as two strangers.
                        //
                        // It arrives WITH the payment rather than being fetched here. The rail
                        // already read the charge to learn whether the money landed, and the card
                        // it was paid with rides on that same answer — asking again would put a
                        // second network call on the money path, where a timeout would cost
                        // somebody their purchase to buy evidence for a check that runs later.
                        store::remember_instrument(
                            conn,
                            entity.as_str(),
                            id,
                            &position.id,
                            instrument.reference.id.as_str(),
                            instrument.identity,
                        )
                        .await?;
                    }
                }
                PayerIdentity::Pending(email) => {
                    store::remember_pending_customer(conn, entity.as_str(), email, &position.id)
                        .await?;
                }
            }
            Ok(())
        }

        async fn linked_parties(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            sellers: &[String],
            buyers: &[String],
        ) -> Result<HashSet<(String, String)>> {
            // Asked at all only because this rail records card identities. A deployment with no
            // pepper writes none, so the join finds nothing — which is why `linkage_ready` below
            // exists and why a caller must consult it before reading anything into an empty answer.
            Ok(
                store::parties_sharing_a_card(conn, entity.as_str(), sellers, buyers)
                    .await?
                    .into_iter()
                    .collect(),
            )
        }

        fn linkage_ready(&self) -> bool {
            // The ENTITY's own answer would be more precise, and this trait method has no entity to
            // ask about. Reporting ready when ANY configured entity can digest a card is the
            // conservative direction for a flag whose only job is to stop an empty answer being
            // read as "everyone is a stranger": it under-claims readiness never, over-claims it
            // only for a deployment that configured some entities and not others — and that
            // deployment has a boot warning naming each one it skipped.
            self.rail.any_linkage_ready()
        }

        async fn payee(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            account_id: &str,
        ) -> Result<Option<PayeeRecord>> {
            Ok(store::payee_for_account(conn, entity.as_str(), account_id)
                .await?
                .map(|row| record_of(&self.rail, row)))
        }

        async fn remember_payee(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            account_id: &str,
            position: &RailRef,
        ) -> Result<()> {
            store::remember_payee(conn, entity.as_str(), account_id, &position.id).await
        }

        async fn update_payee(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            standing: &PayeeStanding,
            now: OffsetDateTime,
        ) -> Result<()> {
            store::update_payee_standing(conn, entity.as_str(), standing, now).await
        }

        async fn account_for_position(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            position: &RailRef,
        ) -> Result<Option<String>> {
            store::account_for_payee(conn, entity.as_str(), &position.id).await
        }

        async fn payout_position(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            account_id: &str,
        ) -> Result<Option<RailRef>> {
            Ok(store::payee_position(conn, entity.as_str(), account_id)
                .await?
                .map(|position| reference(&self.rail, position)))
        }

        async fn register_seller_of_record(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            holder_account_id: &str,
            label: &str,
            registered_by: &str,
            now: OffsetDateTime,
        ) -> Result<Option<RailRef>> {
            Ok(store::register_seller_of_record(
                conn,
                entity.as_str(),
                holder_account_id,
                label,
                registered_by,
                now,
            )
            .await?
            .map(|position| reference(&self.rail, position)))
        }

        async fn sellers_of_record(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
        ) -> Result<Vec<RegisteredPayee>> {
            Ok(store::sellers_of_record(conn, entity.as_str())
                .await?
                .into_iter()
                .map(|row| RegisteredPayee {
                    record: record_of(&self.rail, row.payee),
                    label: row.label,
                    registered_at: row.registered_at,
                })
                .collect())
        }

        async fn grant_payee(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            position: &RailRef,
            workspace_id: &str,
            kind: GrantKind,
            granted_by: &str,
            now: OffsetDateTime,
        ) -> Result<()> {
            store::grant_payee(
                conn,
                entity.as_str(),
                &position.id,
                workspace_id,
                kind.token(),
                granted_by,
                now,
            )
            .await
        }

        async fn revoke_payee_grant(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            position: &RailRef,
            workspace_id: &str,
            revoked_by: &str,
            now: OffsetDateTime,
        ) -> Result<RevokeOutcome> {
            Ok(
                match store::revoke_grant(
                    conn,
                    entity.as_str(),
                    &position.id,
                    workspace_id,
                    revoked_by,
                    now,
                )
                .await?
                {
                    store::RevokeGrant::Revoked => RevokeOutcome::Revoked,
                    store::RevokeGrant::NotGranted => RevokeOutcome::NotGranted,
                    store::RevokeGrant::InUse(accounts) => RevokeOutcome::InUse { accounts },
                },
            )
        }

        async fn workspace_payees(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            workspace_id: &str,
        ) -> Result<Vec<GrantedPayee>> {
            store::workspace_grants(conn, entity.as_str(), workspace_id)
                .await?
                .into_iter()
                .map(|row| {
                    Ok(GrantedPayee {
                        kind: GrantKind::parse(&row.kind).ok_or_else(|| {
                            ever_now_core::EverNowError::internal(
                                "a payee grant of an unknown kind",
                            )
                        })?,
                        record: record_of(&self.rail, row.payee),
                        label: row.label,
                        holder_account_id: row.holder_account_id,
                        granted_at: row.granted_at,
                        routed_accounts: row.routed_accounts,
                    })
                })
                .collect()
        }

        async fn route_account(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            account_id: &str,
            workspace_id: &str,
            position: &RailRef,
            set_by: &str,
            now: OffsetDateTime,
        ) -> Result<RouteOutcome> {
            Ok(
                match store::route_account(
                    conn,
                    entity.as_str(),
                    account_id,
                    workspace_id,
                    &position.id,
                    set_by,
                    now,
                )
                .await?
                {
                    store::RouteAccount::Routed { changed } => RouteOutcome::Routed { changed },
                    store::RouteAccount::NotAttached => RouteOutcome::NotAttached,
                },
            )
        }

        async fn account_route(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            account_id: &str,
        ) -> Result<Option<RailRef>> {
            Ok(store::account_route(conn, entity.as_str(), account_id)
                .await?
                .map(|position| reference(&self.rail, position)))
        }

        async fn claim_delivery(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            audience: NotificationAudience,
            notification: &Notification,
            payload_digest: &str,
            now: OffsetDateTime,
        ) -> Result<DeliveryClaim> {
            let event_type = match &notification.kind {
                ever_now_payments_api::NotificationKind::Unhandled(kind) => kind.clone(),
                other => format!("{other:?}"),
            };
            let audience = match audience {
                NotificationAudience::Platform => "platform",
                NotificationAudience::Payees => "payees",
            };
            let claim = store::claim_delivery(
                conn,
                store::Delivery {
                    entity: entity.as_str(),
                    audience,
                    event_id: &notification.event_id,
                    event_type: &event_type,
                    object_id: notification.reference.as_ref().map(|r| r.id.as_str()),
                    payload_digest,
                },
                now,
            )
            .await?;
            Ok(match claim {
                store::DeliveryClaim::Proceed { .. } => DeliveryClaim::Proceed,
                store::DeliveryClaim::Replayed { outcome } => DeliveryClaim::Replayed { outcome },
                store::DeliveryClaim::InFlight => DeliveryClaim::InFlight,
            })
        }

        async fn finish_delivery(
            &self,
            conn: &mut PgConnection,
            event_id: &str,
            outcome: &str,
            now: OffsetDateTime,
        ) -> Result<()> {
            store::finish_delivery(conn, event_id, outcome, now).await
        }

        async fn release_delivery(
            &self,
            conn: &mut PgConnection,
            event_id: &str,
            note: &str,
        ) -> Result<()> {
            store::release_delivery(conn, event_id, note).await
        }

        async fn record_hosted(
            &self,
            conn: &mut PgConnection,
            session: &RailRef,
            checkout_id: &str,
        ) -> Result<()> {
            store::record_hosted_session(conn, &session.id, checkout_id).await
        }

        async fn hosted_checkout(
            &self,
            conn: &mut PgConnection,
            session: &RailRef,
        ) -> Result<Option<String>> {
            store::hosted_session_checkout(conn, &session.id).await
        }

        async fn hosted_completed(
            &self,
            conn: &mut PgConnection,
            session: &RailRef,
            payment: &RailRef,
            now: OffsetDateTime,
        ) -> Result<()> {
            store::hosted_session_completed(conn, &session.id, &payment.id, now).await
        }
    }

    /// The worker's view of the Stripe schema.
    #[derive(Debug)]
    pub struct StripeDirectory {
        rail: Arc<StripeRail>,
    }

    impl StripeDirectory {
        /// Wraps an initialised Stripe rail.
        #[must_use]
        pub fn new(rail: Arc<StripeRail>) -> Self {
            Self { rail }
        }
    }

    #[async_trait]
    impl RailDirectory for StripeDirectory {
        async fn instrument(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            account_id: &str,
        ) -> Result<Option<RailRef>> {
            // `cus_…:pm_…` — the rail charges the instrument under the customer it is attached to.
            Ok(store::default_instrument(conn, entity.as_str(), account_id)
                .await?
                .map(|(customer, method)| reference(&self.rail, format!("{customer}:{method}"))))
        }

        async fn position(
            &self,
            conn: &mut PgConnection,
            entity: &PlatformEntity,
            handle: &str,
        ) -> Result<Option<RailRef>> {
            let Some(account) = ever_now_auth::account_by_handle(conn, handle).await? else {
                return Ok(None);
            };
            Ok(store::payee_position(conn, entity.as_str(), &account.id)
                .await?
                .map(|position| reference(&self.rail, position)))
        }
    }
}

/// FR-041's linkage as settlement asks it (D115): the rail's own answer to "is this buyer the
/// seller's own account", adapted to the host's [`ever_now_plugin_host::SellerLinkage`] port so a
/// seller's purchases from themselves do not move them toward the Pro rate.
///
/// A deployment whose rail cannot decide linkage at all (`linkage_ready() == false`) answers
/// "nobody", which is the same thing the boards do there and is disclosed at boot by the rail.
pub struct BackendLinkage {
    backend: std::sync::Arc<dyn CheckoutBackend>,
    entity: PlatformEntity,
}

impl BackendLinkage {
    /// The linkage `backend` records, for the merchant of record `entity`.
    #[must_use]
    pub fn new(backend: std::sync::Arc<dyn CheckoutBackend>, entity: PlatformEntity) -> Self {
        Self { backend, entity }
    }
}

#[async_trait::async_trait]
impl ever_now_plugin_host::SellerLinkage for BackendLinkage {
    async fn linked_buyers(
        &self,
        conn: &mut PgConnection,
        seller: &str,
        buyers: &[String],
    ) -> Result<HashSet<String>> {
        if !self.backend.linkage_ready() || buyers.is_empty() {
            return Ok(HashSet::new());
        }
        let pairs = self
            .backend
            .linked_parties(conn, &self.entity, &[seller.to_owned()], buyers)
            .await?;
        Ok(pairs
            .into_iter()
            .filter(|(linked_seller, _)| linked_seller == seller)
            .map(|(_, buyer)| buyer)
            .collect())
    }
}
