// SPDX-License-Identifier: Apache-2.0
//! The Gauzy connector across the plugins it joins (spec 041): a real sale's `time.slot_ended`,
//! the worker's slot lookup over the auction plugin's store, the fake Gauzy, and the owner's mail.
//!
//! # What only this crate can test
//!
//! The connector plugin may not depend on the auction plugin or on notify (no sibling edges), so
//! its own suite fakes the slot lookup and stops at the outbox event. Two joins are left, and both
//! are where a defect would hide behind green suites on either side:
//!
//! - **The slot, as the worker reads it.** Spec 033 writes `time.slot_ended` at version 2, which
//!   names the slot (`slot_id`); the connector reads it through `ever_now_worker::gauzy::AuctionSlots`,
//!   the real lookup over the auction store (the version 1 fallback by `sale` is the plugin suite's).
//! - **A block nobody paid for.** A declined capture voids the block and publishes
//!   `time.slot_cancelled` with `why: capture_declined` INSTEAD of its end: it must never reach the
//!   seller's Gauzy.
//! - **A8's mail.** `gauzy.needs_credentials` must become a mail to the person who connected — the
//!   notify plugin's half of FR-011. The control is the healthy run before it, which mails nobody.
//! - **The event catalogue** (spec 033): `gauzy.needs_credentials` is published on
//!   `gauzy/{connection}`, a topic no webhook endpoint owns, so the completeness check does not ask
//!   for a catalogue entry for it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ever_now_core::{Currency, Money};
use ever_now_db::rail_calls::{STATE_DECLINED, STATE_SUCCEEDED};
use ever_now_db::{PgPool, apply as apply_migrations, connect};
use ever_now_gauzy_client::Secret;
use ever_now_gauzy_client::fake::{FakeConfig, FakeGauzy};
use ever_now_plugin_auction::{MANIFEST as AUCTION, engine, service, store};
use ever_now_plugin_gauzy::CredentialKey;
use ever_now_plugin_gauzy::connect::{ConnectRequest, connect as gauzy_connect};
use ever_now_plugin_gauzy::intake::{hold_pass, intake_pass};
use ever_now_plugin_gauzy::record::WorkerKind;
use ever_now_plugin_gauzy::store::{Connection, Mapping, Owner, connection_by_id, put_mapping};
use ever_now_plugin_gauzy::writer::{WriteReport, write_pass};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_worker::gauzy::AuctionSlots;
use ever_now_worker::{RailContext, run_one};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> String {
    format!(
        "{label}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP gauzy_connector: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 6).await.ok()?;
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.ok()?;
    }
    Some(pool)
}

fn key() -> CredentialKey {
    // base64 of 32 bytes of 0x2a.
    CredentialKey::from_base64("KioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKio=").expect("a key")
}

/// The plugin's settings, switched on — for the HTTP client it builds, so this crate needs no
/// `reqwest` of its own.
fn settings() -> ever_now_plugin_gauzy::Settings {
    // The development reach: the fake Gauzy listens on loopback.
    ever_now_plugin_gauzy::Settings::new(
        Some(ever_now_plugin_gauzy::Keys::single(key())),
        ever_now_plugin_gauzy::Reach::WITH_LOOPBACK,
    )
    .expect("settings")
}

/// The writer's context over [`settings`].
fn context() -> ever_now_plugin_gauzy::writer::Context {
    let settings = settings();
    ever_now_plugin_gauzy::writer::Context::new(settings.keys.expect("a key"), settings.transport)
}

/// The capture's rail call in `state`, answered long ago — what the block's end waits on (spec 033:
/// a block whose money never arrived gets no end). The way `block_end_reaches_the_worker` records it.
async fn capture_is(pool: &PgPool, capture_ref: &str, state: &str) {
    sqlx::query(
        "INSERT INTO ever_now_rail_call
             (movement_key, entry_id, entry_ulid, op, rail, plugin, command, state,
              idempotency_key, updated_at)
         VALUES ($1, 0, $2, 'capture', 'fake', 'auction', '{}'::jsonb, $3, $2,
                 now() - interval '365 days')
         ON CONFLICT (movement_key)
         DO UPDATE SET state = $3, updated_at = now() - interval '365 days'",
    )
    .bind(engine::capture_movement_key(capture_ref))
    .bind(unique("rc"))
    .bind(state)
    .execute(pool)
    .await
    .expect("the capture's rail call");
}

