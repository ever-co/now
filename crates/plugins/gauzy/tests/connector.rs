// SPDX-License-Identifier: Apache-2.0
//! The Gauzy connector on real Postgres, writing to the in-process fake Gauzy (spec 041 A1–A8).
//!
//! # Where each acceptance row lives
//!
//! A1–A6 and A8's state half are here, each with the known-good control the spec's table names.
//! A7 is here at the plugin's edge and again at the route (`crates/api/tests/gauzy.rs`); A9 and the
//! credential refusals are route properties and live there too; A8's mail and the real auction slot
//! (a v1 `time.slot_ended` resolved by its sale, through the worker's lookup) are in
//! `crates/integration-tests/tests/gauzy_connector.rs`, the crate that may see every plugin.
//!
//! # The slot source only, and what that means for the usage-shaped rows
//!
//! `usage.accepted` is the auction plugin's (Feature 039), so no test here feeds one through the
//! outbox (`crates/integration-tests/tests/minute_pools.rs` does, from a real report). A3, A5 and the non-zero half of A4 need records with versions and laid-out
//! minutes, which are usage-shaped: they enter through `store::upsert_draft` — the call the intake
//! makes for `usage.accepted` — from `record::usage_drafts`. What they hold is the writer, the
//! version rule and the layout, which are the same code whichever source built the record.
//!
//! # Slots without the auction plugin
//!
//! This crate may not depend on the auction plugin (no sibling edges), so the slots are a fake
//! [`SlotLookup`] — one table shared by the file, because the outbox pass is global: one test's pass
//! may consume another test's event, and must find its slot when it does. The file also serialises
//! itself ([`ONE_PASS`]), so a request-log assertion is never about a neighbour's pass.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};

use ever_now_core::Result;
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_gauzy_client::fake::{FakeConfig, FakeGauzy, FakeLog, Injected};
use ever_now_gauzy_client::{Client, Reach, Secret, TimeLogInput, Transport};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_gauzy::connect::{ConnectError, ConnectRequest, connect as gauzy_connect};
use ever_now_plugin_gauzy::intake::{SlotLookup, hold_pass, intake_pass};
use ever_now_plugin_gauzy::record::{SlotFacts, UsageAccepted, WorkerKind};
use ever_now_plugin_gauzy::store::{self, Connection, Mapping, Owner};
use ever_now_plugin_gauzy::writer::{Context, WriteReport, write_pass};
use ever_now_plugin_gauzy::{CredentialKey, Keys, MIGRATIONS};
use serde_json::{Value, json};
use sqlx::{PgConnection, Row as _};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what reaches a seller's \
             Gauzy, once, is a property of real Postgres and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_gauzy",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("gauzy migrations");
    Some(pool)
}

/// One test at a time: the outbox pass is global, and a request log is only evidence when no other
/// test's pass is writing beside it.
static ONE_PASS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The fake listens on loopback, so every test runs with the development reach — the door a test
/// or a local stack opens, and that the binaries refuse on a production posture.
fn transport() -> Transport {
    Transport::new(Reach::WITH_LOOPBACK).expect("a transport")
}

/// A writer context over the test key, with no access token kept yet.
fn context() -> Context {
    Context::new(Keys::single(key()), transport())
}

fn key() -> CredentialKey {
    use base64::Engine as _;
    CredentialKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([23_u8; 32]))
        .expect("a 32-byte key")
}

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The slots every test in this file sells, readable by any test's pass.
#[derive(Default)]
struct Slots {
    by_id: Mutex<HashMap<String, SlotFacts>>,
    sales: Mutex<HashMap<String, String>>,
}

static SLOTS: LazyLock<Slots> = LazyLock::new(Slots::default);

impl Slots {
    fn put(&self, facts: SlotFacts, sale: &str) {
        self.sales
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(sale.to_owned(), facts.slot_id.clone());
        self.by_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(facts.slot_id.clone(), facts);
    }

    fn set_state(&self, slot_id: &str, release_state: &str) {
        if let Some(facts) = self
            .by_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(slot_id)
        {
            release_state.clone_into(&mut facts.release_state);
        }
    }
}

struct Lookup;

#[async_trait::async_trait]
impl SlotLookup for Lookup {
    async fn by_id(&self, _conn: &mut PgConnection, slot_id: &str) -> Result<Option<SlotFacts>> {
        Ok(SLOTS
            .by_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(slot_id)
            .cloned())
    }

    async fn by_sale(&self, conn: &mut PgConnection, sale: &str) -> Result<Option<SlotFacts>> {
        let id = SLOTS
            .sales
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(sale)
            .cloned();
        match id {
            Some(id) => self.by_id(conn, &id).await,
            None => Ok(None),
        }
    }
}

/// A seller and the feed its time goes to.
struct Seller {
    handle: String,
    owner: Owner,
    /// The account id that "connects" (the workspace owner, or the seller).
    by: String,
}

/// A workspace that owns one seller account.
async fn workspace_seller(pool: &PgPool, label: &str) -> Seller {
    let owner_id = ulid::Ulid::new().to_string();
    let workspace_id = ulid::Ulid::new().to_string();
    let seller_id = ulid::Ulid::new().to_string();
    let handle = unique(label).to_lowercase();
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&owner_id)
        .bind(format!("{}@example.test", unique("owner")))
        .execute(pool)
        .await
        .expect("owner");
    sqlx::query(
        "INSERT INTO workspace (id, name, owner_account_id, platform_entity, tos_version,
                                tos_accepted_at)
         VALUES ($1, 'Gauzy test workspace', $2, 'ever-technologies-ltd', 'test', now())",
    )
    .bind(&workspace_id)
    .bind(&owner_id)
    .execute(pool)
    .await
    .expect("workspace");
    sqlx::query("INSERT INTO account (id, email, handle, workspace_id) VALUES ($1, NULL, $2, $3)")
        .bind(&seller_id)
        .bind(&handle)
        .bind(&workspace_id)
        .execute(pool)
        .await
        .expect("seller");
    Seller {
        handle,
        owner: Owner::Workspace(workspace_id),
        by: owner_id,
    }
}

const EMPLOYEE_A: &str = "00000000-0000-4000-8000-0000000000e1";
const EMPLOYEE_B: &str = "00000000-0000-4000-8000-0000000000e2";
const PROJECT: &str = "00000000-0000-4000-8000-0000000000p1";

/// The deployment's settings as the API holds them: the key, the development reach (the fake
/// listens on loopback), and a token cache and read cap of their own.
fn settings() -> ever_now_plugin_gauzy::Settings {
    ever_now_plugin_gauzy::Settings::new(Some(Keys::single(key())), Reach::WITH_LOOPBACK)
        .expect("settings")
}

async fn fake() -> FakeGauzy {
    FakeGauzy::start(FakeConfig::with_employees(&[EMPLOYEE_A, EMPLOYEE_B]))
        .await
        .expect("a fake Gauzy on loopback")
}

fn request(fake: &FakeGauzy) -> ConnectRequest {
    ConnectRequest {
        api_url: fake.url().to_owned(),
        tenant_id: fake.tenant_id(),
        organization_id: fake.organization_id(),
        default_project_id: Some(PROJECT.to_owned()),
        refresh_token: Secret::new(fake.refresh_token().expect("a token to paste")),
    }
}

async fn connected(pool: &PgPool, fake: &FakeGauzy, seller: &Seller) -> Connection {
    let mut conn = pool.acquire().await.expect("connection");
    let connected = gauzy_connect(
        &mut conn,
        Some(&key()),
        &transport(),
        &seller.owner,
        &request(fake),
        &seller.by,
    )
    .await
    .expect("the test call passes against the fake");
    assert_eq!(connected.connection.status, "active");
    assert_eq!(connected.employees.len(), 2);
    connected.connection
}

async fn map(pool: &PgPool, connection: &Connection, kind: WorkerKind, who: &str, employee: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    store::put_mapping(
        &mut conn,
        &connection.id,
        &Mapping {
            worker_kind: kind,
            worker_ref: who.to_owned(),
            employee_id: employee.to_owned(),
            project_id: None,
        },
    )
    .await
    .expect("mapping");
}

fn wire(at: OffsetDateTime) -> String {
    at.format(&Rfc3339).expect("formats")
}

/// A sold slot: registered with the fake lookup, and its `time.slot_ended` committed to the outbox
/// — v2 (with `slot_id`) or v1 (the sale only). The payload carries a buyer, as the real one does;
/// nothing it names may reach Gauzy.
async fn sell(
    pool: &PgPool,
    seller: &Seller,
    start: OffsetDateTime,
    end: OffsetDateTime,
    v2: bool,
) -> String {
    let slot_id = ulid::Ulid::new().to_string();
    let sale = unique("sale");
    SLOTS.put(
        SlotFacts {
            slot_id: slot_id.clone(),
            seller: seller.handle.clone(),
            start,
            end,
            release_state: "none".to_owned(),
            pool: false,
        },
        &sale,
    );
    let mut data = json!({
        "sale": sale,
        "slot": { "start": wire(start), "end": wire(end) },
        "seller": seller.handle,
        "buyer": BUYER,
        "charged_minor": 6_300,
        "currency": "USD",
        "escrow": false,
        "refusal_closes": wire(end + Duration::hours(2)),
    });
    if v2 {
        data["schema_version"] = json!(2);
        data["slot_id"] = json!(slot_id);
    }
    event(
        pool,
        &format!("seller/{}", seller.handle),
        "time.slot_ended",
        data,
    )
    .await;
    slot_id
}

