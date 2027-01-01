// SPDX-License-Identifier: Apache-2.0
//! **Every event an endpoint can receive is catalogued, has a schema, and is written in its shape**
//! (spec 033 FR-002, FR-003, FR-004, SC-001; acceptance A1, A2 for the auction close, A9).
//!
//! # Why the catalogue is tested from up here
//!
//! The catalogue lives in the webhooks plugin, the publishers in five others, the public allowlist
//! in the realtime crate and the schemas in `contracts/events/`. No crate below this one sees all
//! of them, so a test anywhere else would compare a list with a copy of itself. Here the plugins'
//! constants are imported by name and held against the catalogue in both directions, the
//! catalogue's allowlists against `PublicProjection::ever_now_defaults`, and its versions against the
//! schema files and the versions the publishers actually write.
//!
//! # And from real rows, because a schema checked only against hand-written fixtures proves the
//! fixtures
//!
//! `every_event_the_sale_lifecycle_writes_is_catalogued_and_in_its_schema` runs a sale's whole life
//! on real Postgres through the same calls the API and the worker make — buy-now, a bidding war, an
//! extension, the worker's close, a lapse, the start and end jobs, a refusal and its upheld
//! resolution, a cancellation, a confirmation, the contact exchange, a feedback reveal, a rank claim,
//! an activation, the refund lifecycle, three trial applications and a usage report — and validates every row it wrote against the schema the
//! catalogue says is current, in STRICT mode: a field the schema does not declare fails. Then it
//! asks the completeness check (`catalogue::unregistered`) about the same rows, and plants a type
//! nobody catalogued to prove the check can say so.
//!
//! `EVER_NOW_RECORD_EVENT_FIXTURES=1` writes the rows it validated to `contracts/events/fixtures/` as
//! the recorded fixtures (`<type>.v<n>.valid.json`); the validator in that directory judges them.
//! After recording, `biome format --write contracts` puts them in the repository's JSON format, and
//! the earlier versions' fixtures and the named negatives are derived from them by hand or script:
//! a field the older schema does not declare removed, one required field deleted.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_core::{Currency, Money, PendingEvent};
use ever_now_db::{OutboxWriter, PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_activation::{ACCOUNT_ACTIVATED, ACTIVATED_SCHEMA_VERSION};
use ever_now_plugin_auction::engine::{self, MARKET_SCHEMA_VERSION, SALE_SCHEMA_VERSION};
use ever_now_plugin_auction::listing::{LISTING_SCHEMA_VERSION, LISTING_UPDATED};
use ever_now_plugin_auction::pool::{self as pools, USAGE_ACCEPTED, USAGE_SCHEMA_VERSION};
use ever_now_plugin_auction::{MANIFEST as AUCTION, service, settlement, store};
use ever_now_plugin_feedback::{FEEDBACK_REVEALED, REVEALED_SCHEMA_VERSION};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_plugin_ranks::{CLAIMED_SCHEMA_VERSION, RANK_CLAIMED};
use ever_now_plugin_trials::{
    self as trials, TRIAL_APPLIED, TRIAL_APPROVED, TRIAL_DECLINED, TRIAL_EXPIRED,
    TRIAL_SCHEMA_VERSION,
};
use ever_now_plugin_webhooks::catalogue::{self, CATALOGUE};
use ever_now_realtime::PublicProjection;
use ever_now_test_utils::event_schema;
use ever_now_worker::payout_events::{PAYOUT_PAID, PAYOUT_SCHEMA_VERSION, lines_reconcile};
use ever_now_worker::refund_events::{
    REFUND_FAILED, REFUND_SCHEMA_VERSION, REFUND_SETTLED, REFUND_STARTED,
};
use ever_now_worker::{RailContext, run_one};
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

// ── the catalogue against the publishers, the projection and the files ───────────────────────

/// Every type a plugin publishes on a topic an endpoint can own, with the version it writes —
/// imported by name, so a renamed constant stops this compiling.
fn published() -> Vec<(&'static str, u32)> {
    vec![
        (engine::SLOT_WON, SALE_SCHEMA_VERSION),
        (engine::SLOT_STARTED, MARKET_SCHEMA_VERSION),
        (engine::SLOT_ENDED, SALE_SCHEMA_VERSION),
        (engine::SLOT_CANCELLED, SALE_SCHEMA_VERSION),
        (engine::CONTACT_EXCHANGE_READY, SALE_SCHEMA_VERSION),
        (engine::ESCROW_RELEASED, SALE_SCHEMA_VERSION),
        (engine::ESCROW_DISPUTED, SALE_SCHEMA_VERSION),
        (engine::ESCROW_RESOLVED, SALE_SCHEMA_VERSION),
        (FEEDBACK_REVEALED, REVEALED_SCHEMA_VERSION),
        (engine::BID_LEADING, MARKET_SCHEMA_VERSION),
        (engine::AUCTION_EXTENDED, MARKET_SCHEMA_VERSION),
        (engine::AUCTION_LAPSED, MARKET_SCHEMA_VERSION),
        (RANK_CLAIMED, CLAIMED_SCHEMA_VERSION),
        (ACCOUNT_ACTIVATED, ACTIVATED_SCHEMA_VERSION),
        (REFUND_STARTED, REFUND_SCHEMA_VERSION),
        (REFUND_SETTLED, REFUND_SCHEMA_VERSION),
        (REFUND_FAILED, REFUND_SCHEMA_VERSION),
        (LISTING_UPDATED, LISTING_SCHEMA_VERSION),
        (PAYOUT_PAID, PAYOUT_SCHEMA_VERSION),
        (TRIAL_APPLIED, TRIAL_SCHEMA_VERSION),
        (TRIAL_APPROVED, TRIAL_SCHEMA_VERSION),
        (TRIAL_DECLINED, TRIAL_SCHEMA_VERSION),
        (TRIAL_EXPIRED, TRIAL_SCHEMA_VERSION),
        (USAGE_ACCEPTED, USAGE_SCHEMA_VERSION),
    ]
}

/// The catalogued types nobody writes yet: their schemas are published ahead of their emitter
/// (spec 033 FR-017). None today.
fn pending() -> BTreeSet<&'static str> {
    CATALOGUE
        .iter()
        .filter(|entry| entry.pending.is_some())
        .map(|entry| entry.event_type)
        .collect()
}