/// Sells a one-hour block on the escrow lane, its capture answered `capture`, moves it to end
/// `ended_ago` minutes ago and runs the real worker over its `slot.ended` job — which publishes
/// `time.slot_ended` for a landed capture and voids and cancels the block for a declined one.
/// Returns the slot id and the sale (capture reference).
async fn ended_sale(
    pool: &PgPool,
    seller: &str,
    buyer: &str,
    ended_ago: i64,
    capture: &str,
) -> (String, String) {
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    store::upsert_listing(
        &mut tx,
        seller,
        Duration::hours(1),
        Money::from_minor(6_000, Currency::Usd),
        Duration::ZERO,
        true,
    )
    .await
    .expect("listing");
    // A buy-now opens the next round at once; a second buy-now for the same seller needs it gone,
    // so the round nobody bid into lapses here, as it would at its close.
    sqlx::query(
        "UPDATE p_auction.round SET status = 'lapsed', closed_at = now()
          WHERE seller = $1 AND status = 'open' AND leader_bidder IS NULL",
    )
    .bind(seller)
    .execute(&mut *tx)
    .await
    .expect("lapse the empty round");
    tx.commit().await.expect("commit");
    let mut tx = conn.begin().await.expect("begin");
    let placed = service::place_bid(
        &mut tx,
        seller,
        &engine::BidRequest {
            bidder: buyer.to_owned(),
            amount: Money::from_minor(6_000, Currency::Usd),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("bid");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        &MoneyScope::launch_defaults(),
        &placed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.expect("commit");
    let slot_id = placed.response["slot_id"]
        .as_str()
        .unwrap_or_else(|| panic!("a sale: {}", placed.response))
        .to_owned();
    let capture_ref: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&mut *conn)
            .await
            .expect("capture ref");
    let job: i64 = sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'slot.ended' AND payload->>'capture_ref' = $1
          ORDER BY id DESC LIMIT 1",
    )
    .bind(&capture_ref)
    .fetch_one(&mut *conn)
    .await
    .expect("the sale queues its slot.ended job");
    capture_is(pool, &capture_ref, capture).await;
    sqlx::query(
        "UPDATE p_auction.slot
            SET start_at = now() - make_interval(mins => $2 + 60),
                end_at = now() - make_interval(mins => $2)
          WHERE id = $1",
    )
    .bind(&slot_id)
    .bind(i32::try_from(ended_ago).expect("minutes"))
    .execute(&mut *conn)
    .await
    .expect("move the slot");
    sqlx::query("UPDATE ever_now_job SET run_at = now() - interval '90 minutes' WHERE id = $1")
        .bind(job)
        .execute(&mut *conn)
        .await
        .expect("make the job due");
    let rail = RailContext {
        rail: Arc::new(FakeRail::default()),
        outcomes: Vec::new(),
        checkout: None,
    };
    let report = run_one(pool, &MoneyScope::launch_defaults(), &rail, job)
        .await
        .expect("the worker runs");
    assert_eq!(report.completed, 1, "{report:?}");
    (slot_id, capture_ref)
}

/// One connector tick over this test's connection, the worker's real slot lookup included.
async fn tick(pool: &PgPool, connection: &Connection, now: OffsetDateTime) -> WriteReport {
    let mut conn = pool.acquire().await.expect("connection");
    intake_pass(&mut conn, &AuctionSlots, 100_000)
        .await
        .expect("intake");
    hold_pass(&mut conn, &AuctionSlots, now, Some(&connection.id), 1_000)
        .await
        .expect("holds");
    drop(conn);
    write_pass(pool, &context(), now, Some(&[connection.id.as_str()]))
        .await
        .expect("writes")
}