/// The buyer every fixture names — the string that must appear in no Gauzy field and no record.
const BUYER: &str = "01BUYERWHOMUSTNEVERREACHGAUZY";

async fn event(pool: &PgPool, topic: &str, event_type: &str, data: Value) -> String {
    let id = ulid::Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
         VALUES ($1, $2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM ever_now_outbox WHERE topic = $2),
                 $3, $4)",
    )
    .bind(&id)
    .bind(topic)
    .bind(event_type)
    .bind(data)
    .execute(pool)
    .await
    .expect("outbox row");
    id
}

/// Intake, holds and writes, as one worker tick does — scoped to this test's connection, with a
/// writer context of its own (so no token is kept from an earlier tick).
async fn tick(pool: &PgPool, connection: &Connection, now: OffsetDateTime) -> WriteReport {
    tick_with(pool, &context(), connection, now).await
}

/// [`tick`] with a writer context that lives across ticks, as the worker's does.
async fn tick_with(
    pool: &PgPool,
    context: &Context,
    connection: &Connection,
    now: OffsetDateTime,
) -> WriteReport {
    let mut conn = pool.acquire().await.expect("connection");
    intake_pass(&mut conn, &Lookup, 100_000)
        .await
        .expect("intake");
    hold_pass(&mut conn, &Lookup, now, Some(&connection.id), 1_000)
        .await
        .expect("holds");
    drop(conn);
    write_pass(pool, context, now, Some(&[connection.id.as_str()]))
        .await
        .expect("writes")
}

/// The time-log writes the fake received (the refresh, and the reads — the existing-time listing
/// included — excluded).
fn writes(fake: &FakeGauzy) -> Vec<String> {
    fake.requests()
        .into_iter()
        .filter(|request| request.method != "GET")
        .filter(|request| request.target.starts_with("/api/timesheet/time-log"))
        .map(|request| format!("{} {}", request.method, request.target))
        .collect()
}

async fn states(pool: &PgPool, connection: &Connection) -> HashMap<String, i64> {
    sqlx::query(
        "SELECT state, COUNT(*) AS n FROM p_gauzy.record WHERE connection_id = $1 GROUP BY state",
    )
    .bind(&connection.id)
    .fetch_all(pool)
    .await
    .expect("states")
    .iter()
    .map(|row| (row.get::<String, _>("state"), row.get::<i64, _>("n")))
    .collect()
}

fn midnight(days_ago: i64) -> OffsetDateTime {
    let today = OffsetDateTime::now_utc().date();
    (today - Duration::days(days_ago)).midnight().assume_utc()
}

fn assert_disjoint(logs: &[FakeLog]) {
    for (i, a) in logs.iter().enumerate() {
        for b in &logs[i + 1..] {
            if a.employee_id == b.employee_id {
                assert!(
                    a.stopped_at <= b.started_at || b.stopped_at <= a.started_at,
                    "two logs of one employee overlap: {a:?} / {b:?}"
                );
            }
        }
    }
}

/// A1 — a week of sales appears once; the control is a second run that sends Gauzy nothing.
#[tokio::test]
async fn a_week_of_slots_is_written_once_and_a_second_run_writes_nothing() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "week").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;

    // Six days of a 09:00–11:00 block, and a seventh that runs 23:00 → 01:00 (two records). Mixed
    // v1 and v2 rows: v1 has no slot_id and is found by its sale.
    let mut slots = Vec::new();
    for day in 0..6 {
        let start = midnight(9 - day) + Duration::hours(9);
        slots.push(
            sell(
                &pool,
                &seller,
                start,
                start + Duration::hours(2),
                day % 2 == 0,
            )
            .await,
        );
    }
    let late = midnight(3) + Duration::hours(23);
    slots.push(sell(&pool, &seller, late, late + Duration::hours(2), false).await);

    let now = OffsetDateTime::now_utc();
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.created, 8, "{report:?}");
    let logs = fake.live_logs();
    assert_eq!(logs.len(), 8);
    for log in &logs {
        assert_eq!(log.employee_id, EMPLOYEE_A);
        assert_eq!(log.project_id.as_deref(), Some(PROJECT));
        assert_eq!(log.source, ever_now_gauzy_client::TIME_LOG_SOURCE);
        assert_eq!(log.log_type, "MANUAL");
        assert!(log.is_billable);
        assert_eq!(log.reason, "Ever Now sale");
        assert!(
            log.description
                .starts_with(&format!("Ever Now · @{} · slot ", seller.handle))
        );
        assert!(!log.description.contains(BUYER) && !log.reason.contains(BUYER));
    }
    let minutes: i64 = logs.iter().map(FakeLog::minutes).sum();
    assert_eq!(minutes, 7 * 120, "every sold minute, once");
    assert_disjoint(&logs);
    assert_eq!(states(&pool, &connection).await.get("written"), Some(&8));
    // No buyer in any stored column either (D86) — the dirty fixture's buyer is nowhere.
    let leaked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM p_gauzy.record r WHERE connection_id = $1 AND r::TEXT LIKE $2",
    )
    .bind(&connection.id)
    .bind(format!("%{BUYER}%"))
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(leaked, 0);

    // The control: the same events again (a replay of the outbox) and a second run.
    fake.clear_requests();
    for (n, slot) in slots.iter().enumerate() {
        let facts = SLOTS
            .by_id
            .lock()
            .unwrap()
            .get(slot)
            .cloned()
            .expect("slot");
        let data = json!({
            "schema_version": 2, "slot_id": slot, "sale": format!("replay-{n}"),
            "slot": { "start": wire(facts.start), "end": wire(facts.end) },
            "seller": seller.handle, "buyer": BUYER, "refusal_closes": wire(facts.end),
        });
        event(
            &pool,
            &format!("seller/{}", seller.handle),
            "time.slot_ended",
            data,
        )
        .await;
    }
    let again = tick(&pool, &connection, now + Duration::hours(1)).await;
    assert!(again.is_idle(), "{again:?}");
    assert!(fake.requests().is_empty(), "{:?}", fake.requests());
    assert_eq!(fake.live_logs().len(), 8);
}

/// A sale that crosses midnight UTC by seconds reaches Gauzy whole: the piece of 24 seconds, on
/// either side, is a log of its own. It used to be dropped, and the hour was logged as 59:36.
#[tokio::test]
async fn a_sale_that_crosses_midnight_by_seconds_is_logged_whole() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "seconds").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;

    let sliver = Duration::seconds(24);
    let after = midnight(4) - Duration::HOUR + sliver;
    let before = midnight(2) - sliver;
    for start in [after, before] {
        sell(&pool, &seller, start, start + Duration::HOUR, true).await;
    }

    let now = OffsetDateTime::now_utc();
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.created, 4, "{report:?}");
    let mut windows: Vec<_> = fake
        .live_logs()
        .iter()
        .map(|log| (log.started_at, log.stopped_at))
        .collect();
    windows.sort_unstable();
    assert_eq!(
        windows,
        [
            (after, midnight(4)),
            (midnight(4), midnight(4) + sliver),
            (before, midnight(2)),
            (midnight(2), before + Duration::HOUR),
        ]
    );
    assert_eq!(states(&pool, &connection).await.get("written"), Some(&4));
    // The minutes the seller's page shows add up to the two hours sold.
    let minutes: i64 =
        sqlx::query_scalar("SELECT SUM(minutes) FROM p_gauzy.record WHERE connection_id = $1")
            .bind(&connection.id)
            .fetch_one(&pool)
            .await
            .expect("minutes");
    assert_eq!(minutes, 120);

    // The control: a short record is not mistaken for one corrected to zero on the next pass.
    fake.clear_requests();
    let again = tick(&pool, &connection, now + Duration::hours(1)).await;
    assert!(again.is_idle(), "{again:?}");
    assert_eq!(fake.live_logs().len(), 4);
}

/// A2 — a duplicate delivery makes one log; the control removes the map entries and gets a
/// second create.
///
/// A second guard stands in front of the map: the employee's existing time is listed
/// before a write, and a log this connection does not recognise is never written over. So without
/// its map entry a SLOT record is held off as someone else's time (blocked), while a usage record —
/// which the layout places around obstacles — is created a second time beside its first log: two
/// logs for one record, which is exactly what the map exists to prevent.
#[tokio::test]
async fn a_duplicate_delivery_makes_one_log_and_the_map_is_what_prevents_a_second() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "dup").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let start = midnight(2) + Duration::hours(14);
    let slot = sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    // The same fact delivered twice: a second outbox row with the same body.
    let data = json!({
        "schema_version": 2, "slot_id": slot, "sale": "dup",
        "slot": { "start": wire(start), "end": wire(start + Duration::hours(1)) },
        "seller": seller.handle, "buyer": BUYER,
        "refusal_closes": wire(start + Duration::hours(3)),
    });
    event(
        &pool,
        &format!("seller/{}", seller.handle),
        "time.slot_ended",
        data,
    )
    .await;

    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-dup",
        EMPLOYEE_B,
    )
    .await;
    store_usage(&pool, &connection, &seller, &usage(1, 45, "inst-dup", 2)).await;
    let now = OffsetDateTime::now_utc();
    tick(&pool, &connection, now).await;
    assert_eq!(fake.logs().len(), 2, "one Gauzy log per fact");
    assert_eq!(writes(&fake).len(), 2);
    fake.clear_requests();
    assert!(
        tick(&pool, &connection, now).await.is_idle(),
        "the map stops a second create"
    );
    assert!(writes(&fake).is_empty());

    // The control: take the map entries away — what a writer without the lookup would see.
    sqlx::query(
        "UPDATE p_gauzy.record SET gauzy_time_log_id = NULL, state = 'pending', started_at = NULL,
                stopped_at = NULL, written_employee_id = NULL
          WHERE connection_id = $1",
    )
    .bind(&connection.id)
    .execute(&pool)
    .await
    .expect("forget the map entry");
    tick(&pool, &connection, now).await;
    let usage_logs = fake
        .live_logs()
        .into_iter()
        .filter(|log| log.employee_id == EMPLOYEE_B)
        .count();
    assert_eq!(
        usage_logs, 2,
        "without the map entry the usage record is created twice"
    );
    let slot_state: String = sqlx::query_scalar(
        "SELECT state FROM p_gauzy.record WHERE slot_id = $1 AND source = 'ever_now_slot'",
    )
    .bind(&slot)
    .fetch_one(&pool)
    .await
    .expect("state");
    assert_eq!(
        slot_state, "blocked_by_existing_time",
        "the slot is not written over its own log"
    );
    assert!(
        fake.logs().iter().all(|log| !log.lost && !log.cut),
        "nothing was erased"
    );
}