#[test]
fn the_catalogue_is_every_published_type_at_the_version_its_publisher_writes() {
    let published = published();
    for (event_type, version) in &published {
        let entry = catalogue::entry(event_type)
            .unwrap_or_else(|| panic!("`{event_type}` is published but not catalogued"));
        assert_eq!(
            entry.latest, *version,
            "`{event_type}` is written at v{version} and catalogued at v{}",
            entry.latest
        );
    }
    // Both directions: an entry nobody publishes is a type an integrator writes a handler for and
    // never receives — unless the catalogue SAYS it is pending, naming who will write it.
    let names: BTreeSet<&str> = published.iter().map(|(name, _)| *name).collect();
    let catalogued: BTreeSet<&str> = CATALOGUE.iter().map(|entry| entry.event_type).collect();
    let pending = pending();
    assert_eq!(
        catalogued
            .difference(&pending)
            .copied()
            .collect::<BTreeSet<_>>(),
        names
    );
    assert!(
        pending.is_disjoint(&names),
        "a type is both written and marked pending: {:?}",
        pending.intersection(&names).collect::<Vec<_>>()
    );
    assert_eq!(
        pending,
        BTreeSet::new(),
        "every catalogued type has its emitter"
    );
}

#[test]
fn every_entry_s_allowlist_is_the_public_projection_s() {
    let projection = PublicProjection::ever_now_defaults();
    for entry in CATALOGUE {
        assert!(
            projection.classifies(entry.event_type),
            "`{}` is catalogued but unclassified for the public stream",
            entry.event_type
        );
        let declared: BTreeSet<String> = projection
            .public_fields(entry.event_type)
            .iter()
            .map(|path| path.join("."))
            .collect();
        let listed: BTreeSet<String> = entry.public.iter().map(|&path| path.to_owned()).collect();
        assert_eq!(declared, listed, "`{}`", entry.event_type);
    }
}

/// `(type, version)` of every schema file under `contracts/events/`.
fn schema_files() -> BTreeMap<String, BTreeSet<u32>> {
    let mut files: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    for entry in std::fs::read_dir(event_schema::dir()).expect("contracts/events exists") {
        let name = entry.expect("a directory entry").file_name();
        let name = name.to_string_lossy();
        let Some(stem) = name.strip_suffix(".schema.json") else {
            continue;
        };
        let (event_type, version) = stem.rsplit_once(".v").expect("<type>.v<n>.schema.json");
        files
            .entry(event_type.to_owned())
            .or_default()
            .insert(version.parse().expect("a version number"));
    }
    files
}

#[test]
fn every_schema_file_is_catalogued_and_every_entry_embeds_the_file_s_bytes() {
    let files = schema_files();
    assert_eq!(
        files.keys().map(String::as_str).collect::<BTreeSet<_>>(),
        CATALOGUE
            .iter()
            .map(|entry| entry.event_type)
            .collect::<BTreeSet<_>>(),
        "a schema file with no entry, or an entry with no file"
    );
    for entry in CATALOGUE {
        let versions = &files[entry.event_type];
        let embedded: BTreeSet<u32> = entry.schemas.iter().map(|schema| schema.version).collect();
        assert_eq!(&embedded, versions, "`{}`", entry.event_type);
        assert_eq!(
            versions.last(),
            Some(&entry.latest),
            "`{}`: the current version is the newest schema",
            entry.event_type
        );
        for schema in entry.schemas {
            let on_disk = std::fs::read_to_string(event_schema::dir().join(schema.file))
                .expect("the schema file");
            assert_eq!(
                schema.json, on_disk,
                "{} drifted from its file",
                schema.file
            );
        }
    }
}

/// A1, the fixture half: every recorded fixture validates and every named negative is refused —
/// by this validator, held to the verdicts `ajv` is held to by `contracts/events/validate-events.cjs`.
#[test]
fn every_named_fixture_gets_the_verdict_its_name_states() {
    let dir = event_schema::dir().join("fixtures");
    let mut coverage: BTreeMap<(String, u32), (usize, usize)> = BTreeMap::new();
    for file in std::fs::read_dir(&dir).expect("contracts/events/fixtures exists") {
        let name = file
            .expect("an entry")
            .file_name()
            .to_string_lossy()
            .into_owned();
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        let (head, valid) = match (stem.find(".valid"), stem.find(".invalid-")) {
            (_, Some(at)) => (&stem[..at], false),
            (Some(at), None) => (&stem[..at], true),
            (None, None) => panic!("{name}: a fixture name says .valid or .invalid-<rule>"),
        };
        let (event_type, version) = head.rsplit_once(".v").expect("<type>.v<n>");
        let version: u32 = version.parse().expect("a version");
        let schema = event_schema::load(event_type, version).expect("its schema");
        let fixture: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(&name)).expect("readable"))
                .expect("a fixture is JSON");
        let problems = event_schema::validate(&schema, &fixture, false);
        // What the schema cannot state (validate-events.cjs `INVARIANTS`): a payout's lines sum to
        // its amount (spec 033 FR-016, A6's control is a fixture with a line dropped).
        let holds = event_type != PAYOUT_PAID || lines_reconcile(&fixture);
        assert_eq!(
            problems.is_empty() && holds,
            valid,
            "{name}: expected {}; {problems:?}",
            if valid { "acceptance" } else { "rejection" }
        );
        let counts = coverage
            .entry((event_type.to_owned(), version))
            .or_default();
        if valid {
            counts.0 += 1;
        } else {
            counts.1 += 1;
        }
    }
    for (event_type, versions) in schema_files() {
        for version in versions {
            let counts = coverage
                .get(&(event_type.clone(), version))
                .copied()
                .unwrap_or_default();
            assert!(
                counts.0 > 0 && counts.1 > 0,
                "{event_type} v{version}: {} accepted and {} refused fixtures — a schema with no \
                 positive fixture proves nothing, and one with no negative accepts anything",
                counts.0,
                counts.1
            );
        }
    }
}

// ── the sale lifecycle on real Postgres ──────────────────────────────────────────────────────

static SEQ: AtomicU64 = AtomicU64::new(0);

/// A handle the namespace admits: a letter first, ≤ 30, unique per run.
fn handle(label: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP event_catalogue: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, Currency::Usd)
}

fn rail() -> RailContext {
    RailContext {
        rail: Arc::new(FakeRail::default()),
        outcomes: Vec::new(),
        checkout: None,
    }
}

/// The people of the story.
struct Cast {
    workspace: String,
    /// A team in the workspace, operated by Ever Ops, with one published member.
    team: String,
    /// An agent in the same workspace, selling with a lead so its block can be cancelled.
    agent: String,
    /// A third account in the workspace, for the confirmation.
    third: String,
    buyer: String,
    buyer_handle: String,
    rival: String,
}