/// Runs the notify pass until it stops finding events, and returns the Gauzy mails to `email`.
async fn gauzy_mails(pool: &PgPool, email: &str) -> i64 {
    let mut conn = pool.acquire().await.expect("connection");
    for _ in 0..50 {
        let report = ever_now_plugin_notify::notify_pass(&mut conn, "https://ever.test", 1_000)
            .await
            .expect("notify");
        if report.handled == 0 {
            break;
        }
    }
    sqlx::query_scalar(
        "SELECT COUNT(*) FROM mail_outbox
          WHERE to_email = $1 AND subject = 'Your Gauzy connection needs a new token'",
    )
    .bind(email)
    .fetch_one(&mut *conn)
    .await
    .expect("mails")
}

#[tokio::test]
async fn a_real_sale_reaches_gauzy_once_and_a_revoked_token_mails_the_seller() {
    let Some(pool) = pool().await else { return };
    let employee = "00000000-0000-4000-8000-0000000000e7";
    let fake = FakeGauzy::start(FakeConfig::with_employees(&[employee]))
        .await
        .expect("a fake Gauzy");
    let seller = unique("gz").replace('-', "x");
    let buyer = unique("gzbuyer");
    let email = format!("{seller}@example.test");
    let account_id = ulid::Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&account_id)
        .bind(&email)
        .bind(&seller)
        .execute(&pool)
        .await
        .expect("the seller's account");

    let mut conn = pool.acquire().await.expect("connection");
    let connection = gauzy_connect(
        &mut conn,
        Some(&key()),
        &settings().transport,
        &Owner::Account(account_id.clone()),
        &ConnectRequest {
            api_url: fake.url().to_owned(),
            tenant_id: fake.tenant_id(),
            organization_id: fake.organization_id(),
            default_project_id: None,
            refresh_token: Secret::new(fake.refresh_token().expect("a token")),
        },
        &account_id,
    )
    .await
    .expect("connects to the fake")
    .connection;
    put_mapping(
        &mut conn,
        &connection.id,
        &Mapping {
            worker_kind: WorkerKind::Account,
            worker_ref: seller.clone(),
            employee_id: employee.to_owned(),
            project_id: None,
        },
    )
    .await
    .expect("mapping");
    drop(conn);

    let (slot_id, sale) = ended_sale(&pool, &seller, &buyer, 90, STATE_SUCCEEDED).await;
    // The event the connector read is version 2, naming its slot.
    let ended: serde_json::Value = sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE event_type = 'time.slot_ended' AND data->>'sale' = $1",
    )
    .bind(&sale)
    .fetch_one(&pool)
    .await
    .expect("the block's end");
    assert_eq!(ended["slot_id"], serde_json::json!(slot_id), "{ended}");
    assert!(ended["schema_version"].as_i64() >= Some(2), "{ended}");
    // Past the refusal window (two hours under an eight-hour block) and its grace.
    let later = OffsetDateTime::now_utc() + Duration::hours(4);
    let report = tick(&pool, &connection, later).await;
    let records: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM p_gauzy.record WHERE slot_id = $1")
        .bind(&slot_id)
        .fetch_one(&pool)
        .await
        .expect("records");
    assert!(
        records >= 1,
        "the real slot was found and built: {report:?}"
    );
    assert_eq!(
        report.created,
        usize::try_from(records).unwrap(),
        "{report:?}"
    );
    let logs = fake.live_logs();
    // The time is summed BEFORE it is rounded. A slot that crosses midnight UTC is written as two
    // logs split at 00:00 (23:32:20.4 → 00:00, 00:00 → 00:32:20.4), and flooring each piece to
    // whole minutes first lost one: 27 + 32 = 59. That failed every run whose slot spanned
    // midnight, while the logs themselves were exact.
    assert_eq!(
        logs.iter()
            .map(|log| log.stopped_at - log.started_at)
            .sum::<Duration>()
            .whole_minutes(),
        60,
        "{logs:?}"
    );
    for log in &logs {
        assert_eq!(
            log.description,
            format!("Ever Now · @{seller} · slot {slot_id}")
        );
        assert_eq!(log.source, ever_now_gauzy_client::TIME_LOG_SOURCE);
        assert!(!log.description.contains(&buyer) && !log.reason.contains(&buyer));
    }
    // The control for the mail below: a healthy feed mails nobody.
    assert_eq!(gauzy_mails(&pool, &email).await, 0);
    // And a second run sends Gauzy nothing.
    fake.clear_requests();
    assert!(tick(&pool, &connection, later).await.is_idle());
    assert!(fake.requests().is_empty());

    // A8: the connector user's session is revoked in Gauzy, and the next sale cannot be written.
    fake.revoke_refresh();
    ended_sale(&pool, &seller, &buyer, 20, STATE_SUCCEEDED).await;
    let report = tick(&pool, &connection, later + Duration::hours(2)).await;
    assert_eq!(report.needs_credentials, 1, "{report:?}");
    let mut conn = pool.acquire().await.expect("connection");
    let status = connection_by_id(&mut conn, &connection.id)
        .await
        .expect("read")
        .expect("exists");
    assert_eq!(status.status, "needs_credentials");
    drop(conn);
    assert_eq!(
        gauzy_mails(&pool, &email).await,
        1,
        "the seller is mailed, once"
    );
    assert_eq!(gauzy_mails(&pool, &email).await, 1, "and not again");
}