fn usage(version: i32, minutes: i32, instance: &str, day_ago: i64) -> UsageAccepted {
    usage_of("report-1", version, minutes, instance, day_ago)
}

fn usage_of(
    report: &str,
    version: i32,
    minutes: i32,
    instance: &str,
    day_ago: i64,
) -> UsageAccepted {
    UsageAccepted::parse(&json!({
        "report_id": report, "version": version, "minutes": minutes,
        "billing_day": (OffsetDateTime::now_utc().date() - Duration::days(day_ago)).to_string(),
        "billing_tz": "UTC", "engagement_ref": "eng-1",
        "by_instance": [{ "instance_ref": instance, "minutes": minutes }],
        "drawn_from": [{ "slot_id": "01POOLSLOT", "minutes": minutes }],
        "work_summary": "answered the support queue",
    }))
    .expect("a usage version")
}

async fn store_usage(
    pool: &PgPool,
    connection: &Connection,
    seller: &Seller,
    usage: &UsageAccepted,
) -> bool {
    let mut conn = pool.acquire().await.expect("connection");
    let owner_ref = match &seller.owner {
        Owner::Workspace(id) | Owner::Account(id) => id.clone(),
    };
    store::apply_usage(&mut conn, &connection.id, &owner_ref, &seller.handle, usage)
        .await
        .expect("apply")
        > 0
}

/// A3 — version 2 (120 → 138) updates the log in place; the control replays v1 and nothing moves.
#[tokio::test]
async fn a_higher_version_updates_the_log_and_a_replayed_lower_one_is_ignored() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "ver").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-a",
        EMPLOYEE_A,
    )
    .await;
    let now = OffsetDateTime::now_utc();

    assert!(store_usage(&pool, &connection, &seller, &usage(1, 120, "inst-a", 3)).await);
    tick(&pool, &connection, now).await;
    let first = fake.live_logs();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].minutes(), 120);
    assert_eq!(first[0].reason, "answered the support queue");

    fake.clear_requests();
    assert!(store_usage(&pool, &connection, &seller, &usage(2, 138, "inst-a", 3)).await);
    let report = tick(&pool, &connection, now).await;
    assert_eq!((report.updated, report.created), (1, 0), "{report:?}");
    assert_eq!(
        writes(&fake),
        vec![format!("PUT /api/timesheet/time-log/{}", first[0].id)]
    );
    let after = fake.live_logs();
    assert_eq!(after.len(), 1, "updated in place, not a second log");
    assert_eq!(
        (after[0].id.as_str(), after[0].minutes()),
        (first[0].id.as_str(), 138)
    );

    // The control: version 1 arriving after version 2 changes nothing, here or in Gauzy.
    fake.clear_requests();
    assert!(!store_usage(&pool, &connection, &seller, &usage(1, 120, "inst-a", 3)).await);
    assert!(tick(&pool, &connection, now).await.is_idle());
    assert!(writes(&fake).is_empty());
    assert_eq!(fake.live_logs()[0].minutes(), 138);
}

/// A4 — a refund after the record was written soft-deletes the log and records
/// `corrected_to_zero`; the control is a non-zero correction, which keeps its log.
#[tokio::test]
async fn a_correction_to_zero_soft_deletes_and_a_nonzero_one_keeps_the_log() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "zero").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-z",
        EMPLOYEE_B,
    )
    .await;
    let start = midnight(4) + Duration::hours(10);
    let slot = sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    store_usage(&pool, &connection, &seller, &usage(1, 120, "inst-z", 4)).await;
    let now = OffsetDateTime::now_utc();
    tick(&pool, &connection, now).await;
    assert_eq!(fake.live_logs().len(), 2);

    // The slot is refunded in full after its record reached Gauzy.
    event(
        &pool,
        &format!("seller/{}", seller.handle),
        "escrow.resolved",
        json!({ "schema_version": 2, "slot": slot, "slot_id": slot, "outcome": "refunded" }),
    )
    .await;
    // The control's correction, in the same pass: 120 → 100 minutes.
    store_usage(&pool, &connection, &seller, &usage(2, 100, "inst-z", 4)).await;
    let report = tick(&pool, &connection, now).await;
    assert_eq!((report.deleted, report.updated), (1, 1), "{report:?}");

    let logs = fake.logs();
    let slot_log = logs
        .iter()
        .find(|log| log.employee_id == EMPLOYEE_A)
        .expect("slot log");
    assert!(slot_log.deleted, "soft-deleted in Gauzy");
    assert!(
        !slot_log.lost,
        "deleted by the delete route, not erased by an overlap"
    );
    assert!(
        !fake
            .requests()
            .iter()
            .any(|r| r.target.contains("forceDelete=true")),
        "never a hard delete"
    );
    let usage_log = logs
        .iter()
        .find(|log| log.employee_id == EMPLOYEE_B)
        .expect("usage log");
    assert!(
        usage_log.is_live() && usage_log.minutes() == 100,
        "{usage_log:?}"
    );
    let state: String = sqlx::query_scalar(
        "SELECT state FROM p_gauzy.record WHERE slot_id = $1 AND source = 'ever_now_slot'",
    )
    .bind(&slot)
    .fetch_one(&pool)
    .await
    .expect("state");
    assert_eq!(state, "corrected_to_zero");
    // A second refund event finds nothing above zero to correct.
    event(
        &pool,
        &format!("seller/{}", seller.handle),
        "escrow.resolved",
        json!({ "slot": slot, "outcome": "refunded" }),
    )
    .await;
    fake.clear_requests();
    assert!(tick(&pool, &connection, now).await.is_idle());
    assert!(writes(&fake).is_empty());
}

/// A5 — three records of one employee-day (two engagements of one agent and a slot) do not
/// overlap; the control writes an overlapping pair straight to the fake and loses a log.
#[tokio::test]
async fn three_records_of_one_employee_day_do_not_overlap_and_an_overlap_loses_a_log() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "lay").await;
    let connection = connected(&pool, &fake, &seller).await;
    // One Gauzy employee for the account and both instances.
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-1",
        EMPLOYEE_A,
    )
    .await;
    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-2",
        EMPLOYEE_A,
    )
    .await;
    let day = midnight(5);
    sell(
        &pool,
        &seller,
        day + Duration::hours(1),
        day + Duration::hours(2),
        true,
    )
    .await;
    let mut first = usage_of("report-a", 1, 90, "inst-1", 5);
    first.drawn_from = vec!["01POOLA".to_owned()];
    let mut second = usage_of("report-b", 1, 60, "inst-2", 5);
    second.drawn_from = vec!["01POOLB".to_owned()];
    store_usage(&pool, &connection, &seller, &first).await;
    store_usage(&pool, &connection, &seller, &second).await;
    tick(&pool, &connection, OffsetDateTime::now_utc()).await;

    let logs = fake.live_logs();
    assert_eq!(logs.len(), 3, "{logs:?}");
    assert!(
        fake.logs().iter().all(|log| !log.lost && !log.cut),
        "Gauzy deleted nothing"
    );
    assert_disjoint(&logs);
    let slot_log = logs
        .iter()
        .find(|log| log.minutes() == 60 && log.reason == "Ever Now sale");
    assert_eq!(
        slot_log.map(|log| (log.started_at, log.stopped_at)),
        Some((day + Duration::hours(1), day + Duration::hours(2))),
        "the slot keeps its real window"
    );
    assert!(
        logs.iter()
            .all(|log| log.started_at >= day && log.stopped_at <= day + Duration::DAY)
    );

    // The control: the same fake, two overlapping logs of one employee written directly — the
    // second erases the first, so the detector above is able to see a loss.
    let client = Client::new(fake.url(), &transport()).expect("client");
    let pair = client
        .refresh(&Secret::new(fake.refresh_token().expect("token")))
        .await
        .expect("refresh");
    let overlap = |from: OffsetDateTime| {
        TimeLogInput::manual(
            fake.tenant_id(),
            fake.organization_id(),
            EMPLOYEE_B,
            None,
            (wire(from), wire(from + Duration::hours(1))),
            "overlapping fixture",
            "control",
        )
    };
    let base = day + Duration::hours(12);
    client
        .create_time_log(&pair.access, &overlap(base))
        .await
        .expect("first");
    client
        .create_time_log(&pair.access, &overlap(base - Duration::minutes(30)))
        .await
        .expect("second");
    client
        .create_time_log(&pair.access, &overlap(base - Duration::minutes(30)))
        .await
        .expect("third, over the second exactly");
    assert!(
        fake.logs().iter().any(|log| log.lost),
        "an overlapping fixture loses a log"
    );
}