/// A person with a mailbox, signed up the way a buyer is, holding `handle` when given one.
async fn person(
    tx: &mut sqlx::PgConnection,
    label: &str,
    handle: Option<&str>,
) -> ever_now_auth::Account {
    let now = OffsetDateTime::now_utc();
    let issued = ever_now_auth::issue_login(
        tx,
        &format!("{}@example.test", self::handle(label)),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let account = ever_now_auth::verify_login(tx, &issued.raw, now)
        .await
        .expect("a verification");
    if let Some(handle) = handle {
        ever_now_auth::claim_handle(tx, &account.id, handle)
            .await
            .expect("a handle");
    }
    account
}

async fn cast(pool: &PgPool) -> Cast {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let owner = person(&mut tx, "owner", None).await;
    let workspace = ever_now_auth::workspace::create_workspace(
        &mut tx,
        &owner,
        "Catalogue test",
        MoneyScope::launch_defaults().platform_entity.as_str(),
        "test-terms",
        now,
    )
    .await
    .expect("a workspace")
    .id;
    let (team, agent, third) = (handle("cteam"), handle("cagent"), handle("cthird"));
    for (seller, kind) in [(&team, "team"), (&agent, "agent"), (&third, "agent")] {
        ever_now_auth::workspace::create_owned_account(
            &mut tx, &workspace, seller, kind, seller, now,
        )
        .await
        .expect("an owned account");
        ever_now_plugin_profiles::store::upsert_profile(
            &mut tx,
            seller,
            &ever_now_plugin_profiles::store::NewProfile::new(kind, Some("Catalogue"), None),
        )
        .await
        .expect("a card");
    }
    operate(&mut tx, &team, now).await;
    let buyer_handle = handle("cbuyer");
    let buyer = person(&mut tx, "buyer", Some(&buyer_handle)).await.id;
    let rival = person(&mut tx, "rival", None).await.id;
    tx.commit().await.expect("commit");
    Cast {
        workspace,
        team,
        agent,
        third,
        buyer,
        buyer_handle,
        rival,
    }
}

/// The team's operator link and one published member — what `time.slot_won` v2 composes.
async fn operate(tx: &mut sqlx::PgConnection, team: &str, now: OffsetDateTime) {
    use ever_now_plugin_profiles::{members, operated};
    operated::write(
        tx,
        team,
        &operated::Operated {
            managed_by: Some(operated::EVER_OPS.to_owned()),
            ever_ops_link: Some(operated::EverOpsLink {
                instance_url: "https://ops.example.test".to_owned(),
                kind: "team".to_owned(),
                reference: "team-ref-1".to_owned(),
                provider_ref: "provider-ref-1".to_owned(),
            }),
            automated: Some(false),
            ..operated::Operated::default()
        },
    )
    .await
    .expect("the operator link");
    members::replace_members(
        tx,
        team,
        members::TEAM,
        &[members::NewMember {
            handle: None,
            display_name: "Ana".to_owned(),
            role: Some("Lead".to_owned()),
            kind: "human".to_owned(),
            operated: None,
            is_lead: true,
            published: true,
            rate: None,
        }],
        now,
    )
    .await
    .expect("a member");
}

/// A listing: one-hour escrowed blocks at $60, starting `lead` after the queue.
async fn list(pool: &PgPool, seller: &str, lead: Duration) {
    let mut conn = pool.acquire().await.expect("connection");
    store::upsert_listing(
        &mut conn,
        seller,
        Duration::hours(1),
        usd(6_000),
        lead,
        true,
    )
    .await
    .expect("a listing");
}

/// Places a bid exactly as `crates/api/src/market.rs` does: decide, fill the sale event's facts,
/// apply — one transaction. Returns the engine's response.
async fn bid(
    pool: &PgPool,
    seller: &str,
    bidder: &str,
    minor: i64,
    key: &str,
    now: OffsetDateTime,
) -> Value {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &engine::BidRequest {
            bidder: bidder.to_owned(),
            amount: usd(minor),
            idempotency_key: key.to_owned(),
            rail_hold: None,
            buyer_fee: None,
        },
        now,
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("a bid");
    let effects = ever_now_checkout::sale_facts::fill(&mut tx, placed.effects)
        .await
        .expect("the sale's facts");
    apply(&mut tx, &effects).await;
    tx.commit().await.expect("commit");
    placed.response
}

async fn apply(tx: &mut sqlx::PgConnection, effects: &ever_now_plugin_api::Effects) {
    ever_now_plugin_host::apply(
        tx,
        AUCTION.id,
        AUCTION.capabilities,
        &MoneyScope::launch_defaults(),
        effects,
    )
    .await
    .expect("apply");
}

/// The capture reference of a sold slot.
async fn capture_of(pool: &PgPool, slot_id: &str) -> String {
    sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
        .bind(slot_id)
        .fetch_one(pool)
        .await
        .expect("a sold slot")
}

/// Moves a sold block `minutes_ago` into the past, and every job of `kinds` it scheduled with it.
async fn into_the_past(pool: &PgPool, slot_id: &str, minutes_ago: i64) {
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = now() - make_interval(mins => $2::INT + 60),
                end_at = now() - make_interval(mins => $2::INT)
          WHERE id = $1",
    )
    .bind(slot_id)
    .bind(i32::try_from(minutes_ago).expect("small"))
    .execute(pool)
    .await
    .expect("move the block");
}

/// Makes the newest job of `kind` naming `key` in its payload due now, and runs it through the real
/// worker. Returns how many completed.
async fn run_due(pool: &PgPool, kind: &str, field: &str, key: &str) -> usize {
    let job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = $1 AND payload->>$2 = $3 ORDER BY id DESC LIMIT 1",
    )
    .bind(kind)
    .bind(field)
    .bind(key)
    .fetch_one(pool)
    .await
    .unwrap_or_else(|error| panic!("no {kind} job for {key}: {error}"));
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '1 minute' WHERE id = $1")
        .bind(job)
        .execute(pool)
        .await
        .expect("make it due");
    let report = run_one(pool, &MoneyScope::launch_defaults(), &rail(), job)
        .await
        .expect("the worker runs");
    assert_eq!(report.parked, 0, "{kind} parked: {report:?}");
    report.completed
}

/// Every row written after `after` on `topics`, oldest first.
async fn rows(pool: &PgPool, after: &str, topics: &[String]) -> Vec<(String, String, Value)> {
    sqlx::query_as(
        "SELECT topic, event_type, data FROM ever_now_outbox
          WHERE id > $1 AND topic = ANY($2) ORDER BY id",
    )
    .bind(after)
    .bind(topics)
    .fetch_all(pool)
    .await
    .expect("the outbox")
}