/// A connected seller with an account and a mapping, on a fresh fake Gauzy.
async fn connected_seller(
    pool: &PgPool,
    label: &str,
    employee: &str,
) -> (FakeGauzy, String, Connection) {
    let fake = FakeGauzy::start(FakeConfig::with_employees(&[employee]))
        .await
        .expect("a fake Gauzy");
    let seller = unique(label).replace('-', "x");
    let account_id = ulid::Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&account_id)
        .bind(format!("{seller}@example.test"))
        .bind(&seller)
        .execute(pool)
        .await
        .expect("the seller's account");
    let mut conn = pool.acquire().await.expect("connection");
    let connection = gauzy_connect(
        &mut conn,
        Some(&key()),
        &settings().transport,
        &Owner::Account(account_id.clone()),
        &ConnectRequest {
            api_url: fake.url().to_owned(),
            tenant_id: fake.tenant_id(),
            organization_id: fake.organization_id(),
            default_project_id: None,
            refresh_token: Secret::new(fake.refresh_token().expect("a token")),
        },
        &account_id,
    )
    .await
    .expect("connects to the fake")
    .connection;
    put_mapping(
        &mut conn,
        &connection.id,
        &Mapping {
            worker_kind: WorkerKind::Account,
            worker_ref: seller.clone(),
            employee_id: employee.to_owned(),
            project_id: None,
        },
    )
    .await
    .expect("mapping");
    (fake, seller, connection)
}