/// A6 — an unmapped worker's records wait in `needs_mapping` and are written once mapped; the
/// control is a mapped worker in the same pass, written at once.
#[tokio::test]
async fn an_unmapped_worker_waits_and_is_written_once_mapped() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "unmapped").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-mapped",
        EMPLOYEE_B,
    )
    .await;
    let start = midnight(6) + Duration::hours(8);
    sell(&pool, &seller, start, start + Duration::hours(2), true).await;
    store_usage(&pool, &connection, &seller, &usage(1, 30, "inst-mapped", 6)).await;
    let now = OffsetDateTime::now_utc();
    let report = tick(&pool, &connection, now).await;
    assert_eq!((report.needs_mapping, report.created), (1, 1), "{report:?}");
    assert_eq!(
        fake.live_logs().len(),
        1,
        "the mapped worker is written at once"
    );
    let reason: String = sqlx::query_scalar(
        "SELECT last_error FROM p_gauzy.record WHERE connection_id = $1 AND state = 'needs_mapping'",
    )
    .bind(&connection.id)
    .fetch_one(&pool)
    .await
    .expect("a waiting record");
    assert!(
        reason.contains(&seller.handle) && reason.contains("Gauzy employee"),
        "{reason}"
    );

    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.created, 1, "{report:?}");
    assert_eq!(fake.live_logs().len(), 2);
    assert_eq!(states(&pool, &connection).await.get("needs_mapping"), None);
}

/// A7 at the plugin's edge — no key, no connect (and nothing stored); the control connects.
#[tokio::test]
async fn connecting_without_the_key_is_refused_naming_it_and_with_it_succeeds() {
    let Some(pool) = pool().await else { return };
    let fake = fake().await;
    let seller = workspace_seller(&pool, "nokey").await;
    let mut conn = pool.acquire().await.expect("connection");
    let refused = gauzy_connect(
        &mut conn,
        None,
        &transport(),
        &seller.owner,
        &request(&fake),
        &seller.by,
    )
    .await
    .expect_err("no key, no connection");
    let ConnectError::NoKey(sentence) = refused else {
        panic!("expected NoKey, got {refused:?}");
    };
    assert!(sentence.contains("EVER_NOW_GAUZY_SECRET_KEY"), "{sentence}");
    assert!(
        fake.requests().is_empty(),
        "refused before Gauzy was asked anything"
    );
    assert!(
        store::connection_for(&mut conn, &seller.owner)
            .await
            .expect("read")
            .is_none()
    );
    drop(conn);
    // The control.
    let connection = connected(&pool, &fake, &seller).await;
    // The token at rest is sealed: the rotated value the fake now holds is not in the row.
    let row: Vec<u8> =
        sqlx::query_scalar("SELECT credential_ciphertext FROM p_gauzy.connection WHERE id = $1")
            .bind(&connection.id)
            .fetch_one(&pool)
            .await
            .expect("row");
    let live = fake.refresh_token().expect("rotated");
    assert!(
        !row.windows(live.len())
            .any(|window| window == live.as_bytes())
    );
}

/// A8's state half — a refresh Gauzy refuses sets `needs_credentials` and publishes the event the
/// owner's mail comes from; the control is a `401` that one refresh cures, which keeps `active`.
#[tokio::test]
async fn a_refused_refresh_needs_credentials_and_one_cured_401_keeps_active() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "auth").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let start = midnight(7) + Duration::hours(6);
    sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    let now = OffsetDateTime::now_utc();

    // The control first: the create meets a 401 (an access token that expired in between), the
    // writer refreshes once and the retry lands.
    fake.reject_access(1);
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.created, 1, "{report:?}");
    let mut conn = pool.acquire().await.expect("connection");
    let status = store::connection_by_id(&mut conn, &connection.id)
        .await
        .expect("read")
        .expect("exists");
    assert_eq!(status.status, "active");

    // Now the connector user's session is revoked in Gauzy.
    let next = midnight(7) + Duration::hours(12);
    sell(&pool, &seller, next, next + Duration::hours(1), true).await;
    fake.revoke_refresh();
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.needs_credentials, 1, "{report:?}");
    let status = store::connection_by_id(&mut conn, &connection.id)
        .await
        .expect("read")
        .expect("exists");
    assert_eq!(status.status, "needs_credentials");
    assert!(status.status_reason.is_some());
    let events: Vec<Value> = sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE event_type = 'gauzy.needs_credentials' AND topic = $1",
    )
    .bind(format!("gauzy/{}", connection.id))
    .fetch_all(&pool)
    .await
    .expect("events");
    assert_eq!(events.len(), 1, "one event per entry into the state");
    assert!(
        !events[0].to_string().contains("refresh"),
        "no token in the event: {}",
        events[0]
    );
    // The record waits; nothing was dropped, and a stopped connection makes no calls.
    assert_eq!(states(&pool, &connection).await.get("pending"), Some(&1));
    fake.clear_requests();
    assert!(tick(&pool, &connection, now).await.is_idle());
    assert!(fake.requests().is_empty());
}

/// US4 — a `400` parks one record with Gauzy's words while the next is written; a `5xx` retries
/// with backoff; "retry parked" sends the parked one back.
#[tokio::test]
async fn a_4xx_parks_one_record_the_rest_continue_and_a_5xx_backs_off() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "fail").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    for day in [12, 11] {
        let start = midnight(day) + Duration::hours(9);
        sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    }
    let now = OffsetDateTime::now_utc();
    fake.fail_writes(400, 1, "Please select valid Date, start time and end time");
    let report = tick(&pool, &connection, now).await;
    assert_eq!((report.parked, report.created), (1, 1), "{report:?}");
    let reason: String = sqlx::query_scalar(
        "SELECT last_error FROM p_gauzy.record WHERE connection_id = $1 AND state = 'parked'",
    )
    .bind(&connection.id)
    .fetch_one(&pool)
    .await
    .expect("parked");
    assert!(reason.contains("Please select valid Date"), "{reason}");

    // 5xx: the retry waits out its backoff, then lands.
    let mut conn = pool.acquire().await.expect("connection");
    assert_eq!(
        store::retry_parked(&mut conn, &connection.id)
            .await
            .expect("retry"),
        1
    );
    drop(conn);
    fake.fail_writes(503, 1, "upstream down");
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.retried, 1, "{report:?}");
    let (attempts, next_at): (i32, OffsetDateTime) = sqlx::query_as(
        "SELECT attempts, next_at FROM p_gauzy.record WHERE connection_id = $1 AND state = 'pending'",
    )
    .bind(&connection.id)
    .fetch_one(&pool)
    .await
    .expect("pending");
    assert_eq!(attempts, 1);
    assert!(next_at > now, "backed off");
    fake.clear_requests();
    assert!(
        tick(&pool, &connection, now).await.is_idle(),
        "not before its time"
    );
    assert!(fake.requests().is_empty());
    let report = tick(&pool, &connection, next_at + Duration::seconds(1)).await;
    assert_eq!(report.created, 1, "{report:?}");
    assert_eq!(fake.live_logs().len(), 2);
}

/// FR-006 and the hold: a slot refunded inside its window, or a pool sale, builds no Gauzy log; a
/// disputed one waits for its resolution and is written when the time stands.
#[tokio::test]
async fn refunded_and_pool_slots_write_nothing_and_a_disputed_one_waits() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "gate").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    // Three one-hour slots on one day; the passes run on that day's clock, so the refusal windows
    // (two hours after each end) are still open at the first one.
    let day = midnight(20) + Duration::hours(8);
    let refunded = sell(&pool, &seller, day, day + Duration::hours(1), true).await;
    let disputed = sell(
        &pool,
        &seller,
        day + Duration::hours(2),
        day + Duration::hours(3),
        true,
    )
    .await;
    let pooled = sell(
        &pool,
        &seller,
        day + Duration::hours(4),
        day + Duration::hours(5),
        true,
    )
    .await;
    if let Some(facts) = SLOTS.by_id.lock().unwrap().get_mut(&pooled) {
        facts.pool = true;
    }
    let now = day + Duration::minutes(90);
    let report = tick(&pool, &connection, now).await;
    assert!(
        fake.requests()
            .iter()
            .all(|r| !r.target.contains("time-log")),
        "held: {report:?}"
    );
    // A pool sale's slot_ended built nothing at all.
    let pool_rows: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM p_gauzy.record WHERE slot_id = $1")
            .bind(&pooled)
            .fetch_one(&pool)
            .await
            .expect("count");
    assert_eq!(pool_rows, 0);

    SLOTS.set_state(&refunded, "refunded");
    SLOTS.set_state(&disputed, "disputed");
    // Every window closes (2 h after the last end, plus the grace).
    let later = day + Duration::hours(8);
    let report = tick(&pool, &connection, later).await;
    assert_eq!(report.created, 0, "{report:?}");
    assert!(writes(&fake).is_empty());
    let state: String = sqlx::query_scalar("SELECT state FROM p_gauzy.record WHERE slot_id = $1")
        .bind(&refunded)
        .fetch_one(&pool)
        .await
        .expect("state");
    assert_eq!(state, "corrected_to_zero", "settled at zero, never written");

    // The dispute is dismissed: the time stood, and the record is written.
    SLOTS.set_state(&disputed, "released");
    let report = tick(&pool, &connection, later + Duration::hours(2)).await;
    assert_eq!(report.created, 1, "{report:?}");
    assert_eq!(fake.live_logs().len(), 1);
}