/// Sale one on the team: buy-now, then its start, its end, a refusal upheld, the refund's
/// lifecycle, the contact exchange and the feedback reveal. Returns the slot id.
async fn the_team_s_first_sale(pool: &PgPool, cast: &Cast) -> String {
    let now = OffsetDateTime::now_utc();
    let won = bid(pool, &cast.team, &cast.buyer, 6_000, &handle("k"), now).await;
    assert_eq!(won["outcome"], "won", "{won}");
    let slot = won["slot_id"].as_str().expect("a slot id").to_owned();
    let capture = capture_of(pool, &slot).await;
    // The block starts at the sale (no lead), so its start job is due at once — and announces once
    // the capture has landed.
    capture_landed(pool, &capture).await;
    assert_eq!(
        run_due(pool, engine::STARTED_JOB, "capture_ref", &capture).await,
        1
    );
    into_the_past(pool, &slot, 30).await;
    assert_eq!(
        run_due(pool, engine::ENDED_JOB, "capture_ref", &capture).await,
        1
    );

    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let disputed =
        service::dispute_release(&mut tx, &slot, &cast.buyer, None, OffsetDateTime::now_utc())
            .await
            .expect("a refusal");
    apply(&mut tx, &disputed.effects).await;
    let resolved = service::resolve_dispute(&mut tx, &slot, true, OffsetDateTime::now_utc())
        .await
        .expect("upheld");
    apply(&mut tx, &resolved.effects).await;
    let pending = store::lock_slot(&mut tx, &slot)
        .await
        .expect("read")
        .expect("the slot");
    let refund = engine::resolution_refund_money(&pending.pending).movement_key();
    publish_refund_facts(
        &mut tx,
        &resolved.effects,
        &refund,
        &[REFUND_STARTED, REFUND_SETTLED],
    )
    .await;
    tx.commit().await.expect("commit");

    exchange(pool, &capture, &slot).await;
    reveal(pool, cast, &slot).await;
    slot
}

/// Publishes refund facts for the refund `effects` booked, exactly as the rail dispatcher does:
/// the sale it returns read back from its originating command, the payer's copy and the seller's.
/// (`crates/integration-tests/tests/money_events.rs` drives the dispatcher itself.)
async fn publish_refund_facts(
    tx: &mut sqlx::PgConnection,
    effects: &ever_now_plugin_api::Effects,
    movement: &str,
    kinds: &[&'static str],
) {
    let command = effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            ever_now_plugin_api::Effect::Money(
                command @ ever_now_core::MoneyCommand::Refund { .. },
            ) => Some(command.clone()),
            _ => None,
        })
        .expect("the decision booked a refund");
    let sale = ever_now_worker::refund_events::refunded_sale(tx, AUCTION.id.as_str(), &command)
        .await
        .expect("the sale it returns")
        .expect("a refund of a sold slot names it");
    let (payer, amount, currency) =
        ever_now_worker::refund_events::refund_party(&command).expect("a refund's payer");
    for kind in kinds {
        ever_now_worker::refund_events::publish_refund(
            tx,
            kind,
            movement,
            &payer,
            amount,
            currency,
            Some(&sale),
        )
        .await
        .expect("a refund fact");
    }
}

/// The capture's rail call, succeeded — the fact the settlement pass waits for. Recorded here
/// because the applier books the movement and the worker's dispatcher (not run here) makes the call.
async fn capture_landed(pool: &PgPool, capture: &str) {
    let key = engine::capture_movement_key(capture);
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key)
         VALUES ($1, 0, $2, 'capture', 'fake', 'auction', '{}'::jsonb, 'succeeded', $2)
         ON CONFLICT (movement_key) DO UPDATE SET state = 'succeeded'",
    )
    .bind(&key)
    .bind(Ulid::new().to_string())
    .execute(pool)
    .await
    .expect("the capture lands");
}

/// The capture succeeds at the rail, and the settlement pass opens the contact exchange.
async fn exchange(pool: &PgPool, capture: &str, slot: &str) {
    capture_landed(pool, capture).await;
    let mut conn = pool.acquire().await.expect("connection");
    // A shared database may hold older captured sales; each pass takes a batch, oldest first.
    for _ in 0..20 {
        settlement::settlement_pass(&mut conn, OffsetDateTime::now_utc(), 500)
            .await
            .expect("a settlement pass");
        if settlement::contact_exchanged_at(&mut conn, slot)
            .await
            .expect("read")
            .is_some()
        {
            return;
        }
    }
    panic!("the contact exchange never reached {slot}");
}

/// Both parties review; the second completes the pair and reveals it.
async fn reveal(pool: &PgPool, cast: &Cast, slot: &str) {
    use ever_now_plugin_feedback::{BlockFacts, FeedbackPolicy, MANIFEST, Submission, submit};
    let facts = BlockFacts {
        block_id: slot.to_owned(),
        seller: cast.team.clone(),
        buyer: cast.buyer.clone(),
        tag: String::new(),
        ended_at: OffsetDateTime::now_utc() - Duration::minutes(30),
        counts: true,
        no_weight_reason: None,
    };
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    for author in [&cast.buyer, &cast.team] {
        let submitted = submit(
            &mut tx,
            &facts,
            &Submission {
                author: author.clone(),
                rating: 5,
                comment: String::new(),
            },
            OffsetDateTime::now_utc(),
            &FeedbackPolicy::defaults(),
        )
        .await
        .expect("a review");
        ever_now_plugin_host::apply(
            &mut tx,
            MANIFEST.id,
            MANIFEST.capabilities,
            &MoneyScope::launch_defaults(),
            &submitted.effects,
        )
        .await
        .expect("apply");
    }
    tx.commit().await.expect("commit");
}