/// Spec 033's `void`: a block whose capture was declined is voided and cancelled (`time.slot_cancelled`
/// with `why: capture_declined`) instead of ending, and the connector writes nothing for it. The
/// control is a block of the same seller whose capture landed, written in the same pass.
#[tokio::test]
async fn a_block_whose_capture_was_declined_never_reaches_gauzy() {
    let Some(pool) = pool().await else { return };
    let employee = "00000000-0000-4000-8000-0000000000e8";
    let (fake, seller, connection) = connected_seller(&pool, "gzvoid", employee).await;
    let buyer = unique("gzvoidbuyer");
    let (declined, declined_sale) = ended_sale(&pool, &seller, &buyer, 150, STATE_DECLINED).await;
    let (landed, _) = ended_sale(&pool, &seller, &buyer, 20, STATE_SUCCEEDED).await;
    let state: String =
        sqlx::query_scalar("SELECT release_state FROM p_auction.slot WHERE id = $1")
            .bind(&declined)
            .fetch_one(&pool)
            .await
            .expect("the declined block");
    assert_eq!(state, "void");
    let cancelled: serde_json::Value = sqlx::query_scalar(
        "SELECT data FROM ever_now_outbox WHERE event_type = 'time.slot_cancelled' AND data->>'slot_id' = $1",
    )
    .bind(&declined)
    .fetch_one(&pool)
    .await
    .expect("the cancellation");
    assert_eq!(cancelled["why"], "capture_declined", "{cancelled}");
    let ends: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM ever_now_outbox WHERE event_type = 'time.slot_ended' AND data->>'sale' = $1",
    )
    .bind(&declined_sale)
    .fetch_one(&pool)
    .await
    .expect("count");
    assert_eq!(ends, 0, "a block nobody paid for never ends");

    // Past both refusal windows (the second sale's queued block ends later) and their grace.
    let report = tick(
        &pool,
        &connection,
        OffsetDateTime::now_utc() + Duration::hours(6),
    )
    .await;
    assert!(report.created >= 1, "{report:?}");
    let records = |slot: String| {
        let pool = pool.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM p_gauzy.record WHERE slot_id = $1 AND minutes > 0",
            )
            .bind(slot)
            .fetch_one(&pool)
            .await
            .expect("count")
        }
    };
    assert_eq!(
        records(declined.clone()).await,
        0,
        "nothing of the void block is recorded"
    );
    assert!(records(landed.clone()).await >= 1, "the landed block is");
    let logs = fake.live_logs();
    assert!(
        logs.iter().all(|log| !log.description.contains(&declined)),
        "{logs:?}"
    );
    assert!(
        logs.iter().any(|log| log.description.contains(&landed)),
        "{logs:?}"
    );
}

/// Spec 033's completeness check (`webhooks::catalogue::unregistered`) does not ask for a catalogue
/// entry for `gauzy.needs_credentials`: it is published on `gauzy/{connection}`, which no endpoint
/// owns. The control: the same type on an endpoint-ownable topic IS reported, so the absence is the
/// topic's doing.
#[tokio::test]
async fn the_event_catalogue_does_not_ask_for_the_gauzy_event() {
    let Some(pool) = pool().await else { return };
    let employee = "00000000-0000-4000-8000-0000000000e9";
    let (fake, seller, connection) = connected_seller(&pool, "gzcat", employee).await;
    let mut conn = pool.acquire().await.expect("connection");
    let before = ulid::Ulid::new().to_string();
    fake.revoke_refresh();
    assert!(
        ever_now_plugin_gauzy::writer::mark_needs_credentials(&mut conn, &connection, "revoked")
            .await
            .expect("marked")
    );
    let topic = format!("gauzy/{}", connection.id);
    let flagged = ever_now_plugin_webhooks::catalogue::unregistered(
        &mut conn,
        &before,
        std::slice::from_ref(&topic),
    )
    .await
    .expect("the check");
    assert!(flagged.is_empty(), "{flagged:?}");
    // The control: the same type where an endpoint could receive it.
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("begin");
    let owned = format!("seller/{seller}");
    ever_now_db::OutboxWriter::append(
        &mut tx,
        &ever_now_core::PendingEvent::new(
            owned.clone(),
            ever_now_plugin_gauzy::writer::NEEDS_CREDENTIALS,
            serde_json::json!({ "fixture": true }),
        ),
    )
    .await
    .expect("a misplaced event");
    tx.commit().await.expect("commit");
    let flagged = ever_now_plugin_webhooks::catalogue::unregistered(&mut conn, &before, &[owned])
        .await
        .expect("the check");
    assert!(
        flagged
            .iter()
            .any(|row| row.event_type == ever_now_plugin_gauzy::writer::NEEDS_CREDENTIALS),
        "on an ownable topic it is reported: {flagged:?}"
    );
}