// ── Foreign time, credentials and reach ───────────────────────────────────────────────────────────────────────────────

/// At the connect, a URL that reaches inside the deployment is refused before Gauzy, or
/// anything else, is asked a thing; the control is the fake's own loopback URL on the development
/// reach.
#[tokio::test]
async fn a_seller_url_that_reaches_inside_is_refused_before_any_request() {
    let Some(pool) = pool().await else { return };
    let fake = fake().await;
    let seller = workspace_seller(&pool, "ssrf").await;
    let mut conn = pool.acquire().await.expect("connection");
    let port = fake.port();
    let attempt = |url: String, reach: Reach| {
        let mut request = request(&fake);
        request.api_url = url;
        (request, Transport::new(reach).expect("a transport"))
    };
    for (url, reach) in [
        // (a) the backslash a string check read as `localhost`.
        (
            format!("http://10.0.0.12:{port}\\@localhost"),
            Reach::WITH_LOOPBACK,
        ),
        // (b) private and link-local, in https too.
        ("https://169.254.169.254".to_owned(), Reach::WITH_LOOPBACK),
        ("https://[::ffff:10.0.0.1]".to_owned(), Reach::WITH_LOOPBACK),
        // (c) a fragment that would swallow the `/api/…` suffix and choose the path — and a path
        // of the seller's choosing, refused on its own.
        (
            format!("http://127.0.0.1:{port}/quitquitquit"),
            Reach::WITH_LOOPBACK,
        ),
        (
            format!("http://127.0.0.1:{port}/quitquitquit#"),
            Reach::WITH_LOOPBACK,
        ),
        (
            format!("http://user:pw@127.0.0.1:{port}"),
            Reach::WITH_LOOPBACK,
        ),
        // Loopback on a production reach, as an address and as a name that resolves to it.
        (fake.url().to_owned(), Reach::PUBLIC),
        (format!("https://localhost:{port}"), Reach::PUBLIC),
    ] {
        let (request, transport) = attempt(url.clone(), reach);
        let refused = gauzy_connect(
            &mut conn,
            Some(&key()),
            &transport,
            &seller.owner,
            &request,
            &seller.by,
        )
        .await
        .expect_err("refused");
        assert!(
            matches!(refused, ConnectError::Invalid(_)),
            "{url}: {refused:?}"
        );
        // The sentence never names an address the URL resolved to.
        let told = format!("{refused:?}");
        assert!(
            !told.contains("127.0.0.1") && !told.contains("::1"),
            "{told}"
        );
        assert!(
            fake.requests().is_empty(),
            "{url} reached a server: {:?}",
            fake.requests()
        );
    }
    // The control: the development reach connects to the fake on loopback.
    let (request, transport) = attempt(fake.url().to_owned(), Reach::WITH_LOOPBACK);
    let connected = gauzy_connect(
        &mut conn,
        Some(&key()),
        &transport,
        &seller.owner,
        &request,
        &seller.by,
    )
    .await
    .expect("the fake on loopback, with the door open");
    assert_eq!(
        connected.connection.api_url,
        fake.url(),
        "stored as the parsed origin"
    );
}

/// Time this connector did not write (a seller's own timer) is never written over: the slot
/// waits as `blocked_by_existing_time` and the timer's log survives whole; the control is a slot on
/// a day with no such time, written in the same pass.
#[tokio::test]
async fn time_somebody_else_logged_is_never_written_over() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "timer").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let blocked_day = midnight(14) + Duration::hours(9);
    let timer = fake.seed_log(
        EMPLOYEE_A,
        blocked_day + Duration::minutes(30),
        blocked_day + Duration::minutes(90),
        "DESKTOP",
    );
    let blocked = sell(
        &pool,
        &seller,
        blocked_day,
        blocked_day + Duration::hours(2),
        true,
    )
    .await;
    let clear_day = midnight(13) + Duration::hours(9);
    sell(
        &pool,
        &seller,
        clear_day,
        clear_day + Duration::hours(2),
        true,
    )
    .await;
    let report = tick(&pool, &connection, OffsetDateTime::now_utc()).await;
    assert_eq!((report.blocked, report.created), (1, 1), "{report:?}");
    let timer_log = fake
        .logs()
        .into_iter()
        .find(|log| log.id == timer)
        .expect("the timer");
    assert!(
        timer_log.is_live() && !timer_log.cut,
        "the seller's own time survives: {timer_log:?}"
    );
    assert_eq!(timer_log.minutes(), 60);
    let (state, reason): (String, String) =
        sqlx::query_as("SELECT state, last_error FROM p_gauzy.record WHERE slot_id = $1")
            .bind(&blocked)
            .fetch_one(&pool)
            .await
            .expect("the blocked record");
    assert_eq!(state, "blocked_by_existing_time");
    assert!(reason.contains("Ever Now did not write"), "{reason}");
    assert_eq!(
        writes(&fake).len(),
        1,
        "one create — the clear day's — and none over the timer"
    );
    let mut conn = pool.acquire().await.expect("connection");
    let summary = store::summary(&mut conn, connection.clone())
        .await
        .expect("summary");
    assert_eq!(summary.blocked_by_existing_time, 1);
    assert!(
        summary
            .attention
            .iter()
            .any(|record| record.state == "blocked_by_existing_time")
    );
}

/// One connection whose credential no key of this deployment opens (the key was changed)
/// does not stop the pass: it is set aside as `needs_credentials` with a sentence naming the key,
/// and the next connection is written. The control keeps the old key as the previous one: the
/// credential opens, is re-sealed under the current key, and that feed is written too.
#[tokio::test]
async fn one_bad_credential_does_not_stop_the_others_and_a_changed_key_is_detected() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let old_key = || {
        use base64::Engine as _;
        CredentialKey::from_base64(&base64::engine::general_purpose::STANDARD.encode([77_u8; 32]))
            .expect("a key")
    };
    // The stale feed is created first, so the pass meets it first.
    let stale_fake = fake().await;
    let stale_seller = workspace_seller(&pool, "stale").await;
    let mut conn = pool.acquire().await.expect("connection");
    let stale = gauzy_connect(
        &mut conn,
        Some(&old_key()),
        &transport(),
        &stale_seller.owner,
        &request(&stale_fake),
        &stale_seller.by,
    )
    .await
    .expect("connected under the old key")
    .connection;
    drop(conn);
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let healthy_fake = fake().await;
    let healthy_seller = workspace_seller(&pool, "healthy").await;
    let healthy = connected(&pool, &healthy_fake, &healthy_seller).await;
    assert!(stale.id < healthy.id, "the stale feed is first in the pass");
    for (connection, seller) in [(&stale, &stale_seller), (&healthy, &healthy_seller)] {
        map(
            &pool,
            connection,
            WorkerKind::Account,
            &seller.handle,
            EMPLOYEE_A,
        )
        .await;
        let start = midnight(15) + Duration::hours(10);
        sell(&pool, seller, start, start + Duration::hours(1), true).await;
    }
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    intake_pass(&mut conn, &Lookup, 100_000)
        .await
        .expect("intake");
    for connection in [&stale, &healthy] {
        hold_pass(&mut conn, &Lookup, now, Some(&connection.id), 1_000)
            .await
            .expect("holds");
    }
    let both = [stale.id.as_str(), healthy.id.as_str()];
    let report = write_pass(&pool, &context(), now, Some(&both))
        .await
        .expect("the pass");
    assert_eq!(
        (report.needs_credentials, report.created),
        (1, 1),
        "{report:?}"
    );
    assert_eq!(
        healthy_fake.live_logs().len(),
        1,
        "the healthy feed is written"
    );
    let set_aside = store::connection_by_id(&mut conn, &stale.id)
        .await
        .expect("read")
        .expect("row");
    assert_eq!(set_aside.status, "needs_credentials");
    assert!(
        set_aside
            .status_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("EVER_NOW_GAUZY_SECRET_KEY")),
        "{set_aside:?}"
    );

    // The control: the old key kept as the previous one opens the credential and re-seals it.
    sqlx::query("UPDATE p_gauzy.connection SET status = 'active' WHERE id = $1")
        .bind(&stale.id)
        .execute(&pool)
        .await
        .expect("reactivate");
    let rotating = Context::new(
        Keys {
            current: std::sync::Arc::new(key()),
            previous: Some(std::sync::Arc::new(old_key())),
        },
        transport(),
    );
    let report = write_pass(&pool, &rotating, now, Some(&both))
        .await
        .expect("the pass");
    assert_eq!(report.created, 1, "{report:?}");
    assert_eq!(stale_fake.live_logs().len(), 1);
    let sealed_under: String =
        sqlx::query_scalar("SELECT credential_key_id FROM p_gauzy.connection WHERE id = $1")
            .bind(&stale.id)
            .fetch_one(&pool)
            .await
            .expect("key id");
    assert_eq!(sealed_under, key().id(), "re-sealed under the current key");
}