/// The team's next round: a leader, a displacement, an extension in the quiet period, the worker's
/// close, then the round after it lapsing. Returns the slot the close sold.
async fn the_team_s_auction(pool: &PgPool, cast: &Cast) -> String {
    let now = OffsetDateTime::now_utc();
    let lead = bid(pool, &cast.team, &cast.rival, 6_500, &handle("r"), now).await;
    assert_eq!(lead["outcome"], "leading", "{lead}");
    let close: OffsetDateTime = sqlx::query_scalar(
        "SELECT scheduled_close FROM p_auction.round WHERE seller = $1 AND status = 'open'",
    )
    .bind(&cast.team)
    .fetch_one(pool)
    .await
    .expect("an open round");
    // Inside the quiet period: the close moves, and the displaced rival's hold is released. A bid
    // into a round is judged by the database's clock (spec 033), so the close is
    // moved to a minute from now rather than the bid being handed a clock a minute before it.
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() + interval '1 minute'
          WHERE seller = $1 AND status = 'open' AND scheduled_close = $2",
    )
    .bind(&cast.team)
    .bind(close)
    .execute(pool)
    .await
    .expect("the close a minute away");
    let late = bid(pool, &cast.team, &cast.buyer, 8_000, &handle("b"), now).await;
    assert_eq!(late["outcome"], "leading", "{late}");

    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&cast.team)
    .execute(pool)
    .await
    .expect("make the close due");
    assert_eq!(
        run_due(pool, engine::CLOSE_JOB, "seller", &cast.team).await,
        1
    );
    let sold: String = sqlx::query_scalar(
        "SELECT id FROM p_auction.slot WHERE seller = $1 AND round_id IS NOT NULL",
    )
    .bind(&cast.team)
    .fetch_one(pool)
    .await
    .expect("the close sold a slot");

    // A duplicate delivery of the close job: the round it was for is settled and the next one is
    // not due, so nothing is published (A2's control for the auction lane).
    sqlx::query(
        "INSERT INTO ever_now_job (kind, payload, run_at) VALUES ($1, jsonb_build_object('seller', $2::TEXT), now())",
    )
    .bind(engine::CLOSE_JOB)
    .bind(&cast.team)
    .execute(pool)
    .await
    .expect("a duplicate close");
    run_due(pool, engine::CLOSE_JOB, "seller", &cast.team).await;

    // The round after it, closed with nobody bidding.
    sqlx::query(
        "UPDATE p_auction.round SET scheduled_close = now() - interval '1 minute'
          WHERE seller = $1 AND status = 'open'",
    )
    .bind(&cast.team)
    .execute(pool)
    .await
    .expect("make the next close due");
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let lapsed = service::close_due(&mut tx, &cast.team, None)
        .await
        .expect("a close")
        .into_placed()
        .expect("the round was due");
    assert_eq!(lapsed.response["outcome"], "lapsed", "{}", lapsed.response);
    apply(&mut tx, &lapsed.effects).await;
    tx.commit().await.expect("commit");
    sold
}

/// The agent's block, cancelled before it starts — and its start job, run afterwards, announcing
/// nothing (FR-012's control). The cancellation's refund is the one that fails at the rail.
async fn the_agent_s_cancelled_block(pool: &PgPool, cast: &Cast) -> String {
    let won = bid(
        pool,
        &cast.agent,
        &cast.buyer,
        6_000,
        &handle("k"),
        OffsetDateTime::now_utc(),
    )
    .await;
    assert_eq!(won["outcome"], "won", "{won}");
    let slot = won["slot_id"].as_str().expect("a slot").to_owned();
    let capture = capture_of(pool, &slot).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let cancelled = service::cancel_before_start(&mut tx, &slot, &cast.buyer)
        .await
        .expect("cancelled before its start");
    apply(&mut tx, &cancelled.effects).await;
    let pending = store::lock_slot(&mut tx, &slot)
        .await
        .expect("read")
        .expect("the slot");
    let refund = engine::cancellation_refund_money(&pending.pending).movement_key();
    publish_refund_facts(&mut tx, &cancelled.effects, &refund, &[REFUND_FAILED]).await;
    tx.commit().await.expect("commit");

    into_the_past(pool, &slot, 0).await;
    assert_eq!(
        run_due(pool, engine::STARTED_JOB, "capture_ref", &capture).await,
        1,
        "the start job completes — and must announce nothing"
    );
    slot
}

/// The third account's block, confirmed by the buyer once it has ended.
async fn the_confirmed_block(pool: &PgPool, cast: &Cast) -> String {
    let won = bid(
        pool,
        &cast.third,
        &cast.buyer,
        6_000,
        &handle("k"),
        OffsetDateTime::now_utc(),
    )
    .await;
    let slot = won["slot_id"].as_str().expect("a slot").to_owned();
    into_the_past(pool, &slot, 10).await;
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let confirmed =
        service::confirm_release(&mut tx, &slot, &cast.buyer, OffsetDateTime::now_utc())
            .await
            .expect("confirmed");
    apply(&mut tx, &confirmed.effects).await;
    // Its transfer, as the dispatcher announces one the rail accepted (the dispatcher itself is
    // `money_events.rs`'s): the account is the workspace's, so the payout is the workspace's.
    let capture: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(&slot)
            .fetch_one(&mut *tx)
            .await
            .expect("the capture");
    let payout = ever_now_worker::payout_events::transferred(
        &mut tx,
        AUCTION.id.as_str(),
        0,
        &MoneyScope::launch_defaults().platform_entity,
        &ever_now_core::MoneyCommand::Transfer {
            payee: cast.third.clone(),
            amount: usd(5_400),
            source_capture: capture,
            idempotency_key: format!("transfer:{slot}"),
        },
    )
    .await
    .expect("the payout")
    .expect("a transfer to an account");
    ever_now_worker::payout_events::publish(&mut tx, &payout)
        .await
        .expect("payout.paid");
    tx.commit().await.expect("commit");
    slot
}

/// A rank claim on the team's own topic, and an activation on a fresh account's. Returns that
/// account's id.
async fn a_claim_and_an_activation(pool: &PgPool, cast: &Cast) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let claimed = ever_now_plugin_ranks::place_claim(
        &mut tx,
        &ever_now_plugin_ranks::ClaimRequest {
            seller: cast.team.clone(),
            payer: cast.buyer.clone(),
            tag: handle("ctag"),
            locale: String::new(),
            market: "team".to_owned(),
            amount: usd(500),
            idempotency_key: handle("claim"),
            rail_ref: None,
        },
        OffsetDateTime::now_utc(),
        &ever_now_plugin_ranks::RankPolicy::defaults(),
    )
    .await
    .expect("a claim");
    ever_now_plugin_host::apply(
        &mut tx,
        ever_now_plugin_ranks::MANIFEST.id,
        ever_now_plugin_ranks::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &claimed.effects,
    )
    .await
    .expect("apply the claim");
    let fresh = person(&mut tx, "fresh", None).await.id;
    let activated =
        ever_now_plugin_activation::activate(&ever_now_plugin_activation::ActivationRequest {
            account: fresh.clone(),
            charged: usd(500),
            idempotency_key: handle("act"),
            rail_ref: "fake-catalogue-ref".to_owned(),
        });
    ever_now_plugin_host::apply(
        &mut tx,
        ever_now_plugin_activation::MANIFEST.id,
        ever_now_plugin_activation::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &activated,
    )
    .await
    .expect("apply the activation");
    tx.commit().await.expect("commit");
    fresh
}

/// Three applications to the team: one approved and never paid, one declined, one nobody decided.
/// Filled and applied as the API's routes and the worker's timer do.
async fn three_trials(pool: &PgPool, cast: &Cast) {
    let now = OffsetDateTime::now_utc();
    let policy = trials::TrialPolicy::defaults();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let seller = trials::Seller {
        handle: cast.team.clone(),
        workspace_id: Some(cast.workspace.clone()),
    };
    let mut sent = Vec::new();
    for buyer in [&cast.buyer, &cast.rival, &cast.third] {
        let new = trials::NewApplication {
            seller: seller.clone(),
            buyer_account: buyer.clone(),
            work_email: format!("ana@{}.example", handle("acme")),
            answers: trials::Answers {
                company: Some("Acme".to_owned()),
                website: Some("https://acme.example.test".to_owned()),
                repo_urls: vec!["https://code.example.test/app".to_owned()],
                tools: vec!["rust".to_owned()],
                what_they_want_to_do: "Port our billing worker.".to_owned(),
                requested_members: None,
            },
            hours: 4,
            proposed_start: Some(now),
        };
        let applied = trials::apply(&mut tx, &new, &policy, now)
            .await
            .expect("storage")
            .expect("accepted");
        apply_trial(&mut tx, applied.effects).await;
        sent.push(applied.application);
    }
    let approved = trials::approve(
        &mut tx,
        &sent[0],
        &seller,
        trials::Grant {
            start: trials::Start::Queue { at: now },
            over_time: false,
        },
        trials::DecidedBy::WorkspaceApi,
        &policy,
        now,
    )
    .await
    .expect("approved");
    apply_trial(&mut tx, approved.effects).await;
    let declined = trials::decline(
        &mut tx,
        &sent[1],
        Some("We are fully booked this month."),
        trials::DecidedBy::Console,
        now,
    )
    .await
    .expect("storage")
    .expect("declined");
    apply_trial(&mut tx, declined.effects).await;
    sqlx::query(
        "UPDATE p_trials.application
            SET decide_by = $2, pay_by = CASE WHEN pay_by IS NULL THEN NULL ELSE $2 END
          WHERE id = ANY($1)",
    )
    .bind(vec![sent[0].id.clone(), sent[2].id.clone()])
    .bind(now - Duration::minutes(1))
    .execute(&mut *tx)
    .await
    .expect("both deadlines passed");
    for application in [&sent[0], &sent[2]] {
        let trials::Expiry::Due(expired) = trials::expire_due(&mut tx, &application.id)
            .await
            .expect("storage")
        else {
            panic!("the deadline has passed");
        };
        apply_trial(&mut tx, expired.effects).await;
    }
    tx.commit().await.expect("commit");
}

async fn apply_trial(tx: &mut sqlx::PgConnection, effects: ever_now_plugin_api::Effects) {
    let effects = ever_now_checkout::sale_facts::fill(tx, effects)
        .await
        .expect("the seller's facts");
    ever_now_plugin_host::apply(
        tx,
        trials::MANIFEST.id,
        trials::MANIFEST.capabilities,
        &MoneyScope::launch_defaults(),
        &effects,
    )
    .await
    .expect("apply the trial's effects");
}

/// An hour the team worked beyond anything it had sold: accepted, announced, and paid nothing.
async fn a_usage_report(pool: &PgPool, cast: &Cast) {
    let instance = pools::Share {
        by: pools::By::Instance,
        name: "instance-1".to_owned(),
        minutes: 60,
    };
    let report = pools::Report {
        idempotency_key: handle("report"),
        fingerprint: "a-body".to_owned(),
        engagement_ref: handle("engagement"),
        profile_handle: cast.team.clone(),
        billing_day: time::macros::date!(2027 - 01 - 04),
        billing_tz: "UTC".to_owned(),
        finality: pools::Finality::Final,
        version: 1,
        previous_minutes: 0,
        minutes: 60,
        unit: pools::Unit::Instance,
        by_instance: vec![instance],
        by_member: Vec::new(),
        drawn_from: Vec::new(),
        trial_minutes: 0,
        overage_minutes: 60,
        work_summary: Some("Ported the billing worker.".to_owned()),
    };
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let handles = [cast.team.clone()];
    let taken = pools::take_report(&mut tx, &cast.workspace, &handles, &report)
        .await
        .expect("storage")
        .expect("accepted");
    apply(&mut tx, &taken.effects).await;
    tx.commit().await.expect("commit");
}

/// Every row validates against its catalogued schema in strict mode and carries its version.
fn validate_every_row(rows: &[(String, String, Value)]) -> BTreeMap<String, Value> {
    let mut first: BTreeMap<String, Value> = BTreeMap::new();
    for (topic, event_type, data) in rows {
        let entry = catalogue::entry(event_type)
            .unwrap_or_else(|| panic!("`{event_type}` on {topic} is not catalogued"));
        assert!(
            entry
                .families
                .iter()
                .any(|family| topic.starts_with(family.prefix())),
            "`{event_type}` was written on {topic}, a family its entry does not list"
        );
        assert_eq!(
            data["schema_version"],
            json!(entry.latest),
            "`{event_type}` carries no or the wrong schema_version: {data}"
        );
        let schema = event_schema::load(event_type, entry.latest).expect("its schema");
        let problems = event_schema::validate(&schema, data, true);
        assert!(
            problems.is_empty(),
            "`{event_type}` on {topic}: {problems:?}\n{data}"
        );
        first
            .entry(event_type.clone())
            .or_insert_with(|| data.clone());
    }
    first
}

/// `EVER_NOW_RECORD_EVENT_FIXTURES=1`: the rows just validated become the recorded fixtures.
fn record(first: &BTreeMap<String, Value>) {
    if std::env::var_os("EVER_NOW_RECORD_EVENT_FIXTURES").is_none() {
        return;
    }
    let dir = event_schema::dir().join("fixtures");
    std::fs::create_dir_all(&dir).expect("the fixtures directory");
    for (event_type, data) in first {
        let version = catalogue::entry(event_type).expect("catalogued").latest;
        let text = serde_json::to_string_pretty(data).expect("serialises");
        std::fs::write(
            dir.join(format!("{event_type}.v{version}.valid.json")),
            format!("{text}\n"),
        )
        .expect("writable");
    }
}