/// An access token is kept until shortly before its `exp`: two passes with work, one refresh.
/// The control: tokens that expire within the margin are refreshed every pass.
#[tokio::test]
async fn an_access_token_is_kept_until_it_expires() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "token").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let now = OffsetDateTime::now_utc();
    let kept = context();
    fake.clear_requests();
    for day in [20, 19] {
        let start = midnight(day) + Duration::hours(9);
        sell(&pool, &seller, start, start + Duration::hours(1), true).await;
        assert_eq!(tick_with(&pool, &kept, &connection, now).await.created, 1);
    }
    assert_eq!(fake.refreshes(), 1, "one refresh for two passes");

    // The control: tokens that expire inside the margin are not kept.
    fake.set_access_lifetime(30);
    let short = context();
    fake.clear_requests();
    for day in [18, 17] {
        let start = midnight(day) + Duration::hours(9);
        sell(&pool, &seller, start, start + Duration::hours(1), true).await;
        assert_eq!(tick_with(&pool, &short, &connection, now).await.created, 1);
    }
    assert_eq!(
        fake.refreshes(),
        2,
        "a short-lived token is refreshed every pass"
    );
}

/// A refresh answered `429` (Gauzy busy) backs off and leaves the connection `active`,
/// as does a `429` on a write (retried, not parked); the control is a refresh answered `401`, which
/// sets `needs_credentials`.
#[tokio::test]
async fn a_busy_gauzy_backs_off_and_only_a_refused_refresh_needs_credentials() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "busy").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let start = midnight(21) + Duration::hours(9);
    sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    let now = OffsetDateTime::now_utc();
    let status = |pool: &PgPool| {
        let pool = pool.clone();
        let id = connection.id.clone();
        async move {
            let mut conn = pool.acquire().await.expect("connection");
            store::connection_by_id(&mut conn, &id)
                .await
                .expect("read")
                .expect("row")
                .status
        }
    };
    fake.fail_refresh(429, 1);
    let report = tick(&pool, &connection, now).await;
    assert_eq!(
        (report.retried, report.needs_credentials),
        (1, 0),
        "{report:?}"
    );
    assert_eq!(status(&pool).await, "active");
    // A 429 on the write itself backs off too, rather than parking.
    let after = now + Duration::minutes(3);
    fake.fail_writes(429, 1, "Too Many Requests");
    let report = tick(&pool, &connection, after).await;
    assert_eq!((report.retried, report.parked), (1, 0), "{report:?}");
    assert_eq!(states(&pool, &connection).await.get("pending"), Some(&1));
    // The control: a refused refresh is the credential, and only it sets the connection aside.
    fake.fail_refresh(401, 1);
    let report = tick(&pool, &connection, after + Duration::minutes(10)).await;
    assert_eq!(report.needs_credentials, 1, "{report:?}");
    assert_eq!(status(&pool).await, "needs_credentials");
}

/// The connection test requires the right to log time for other employees
/// (`CHANGE_SELECTED_EMPLOYEE`); the control is the same connect with it, which succeeds.
#[tokio::test]
async fn the_connection_test_requires_the_right_to_log_time_for_the_mapped_employees() {
    let Some(pool) = pool().await else { return };
    let lacking = FakeGauzy::start(
        FakeConfig::with_employees(&[EMPLOYEE_A]).without_permission("CHANGE_SELECTED_EMPLOYEE"),
    )
    .await
    .expect("a fake");
    let seller = workspace_seller(&pool, "perm").await;
    let mut conn = pool.acquire().await.expect("connection");
    let refused = gauzy_connect(
        &mut conn,
        Some(&key()),
        &transport(),
        &seller.owner,
        &request(&lacking),
        &seller.by,
    )
    .await
    .expect_err("refused");
    let ConnectError::Refused(sentence) = refused else {
        panic!("expected Refused, got {refused:?}");
    };
    assert!(sentence.contains("CHANGE_SELECTED_EMPLOYEE"), "{sentence}");
    assert!(
        store::connection_for(&mut conn, &seller.owner)
            .await
            .expect("read")
            .is_none()
    );
    drop(conn);
    // The control.
    let full = fake().await;
    connected(&pool, &full, &seller).await;
}

/// A newer version of a usage report keeps the keys of its first (even when it draws from
/// another pool first), and a worker it no longer names is corrected to zero. Through
/// `store::apply_usage`, the call the intake makes for `usage.accepted`.
#[tokio::test]
async fn a_newer_usage_version_keeps_its_keys_and_zeroes_a_worker_it_dropped() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "m5").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(&pool, &connection, WorkerKind::Instance, "m5-a", EMPLOYEE_A).await;
    map(&pool, &connection, WorkerKind::Instance, "m5-b", EMPLOYEE_B).await;
    let day = (OffsetDateTime::now_utc().date() - Duration::days(8)).to_string();
    let version = |version: i32, entries: Value, drawn: Value| {
        UsageAccepted::parse(&json!({
            "report_id": "report-m5", "version": version, "minutes": 120,
            "billing_day": day, "billing_tz": "UTC", "engagement_ref": "eng-m5",
            "by_instance": entries, "drawn_from": drawn, "work_summary": "m5",
        }))
        .expect("a usage version")
    };
    let first = version(
        1,
        json!([{ "instance_ref": "m5-a", "minutes": 60 }, { "instance_ref": "m5-b", "minutes": 60 }]),
        json!([{ "slot_id": "01POOLONE", "minutes": 120 }]),
    );
    store_usage(&pool, &connection, &seller, &first).await;
    let now = OffsetDateTime::now_utc();
    tick(&pool, &connection, now).await;
    assert_eq!(fake.live_logs().len(), 2);
    // Version 2 puts all the minutes on m5-a, and draws from another pool first.
    let second = version(
        2,
        json!([{ "instance_ref": "m5-a", "minutes": 90 }]),
        json!([{ "slot_id": "01POOLTWO", "minutes": 60 }, { "slot_id": "01POOLONE", "minutes": 30 }]),
    );
    store_usage(&pool, &connection, &seller, &second).await;
    let keys: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM p_gauzy.record WHERE connection_id = $1 AND report_id = 'report-m5'",
    )
    .bind(&connection.id)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(
        keys, 2,
        "the second version landed on the first version's keys"
    );
    let report = tick(&pool, &connection, now).await;
    assert_eq!(
        (report.updated, report.deleted, report.created),
        (1, 1, 0),
        "{report:?}"
    );
    let logs = fake.logs();
    let a = logs
        .iter()
        .find(|log| log.employee_id == EMPLOYEE_A)
        .expect("m5-a");
    let b = logs
        .iter()
        .find(|log| log.employee_id == EMPLOYEE_B)
        .expect("m5-b");
    assert_eq!((a.is_live(), a.minutes()), (true, 90));
    assert!(b.deleted, "the dropped worker's log is soft-deleted");
}

/// L — two connects racing for an owner that had no connection: one wins, the other is a clean
/// conflict, not the database's words; the control is the same save made after the race, which
/// updates the winner's row.
#[tokio::test]
async fn concurrent_connects_for_a_new_owner_end_in_a_clean_conflict() {
    let Some(pool) = pool().await else { return };
    let seller = workspace_seller(&pool, "race").await;
    let input = store::ConnectionInput {
        api_url: "https://gauzy.example.test".to_owned(),
        tenant_id: "t".to_owned(),
        organization_id: "o".to_owned(),
        default_project_id: None,
    };
    let mut first = pool.acquire().await.expect("connection");
    let mut tx = sqlx::Acquire::begin(&mut *first).await.expect("begin");
    let winner = store::save_connection(
        &mut tx,
        &key(),
        &seller.owner,
        &input,
        "token-1",
        &seller.by,
    )
    .await
    .expect("the first save");
    let racer = {
        let (pool, owner, input, by) = (
            pool.clone(),
            seller.owner.clone(),
            input.clone(),
            seller.by.clone(),
        );
        tokio::spawn(async move {
            let mut conn = pool.acquire().await.expect("connection");
            store::save_connection(&mut conn, &key(), &owner, &input, "token-2", &by).await
        })
    };
    // The racer finds no row and waits on the owner's unique index until the first commits.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    tx.commit().await.expect("commit");
    let lost = racer.await.expect("the racer ran");
    assert!(
        matches!(lost, Err(ever_now_core::EverNowError::Conflict(_))),
        "a clean conflict, not a storage failure: {lost:?}"
    );
    // The control: after the race the same save updates the winner's row.
    let mut conn = pool.acquire().await.expect("connection");
    let again = store::save_connection(
        &mut conn,
        &key(),
        &seller.owner,
        &input,
        "token-3",
        &seller.by,
    )
    .await
    .expect("the save after the race");
    assert_eq!(again.id, winner.id);
}