#[tokio::test]
async fn every_event_the_sale_lifecycle_writes_is_catalogued_and_in_its_schema() {
    let Some(pool) = pool().await else { return };
    let start = Ulid::new().to_string();
    let cast = cast(&pool).await;
    for (seller, lead) in [
        (&cast.team, Duration::ZERO),
        (&cast.agent, Duration::hours(1)),
        (&cast.third, Duration::ZERO),
    ] {
        list(&pool, seller, lead).await;
    }
    let first_sale = the_team_s_first_sale(&pool, &cast).await;
    let auction_sale = the_team_s_auction(&pool, &cast).await;
    let cancelled = the_agent_s_cancelled_block(&pool, &cast).await;
    let confirmed = the_confirmed_block(&pool, &cast).await;
    let fresh = a_claim_and_an_activation(&pool, &cast).await;
    three_trials(&pool, &cast).await;
    a_usage_report(&pool, &cast).await;

    let topics: Vec<String> = vec![
        format!("seller/{}", cast.team),
        format!("seller/{}", cast.agent),
        format!("seller/{}", cast.third),
        format!("money/{}", cast.buyer),
        format!("money/{}", cast.rival),
        format!("account/{fresh}"),
        format!("workspace/{}", cast.workspace),
    ];
    let written = rows(&pool, &start, &topics).await;
    let first = validate_every_row(&written);
    record(&first);

    // The run reached every catalogued type it can — or the validation above proved less than it
    // says. A type pending its emitter cannot be written yet.
    let seen: BTreeSet<&str> = first.keys().map(String::as_str).collect();
    let all: BTreeSet<&str> = CATALOGUE
        .iter()
        .map(|entry| entry.event_type)
        .filter(|event_type| !pending().contains(event_type))
        .collect();
    assert_eq!(
        seen, all,
        "the lifecycle did not write every catalogued type"
    );

    assert_the_sales(
        &written,
        &cast,
        &first_sale,
        &auction_sale,
        &cancelled,
        &confirmed,
    );
    assert_the_trials(&written, &cast);
    assert_complete(&pool, &start, &topics, &cast).await;
}

/// The trial events name the seller with the same facts a sale does, and an expiry says why.
fn assert_the_trials(written: &[(String, String, Value)], cast: &Cast) {
    let of = |event_type: &str| -> Vec<&Value> {
        written
            .iter()
            .filter(|(_, kind, _)| kind == event_type)
            .map(|(_, _, data)| data)
            .collect()
    };
    let applied = of(TRIAL_APPLIED);
    assert_eq!(applied.len(), 3, "{applied:?}");
    assert_eq!(applied[0]["workspace_id"], json!(cast.workspace));
    assert_eq!(applied[0]["kind"], "team");
    assert_eq!(applied[0]["provider_ref"], "provider-ref-1");
    assert_eq!(applied[0]["ever_ops_link"]["ref"], "team-ref-1");
    assert_eq!(applied[0]["fee"], Value::Null, "nothing is frozen yet");
    let approved = of(TRIAL_APPROVED);
    assert_eq!(approved.len(), 1, "{approved:?}");
    assert_eq!(approved[0]["fee"]["amount_minor"], 900);
    assert_eq!(approved[0]["decided_by"], "workspace_api");
    let declined = of(TRIAL_DECLINED);
    assert_eq!(declined.len(), 1, "{declined:?}");
    assert_eq!(declined[0]["reason"], "We are fully booked this month.");
    let reasons: BTreeSet<&str> = of(TRIAL_EXPIRED)
        .iter()
        .filter_map(|data| data["reason"].as_str())
        .collect();
    assert_eq!(
        reasons,
        BTreeSet::from(["not decided in time", "not paid in time"])
    );
}

/// A2 for the auction lane and the composed facts on both lanes; FR-012's control.
fn assert_the_sales(
    written: &[(String, String, Value)],
    cast: &Cast,
    first_sale: &str,
    auction_sale: &str,
    cancelled: &str,
    confirmed: &str,
) {
    let of = |event_type: &str| -> Vec<&Value> {
        written
            .iter()
            .filter(|(_, kind, _)| kind == event_type)
            .map(|(_, _, data)| data)
            .collect()
    };
    let won = of(engine::SLOT_WON);
    let sale = |slot: &str| -> Vec<&&Value> {
        won.iter().filter(|data| data["slot_id"] == slot).collect()
    };
    let buy_now = sale(first_sale);
    assert_eq!(buy_now.len(), 1, "one time.slot_won per buy-now: {won:?}");
    assert_eq!(buy_now[0]["sale_type"], "buy_now");
    assert_eq!(buy_now[0]["kind"], "team");
    assert_eq!(buy_now[0]["team_id"], json!(cast.team));
    assert_eq!(buy_now[0]["members"][0]["kind"], "human");
    assert_eq!(buy_now[0]["workspace_id"], json!(cast.workspace));
    assert_eq!(buy_now[0]["managed_by"], "ever-ops");
    assert_eq!(buy_now[0]["provider_ref"], "provider-ref-1");
    assert_eq!(buy_now[0]["ever_ops_link"]["ref"], "team-ref-1");
    // Nobody is named to the seller before the capture — the handle is null at
    // sale, and the exchange event carries it (the control, below).
    assert_eq!(
        buy_now[0]["buyer_handle"],
        Value::Null,
        "named before the capture"
    );
    let exchanged = of(engine::CONTACT_EXCHANGE_READY);
    assert_eq!(exchanged.len(), 1, "{exchanged:?}");
    assert_eq!(exchanged[0]["slot_id"], json!(first_sale));
    assert_eq!(exchanged[0]["buyer_handle"], json!(cast.buyer_handle));
    assert_eq!(
        buy_now[0]["first_purchase"], true,
        "the buyer's first sale from this workspace"
    );
    assert_eq!(
        buy_now[0]["price"]["seller_fee_minor"],
        Value::Null,
        "fixed at settlement (D115)"
    );
    assert_eq!(buy_now[0]["scheduled_start"], buy_now[0]["slot"]["start"]);

    let closed = sale(auction_sale);
    assert_eq!(
        closed.len(),
        1,
        "one time.slot_won per close, and none for its duplicate: {won:?}"
    );
    assert_eq!(closed[0]["sale_type"], "auction");
    assert_eq!(closed[0]["starts_kind"], "auction_slot");
    assert!(closed[0]["auction"].is_string(), "{}", closed[0]);
    assert_eq!(
        closed[0]["workspace_id"],
        json!(cast.workspace),
        "the worker filled the facts"
    );
    // The buyer's only earlier sale from this workspace was refunded (the
    // refusal upheld), and a refunded sale is not a purchase the buyer made.
    assert_eq!(
        closed[0]["first_purchase"], true,
        "a refunded earlier sale counted as a purchase"
    );
    // The control: the confirmed block comes after the close's sale, which stands.
    let third = sale(confirmed);
    assert_eq!(third.len(), 1, "{won:?}");
    assert_eq!(
        third[0]["first_purchase"], false,
        "the close's sale stands, so this is not a first purchase"
    );
    assert_eq!(closed[0]["scheduled_start"], closed[0]["slot"]["start"]);

    // FR-012: the start of every block that started — and not of the one cancelled before it.
    let started = of(engine::SLOT_STARTED);
    assert!(
        started.iter().any(|data| data["slot_id"] == first_sale),
        "{started:?}"
    );
    assert!(
        !started.iter().any(|data| data["slot_id"] == cancelled),
        "a block cancelled before its start announced a start: {started:?}"
    );
    assert_eq!(started[0]["workspace_id"], json!(cast.workspace));
    assert_eq!(started[0]["managed_by"], "ever-ops");

    // FR-015: the close raised the floor to the winning bid (D9) — one listing change, from the
    // engine, naming what moved and carrying the listing as it now stands.
    let listed = of(LISTING_UPDATED);
    let ratchet: Vec<&&Value> = listed
        .iter()
        .filter(|data| data["seller"] == json!(cast.team) && data["source"] == "engine")
        .collect();
    assert_eq!(
        ratchet.len(),
        1,
        "one change for the close's ratchet: {listed:?}"
    );
    assert_eq!(ratchet[0]["listing"]["floor_minor"], 8_000);
    assert_eq!(ratchet[0]["changed"], json!(["floor_minor"]));
    assert_eq!(
        ratchet[0]["workspace_id"],
        json!(cast.workspace),
        "the worker filled it"
    );

    // D86: no row carries anybody's e-mail.
    for (_, kind, data) in written {
        assert!(
            !data.to_string().contains("@example.test"),
            "`{kind}` carries an e-mail: {data}"
        );
    }
}