/// L — a reconnect to ANOTHER Gauzy is refused while the feed is live (its map holds the other
/// organisation's ids); after a disconnect it starts afresh: the map is cleared and the records are
/// written into the new organisation. The control is a reconnect to the same Gauzy, which keeps
/// everything.
#[tokio::test]
async fn a_reconnect_to_another_gauzy_starts_afresh_only_after_a_disconnect() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let first = fake().await;
    let second = fake().await;
    let seller = workspace_seller(&pool, "move").await;
    let connection = connected(&pool, &first, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let start = midnight(22) + Duration::hours(9);
    sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    tick(&pool, &connection, OffsetDateTime::now_utc()).await;
    assert_eq!(first.live_logs().len(), 1);
    // The control: the same Gauzy again, while live — the map and the written record stay.
    let same = connected(&pool, &first, &seller).await;
    assert_eq!(same.id, connection.id);
    let mut conn = pool.acquire().await.expect("connection");
    assert_eq!(
        store::mappings(&mut conn, &connection.id)
            .await
            .expect("map")
            .len(),
        1
    );
    // Another Gauzy while live: refused, nothing changed.
    let refused = gauzy_connect(
        &mut conn,
        Some(&key()),
        &transport(),
        &seller.owner,
        &request(&second),
        &seller.by,
    )
    .await
    .expect_err("refused while live");
    assert!(matches!(refused, ConnectError::Conflict(_)), "{refused:?}");
    assert!(
        second.requests().is_empty(),
        "the other Gauzy was not even asked"
    );
    // After a disconnect: a fresh start in the other organisation.
    store::disconnect(&mut conn, &seller.owner)
        .await
        .expect("disconnect");
    let moved = gauzy_connect(
        &mut conn,
        Some(&key()),
        &transport(),
        &seller.owner,
        &request(&second),
        &seller.by,
    )
    .await
    .expect("connects after the disconnect")
    .connection;
    assert_eq!(moved.id, connection.id);
    assert!(
        store::mappings(&mut conn, &connection.id)
            .await
            .expect("map")
            .is_empty(),
        "the map is cleared"
    );
    assert_eq!(
        states(&pool, &connection).await.get("pending"),
        Some(&1),
        "the record is written afresh"
    );
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    tick(&pool, &connection, OffsetDateTime::now_utc()).await;
    assert_eq!(
        second.live_logs().len(),
        1,
        "written into the new organisation"
    );
    assert_eq!(
        first.live_logs().len(),
        1,
        "and nothing more in the old one"
    );
}

/// L — two outbox passes and two writers at once build each record once and create each log once.
/// The controls are the sums: across both passes every event is handled exactly once, and across
/// both writers every record is created exactly once.
#[tokio::test]
async fn two_intake_passes_and_two_writers_at_once_build_and_write_each_record_once() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "twice").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    // Drain whatever other suites left unconsumed, so the sums below are this test's.
    let mut drain = pool.acquire().await.expect("connection");
    intake_pass(&mut drain, &Lookup, 100_000)
        .await
        .expect("drain");
    drop(drain);
    for day in [25, 24, 23] {
        let start = midnight(day) + Duration::hours(9);
        sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    }
    let mut one = pool.acquire().await.expect("connection");
    let mut two = pool.acquire().await.expect("connection");
    let (a, b) = tokio::join!(
        intake_pass(&mut one, &Lookup, 100_000),
        intake_pass(&mut two, &Lookup, 100_000)
    );
    let (a, b) = (a.expect("pass one"), b.expect("pass two"));
    assert_eq!(
        a.handled + b.handled,
        3,
        "every event handled exactly once: {a:?} {b:?}"
    );
    assert_eq!(a.built + b.built, 3, "every record built exactly once");
    let now = OffsetDateTime::now_utc();
    hold_pass(&mut one, &Lookup, now, Some(&connection.id), 1_000)
        .await
        .expect("holds");
    drop((one, two));
    let only = [connection.id.as_str()];
    let (first, second) = (context(), context());
    let (x, y) = tokio::join!(
        write_pass(&pool, &first, now, Some(&only)),
        write_pass(&pool, &second, now, Some(&only))
    );
    let (x, y) = (x.expect("writer one"), y.expect("writer two"));
    assert_eq!(
        x.created + y.created,
        3,
        "every record created exactly once: {x:?} {y:?}"
    );
    let creates = fake
        .requests()
        .iter()
        .filter(|request| request.method == "POST" && request.target == "/api/timesheet/time-log")
        .count();
    assert_eq!(creates, 3);
    assert_eq!(fake.live_logs().len(), 3);
}

/// Foreign time the writer cannot read whole fails CLOSED: a log whose start
/// does not parse blocks the whole day, and a just-started timer (no length yet) blocks the day
/// from its start. The control is a timer that stopped before the slot, which is written.
#[tokio::test]
async fn unreadable_or_just_started_foreign_time_blocks_the_rest_of_the_day() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "edges").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let (garbled, started, stopped) = (midnight(30), midnight(29), midnight(28));
    for day in [garbled, started, stopped] {
        sell(
            &pool,
            &seller,
            day + Duration::hours(9),
            day + Duration::hours(11),
            true,
        )
        .await;
    }
    // The earliest day is listed first: its listing names a log whose start does not parse.
    fake.inject_on(
        "/api/timesheet/time-log/conflict",
        Injected::Raw(
            200,
            r#"[{"id":"00000000-0000-4000-a000-000000000999","startedAt":"not a date"}]"#
                .to_owned(),
        ),
    );
    // A timer started at 08:00 and still running: no length yet.
    let running = fake.seed_log(
        EMPLOYEE_A,
        started + Duration::hours(8),
        started + Duration::hours(8),
        "DESKTOP",
    );
    // The control: a timer that ran 07:00–08:00 and stopped.
    let _ = fake.seed_log(
        EMPLOYEE_A,
        stopped + Duration::hours(7),
        stopped + Duration::hours(8),
        "DESKTOP",
    );
    let report = tick(&pool, &connection, OffsetDateTime::now_utc()).await;
    assert_eq!((report.blocked, report.created), (2, 1), "{report:?}");
    let written = fake
        .live_logs()
        .into_iter()
        .filter(|log| log.reason == "Ever Now sale")
        .collect::<Vec<_>>();
    assert_eq!(written.len(), 1);
    assert_eq!(
        written[0].started_at,
        stopped + Duration::hours(9),
        "the control's day is written"
    );
    assert!(
        fake.logs()
            .iter()
            .any(|log| log.id == running && log.is_live() && !log.cut)
    );
}

/// Spec 033's `void` (a block whose capture was declined) builds no Gauzy record: a held record of a
/// void slot is settled at zero, unwritten; and should a `time.slot_cancelled` with
/// `why: capture_declined` ever follow a written record, the log is taken back (soft delete). The
/// control is a slot whose sale settled, written in the same pass.
#[tokio::test]
async fn a_void_block_never_reaches_gauzy_and_a_late_cancellation_takes_a_log_back() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "void").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let void_day = midnight(31) + Duration::hours(9);
    let void = sell(
        &pool,
        &seller,
        void_day,
        void_day + Duration::hours(1),
        true,
    )
    .await;
    SLOTS.set_state(&void, "void");
    let paid_day = midnight(32) + Duration::hours(9);
    let paid = sell(
        &pool,
        &seller,
        paid_day,
        paid_day + Duration::hours(1),
        true,
    )
    .await;
    let now = OffsetDateTime::now_utc();
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.created, 1, "only the paid block: {report:?}");
    let void_state: String =
        sqlx::query_scalar("SELECT state FROM p_gauzy.record WHERE slot_id = $1")
            .bind(&void)
            .fetch_one(&pool)
            .await
            .expect("the void record");
    assert_eq!(
        void_state, "corrected_to_zero",
        "settled at zero, never written"
    );
    assert!(
        fake.live_logs()
            .iter()
            .all(|log| !log.description.contains(&void))
    );

    // Defensive: the paid block's capture declined after all, and its cancellation arrives.
    event(
        &pool,
        &format!("seller/{}", seller.handle),
        "time.slot_cancelled",
        json!({
            "schema_version": 2, "slot": paid, "slot_id": paid, "seller": seller.handle,
            "buyer": BUYER, "outcome": "cancelled", "why": "capture_declined",
        }),
    )
    .await;
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.deleted, 1, "{report:?}");
    let paid_log = fake
        .logs()
        .into_iter()
        .find(|log| log.description.contains(&paid))
        .expect("the paid log");
    assert!(
        paid_log.deleted && !paid_log.lost,
        "soft-deleted: {paid_log:?}"
    );
}

/// Removing a mapping. A record already in Gauzy keeps the employee it was written under,
/// so its next version still corrects that log in place; a record not yet written finds no employee
/// and waits in `needs_mapping` — never dropped, never written to a guessed employee. The control:
/// mapping the worker again writes it, under the new employee. A second removal finds nothing.
#[tokio::test]
async fn a_removed_mapping_keeps_written_time_on_its_employee_and_new_time_waits() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "unmap").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-u",
        EMPLOYEE_A,
    )
    .await;
    let now = OffsetDateTime::now_utc();
    store_usage(
        &pool,
        &connection,
        &seller,
        &usage_of("rep-u1", 1, 120, "inst-u", 4),
    )
    .await;
    assert_eq!(tick(&pool, &connection, now).await.created, 1);
    let written = fake.live_logs();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].employee_id, EMPLOYEE_A);

    let mut conn = pool.acquire().await.expect("connection");
    let removed = store::remove_mapping(&mut conn, &connection.id, WorkerKind::Instance, "inst-u")
        .await
        .expect("removal");
    assert_eq!(
        removed.map(|mapping| mapping.employee_id),
        Some(EMPLOYEE_A.to_owned())
    );
    assert!(
        store::remove_mapping(&mut conn, &connection.id, WorkerKind::Instance, "inst-u")
            .await
            .expect("removal")
            .is_none(),
        "a second removal finds nothing"
    );
    drop(conn);

    // The written record's next version: corrected in place, on the employee it was written under.
    fake.clear_requests();
    store_usage(
        &pool,
        &connection,
        &seller,
        &usage_of("rep-u1", 2, 90, "inst-u", 4),
    )
    .await;
    let report = tick(&pool, &connection, now).await;
    assert_eq!((report.updated, report.created), (1, 0), "{report:?}");
    let after = fake.live_logs();
    assert_eq!(after.len(), 1);
    assert_eq!(
        (
            after[0].id.as_str(),
            after[0].employee_id.as_str(),
            after[0].minutes()
        ),
        (written[0].id.as_str(), EMPLOYEE_A, 90)
    );

    // New time for the worker: no employee, so it waits.
    store_usage(
        &pool,
        &connection,
        &seller,
        &usage_of("rep-u2", 1, 30, "inst-u", 5),
    )
    .await;
    let report = tick(&pool, &connection, now).await;
    assert_eq!((report.needs_mapping, report.created), (1, 0), "{report:?}");
    assert_eq!(fake.live_logs().len(), 1);

    // The control: mapped again, it is written — under the employee mapped now.
    map(
        &pool,
        &connection,
        WorkerKind::Instance,
        "inst-u",
        EMPLOYEE_B,
    )
    .await;
    assert_eq!(tick(&pool, &connection, now).await.created, 1);
    let logs = fake.live_logs();
    assert_eq!(logs.len(), 2);
    assert!(
        logs.iter()
            .any(|log| log.employee_id == EMPLOYEE_B && log.minutes() == 30),
        "{logs:?}"
    );
}

/// The console's employee read spends the stored refresh token, and the writer still writes
/// after it: the read seals the token Gauzy rotated to, so a writer with no kept token refreshes from
/// it. A second read reuses the kept access token (no rotation). The control: a credential stored
/// as it was BEFORE the read — the token the read spent — is refused, and the writer sets the
/// connection aside; that is what the read must never leave behind.
#[tokio::test]
async fn the_employee_read_rotates_the_token_and_the_writer_still_writes() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let fake = fake().await;
    let seller = workspace_seller(&pool, "emplist").await;
    let connection = connected(&pool, &fake, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let keys = Keys::single(key());
    let settings = settings();
    let now = OffsetDateTime::now_utc();
    let spent = fake.refresh_token().expect("the stored token");
    fake.clear_requests();

    let listed = ever_now_plugin_gauzy::employees::list(&pool, &settings, &connection, now)
        .await
        .expect("the list");
    let ids: Vec<&str> = listed
        .employees
        .iter()
        .map(|employee| employee.id.as_str())
        .collect();
    assert_eq!(ids, [EMPLOYEE_A, EMPLOYEE_B]);
    assert!(listed.complete);
    assert_eq!(fake.refreshes(), 1);
    assert!(
        ever_now_plugin_gauzy::employees::list(&pool, &settings, &connection, now)
            .await
            .is_ok()
    );
    assert_eq!(fake.refreshes(), 1, "the kept access token was reused");

    // The writer, with no token of its own, refreshes from what the read sealed, and writes.
    let start = midnight(9) + Duration::hours(9);
    sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    let report = tick(&pool, &connection, now).await;
    assert_eq!(
        (report.created, report.needs_credentials),
        (1, 0),
        "{report:?}"
    );

    // The control: put back the token the read spent, and the writer's refresh is refused.
    let mut conn = pool.acquire().await.expect("connection");
    store::store_rotated_credential(&mut conn, &keys.current, &connection.id, &spent)
        .await
        .expect("an old credential");
    drop(conn);
    let start = midnight(8) + Duration::hours(9);
    sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    let report = tick(&pool, &connection, now).await;
    assert_eq!(report.needs_credentials, 1, "{report:?}");
}

/// Disconnects the seller's feed and connects it to `fake` — the same connection id, another Gauzy
/// (a reconnect to another organisation starts the feed afresh).
async fn reconnect(pool: &PgPool, fake: &FakeGauzy, seller: &Seller) -> Connection {
    let mut conn = pool.acquire().await.expect("connection");
    store::disconnect(&mut conn, &seller.owner)
        .await
        .expect("disconnect")
        .expect("a connection to disconnect");
    drop(conn);
    connected(pool, fake, seller).await
}

/// The writer: a token the worker keeps is bound to the Gauzy it was issued for. A pass
/// writes to A and keeps A's access token; the seller disconnects and connects B under the same
/// connection id; the next pass with the SAME kept tokens refreshes against B, and B never sees A's
/// token. (Nothing here forgets the token: the binding alone keeps it from B.) The control: A's
/// token was presented — to A.
#[tokio::test]
async fn the_writer_never_sends_a_kept_token_to_a_reconnected_gauzy() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let first = fake().await;
    let second = fake().await;
    let seller = workspace_seller(&pool, "bindw").await;
    let connection = connected(&pool, &first, &seller).await;
    map(
        &pool,
        &connection,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    let kept = context();
    let now = OffsetDateTime::now_utc();
    let start = midnight(12) + Duration::hours(9);
    sell(&pool, &seller, start, start + Duration::hours(1), true).await;
    assert_eq!(tick_with(&pool, &kept, &connection, now).await.created, 1);
    let token_a = first.access_token().expect("A's access token");
    assert!(first.bearers().contains(&token_a));

    let again = reconnect(&pool, &second, &seller).await;
    assert_eq!(again.id, connection.id, "the same connection id");
    map(
        &pool,
        &again,
        WorkerKind::Account,
        &seller.handle,
        EMPLOYEE_A,
    )
    .await;
    second.clear_requests();
    let report = tick_with(&pool, &kept, &again, now).await;
    assert_eq!(
        (report.created, report.needs_credentials),
        (1, 0),
        "{report:?}"
    );
    assert_eq!(second.refreshes(), 1, "B was asked for a token of its own");
    assert!(
        !second.bearers().contains(&token_a),
        "A's access token reached B"
    );
}

/// The employee read: the same binding on the console's read, through the plugin alone
/// (no route to forget the token on connect): A's employees are read and A's token kept; after a
/// reconnect to B, the read refreshes against B and B never sees A's token.
#[tokio::test]
async fn the_employee_read_never_sends_a_kept_token_to_a_reconnected_gauzy() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let first = fake().await;
    let second = fake().await;
    let seller = workspace_seller(&pool, "bindr").await;
    let connection = connected(&pool, &first, &seller).await;
    let settings = settings();
    let now = OffsetDateTime::now_utc();
    ever_now_plugin_gauzy::employees::list(&pool, &settings, &connection, now)
        .await
        .expect("A's list");
    let token_a = first.access_token().expect("A's access token");

    let again = reconnect(&pool, &second, &seller).await;
    second.clear_requests();
    let listed = ever_now_plugin_gauzy::employees::list(&pool, &settings, &again, now)
        .await
        .expect("B's list");
    assert_eq!(listed.employees.len(), 2);
    assert_eq!(second.refreshes(), 1, "B was asked for a token of its own");
    assert!(
        !second.bearers().contains(&token_a),
        "A's access token reached B"
    );
    // The control: a second read of B reuses B's kept token — the cache still works.
    ever_now_plugin_gauzy::employees::list(&pool, &settings, &again, now)
        .await
        .expect("B's list again");
    assert_eq!(second.refreshes(), 1, "B's kept token was reused");
}

/// A refresh that ran against A seals A's rotated refresh token only while the
/// row still names A. A reconnect to B during the exchange keeps B's own credential (A's live token
/// would otherwise be sent to B on B's next refresh), and a late refusal from A does not mark B's
/// feed. The control: the same calls on the connection as it stands now do write.
#[tokio::test]
async fn a_reconnect_during_a_refresh_keeps_the_new_gauzys_credential() {
    let Some(pool) = pool().await else { return };
    let _serial = ONE_PASS.lock().await;
    let first = fake().await;
    let second = fake().await;
    let seller = workspace_seller(&pool, "bindr").await;
    let as_read = connected(&pool, &first, &seller).await;
    let now_b = reconnect(&pool, &second, &seller).await;
    assert_eq!(now_b.id, as_read.id, "the same connection, another Gauzy");
    let keys = Keys::single(key());
    let mut conn = pool.acquire().await.expect("connection");
    let b_own = store::open_credential(&mut conn, &keys, &now_b.id)
        .await
        .expect("B's credential");

    let sealed = store::store_rotated_credential_bound(
        &mut conn,
        &keys.current,
        &as_read,
        "a-rotated-refresh-token-of-gauzy-a",
    )
    .await
    .expect("the seal runs");
    assert!(!sealed, "the row names B now: nothing is written");
    let kept = store::open_credential(&mut conn, &keys, &now_b.id)
        .await
        .expect("B's credential");
    assert_eq!(
        kept.expose(),
        b_own.expose(),
        "A's token never lands in B's row"
    );

    let marked =
        ever_now_plugin_gauzy::writer::mark_needs_credentials(&mut conn, &as_read, "revoked")
            .await
            .expect("the mark runs");
    assert!(!marked, "a refusal from A does not mark B's feed");
    let row = store::connection_by_id(&mut conn, &now_b.id)
        .await
        .expect("the row")
        .expect("a row");
    assert_eq!(row.status, "active");

    // The control: the connection as it stands is written, so the guards are not always false.
    assert!(
        store::store_rotated_credential_bound(&mut conn, &keys.current, &now_b, "b-rotated")
            .await
            .expect("the seal runs")
    );
    let rotated = store::open_credential(&mut conn, &keys, &now_b.id)
        .await
        .expect("B's credential");
    assert_eq!(rotated.expose(), "b-rotated");
}