/// A9: the completeness check finds nothing in what the lifecycle wrote, and finds the type a dirty
/// fixture plants — while a registered type planted the same way passes.
async fn assert_complete(pool: &PgPool, start: &str, topics: &[String], cast: &Cast) {
    let mut conn = pool.acquire().await.expect("connection");
    let clean = catalogue::unregistered(&mut conn, start, topics)
        .await
        .expect("the check");
    assert!(
        clean.is_empty(),
        "the lifecycle wrote a type nobody catalogued: {clean:?}"
    );

    let mut tx = conn.begin().await.expect("begin");
    let topic = format!("seller/{}", cast.team);
    for event_type in ["nobody.registered", engine::AUCTION_LAPSED] {
        OutboxWriter::append(
            &mut tx,
            &PendingEvent::new(topic.clone(), event_type, json!({ "seller": cast.team })),
        )
        .await
        .expect("a planted row");
    }
    // Spec 041's `gauzy.needs_credentials` is written on `gauzy/{connection}`, a topic no endpoint
    // can own: it is not the catalogue's to describe, and the check must not name it even when asked
    // about its topic.
    let gauzy = format!("gauzy/{}", Ulid::new());
    OutboxWriter::append(
        &mut tx,
        &PendingEvent::new(
            gauzy.clone(),
            ever_now_plugin_gauzy::writer::NEEDS_CREDENTIALS,
            json!({ "connection": "c" }),
        ),
    )
    .await
    .expect("a Gauzy row");
    tx.commit().await.expect("commit");
    let mut asked: Vec<String> = topics.to_vec();
    asked.push(gauzy);
    let dirty = catalogue::unregistered(&mut conn, start, &asked)
        .await
        .expect("the check");
    let named: Vec<&str> = dirty.iter().map(|row| row.event_type.as_str()).collect();
    assert_eq!(
        named,
        vec!["nobody.registered"],
        "the dirty fixture must be named, and only it"
    );
    assert_eq!(dirty[0].topic, topic);
}

/// A slot sold by `seller` to `buyer`, written in `tx` and not committed by this helper.
async fn slot_row(tx: &mut sqlx::PgConnection, seller: &str, buyer: &str) -> String {
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, charged_minor, capture_ref, currency, start_at,
              end_at, status)
         VALUES ($1, $2, $3, 6000, 6300, $4, 'USD', now() + interval '1 hour',
                 now() + interval '2 hours', 'scheduled')",
    )
    .bind(&id)
    .bind(seller)
    .bind(buyer)
    .bind(handle("cap"))
    .execute(&mut *tx)
    .await
    .expect("a slot");
    id
}

/// The sale event `fill` composes for that slot: only the fields it reads.
fn sold(seller: &str, buyer: &str, slot: &str) -> ever_now_plugin_api::Effects {
    ever_now_plugin_api::Effects::none().event(PendingEvent::new(
        format!("seller/{seller}"),
        engine::SLOT_WON,
        json!({ "seller": seller, "buyer": buyer, "slot_id": slot }),
    ))
}

fn first_purchase(effects: &ever_now_plugin_api::Effects) -> Value {
    match effects.as_slice() {
        [ever_now_plugin_api::Effect::Event(event)] => event.data["first_purchase"].clone(),
        other => panic!("one event expected: {other:?}"),
    }
}

/// Two first purchases by one buyer from two accounts of one workspace, in
/// flight at once, cannot both say `true`. The second waits on the first (an advisory lock per
/// workspace and buyer, held to the end of the sale's transaction) and then sees its sale. The
/// control is the wait itself: without the lock the second returns at once, and `true`.
#[tokio::test]
async fn two_first_purchases_from_one_workspace_at_once_are_not_both_first() {
    let Some(pool) = pool().await else { return };
    let cast = cast(&pool).await;
    for seller in [&cast.agent, &cast.third] {
        list(&pool, seller, Duration::ZERO).await;
    }
    let buyer = {
        let mut conn = pool.acquire().await.expect("connection");
        let mut tx = conn.begin().await.expect("begin");
        let id = person(&mut tx, "racer", None).await.id;
        tx.commit().await.expect("commit");
        id
    };

    let mut first = pool.begin().await.expect("begin");
    let one = slot_row(&mut first, &cast.agent, &buyer).await;
    let filled = ever_now_checkout::sale_facts::fill(&mut first, sold(&cast.agent, &buyer, &one))
        .await
        .expect("the first sale's facts");
    assert_eq!(first_purchase(&filled), json!(true));

    let (third, racer) = (cast.third.clone(), buyer.clone());
    let pool2 = pool.clone();
    let second = tokio::spawn(async move {
        let mut tx = pool2.begin().await.expect("begin");
        let two = slot_row(&mut tx, &third, &racer).await;
        let filled = ever_now_checkout::sale_facts::fill(&mut tx, sold(&third, &racer, &two))
            .await
            .expect("the second sale's facts");
        tx.rollback().await.expect("rollback");
        first_purchase(&filled)
    });
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    assert!(
        !second.is_finished(),
        "the second sale's facts were composed while the first sale was still in flight"
    );
    first.commit().await.expect("the first sale commits");
    assert_eq!(
        second.await.expect("the second sale"),
        json!(false),
        "the second sale, composed after the first committed, must see it"
    );
}
