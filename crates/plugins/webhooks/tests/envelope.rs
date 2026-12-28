// SPDX-License-Identifier: Apache-2.0
//! **A delivered body names its event, and a re-delivery is the same body** (spec 033 FR-001, A3).
//!
//! Webhooks are at-least-once: a receiver that answers slowly, or not at all, is sent the same
//! fact again, by design. What makes that safe is an identity the receiver can dedupe on — and two
//! of them exist, with different jobs. `webhook-id` is the DELIVERY (what the signature binds); the
//! body's `id` is the EVENT, the outbox row's ULID, the same on every attempt and on the replay.
//! This file holds the second one to that promise against real Postgres: the row's id goes out,
//! a failed attempt and its retry carry byte-identical bodies under one delivery id, and two
//! different events never share an id.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_webhooks::MIGRATIONS;
use ever_now_plugin_webhooks::store::{Due, due, envelope, fan_out, mark_failed, register};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the identity a receiver \
             dedupes on must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    apply_migrations(
        &pool,
        &MigrationSet {
            schema: "p_webhooks",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("webhook migrations");
    Some(pool)
}

/// A committed event on `topic`, with its per-topic sequence. Returns the row's id.
async fn event(pool: &PgPool, topic: &str, event_type: &str, fact: u32) -> String {
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
         VALUES ($1, $2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM ever_now_outbox WHERE topic = $2),
                 $3, jsonb_build_object('schema_version', 1, 'fact', $4::INT))",
    )
    .bind(&id)
    .bind(topic)
    .bind(event_type)
    .bind(i32::try_from(fact).expect("small"))
    .execute(pool)
    .await
    .expect("an outbox row");
    id
}

/// What is due for `endpoint`, read through the sender's own query. The shared database may hold
/// other tests' undelivered rows, so the read is wide and filtered here.
async fn due_for(pool: &PgPool, endpoint: &str, at: OffsetDateTime) -> Vec<Due> {
    let mut conn = pool.acquire().await.expect("connection");
    let mine: Vec<String> =
        sqlx::query_scalar("SELECT id FROM p_webhooks.delivery WHERE endpoint_id = $1")
            .bind(endpoint)
            .fetch_all(&mut *conn)
            .await
            .expect("deliveries");
    due(&mut conn, at, 1_000_000)
        .await
        .expect("the due read")
        .into_iter()
        .filter(|delivery| mine.contains(&delivery.id))
        .collect()
}

#[tokio::test]
async fn a_retry_is_the_same_delivery_and_the_same_body_and_two_events_never_share_an_id() {
    let Some(pool) = pool().await else { return };
    let account = Ulid::new().to_string();
    let mut conn = pool.acquire().await.expect("connection");
    let endpoint = register(&mut conn, &account, "https://hooks.example.test/a3", &[])
        .await
        .expect("an endpoint")
        .endpoint
        .id;
    let topic = format!("account/{account}");
    let first = event(&pool, &topic, "account.activated", 1).await;
    let second = event(&pool, &topic, "account.activated", 2).await;
    fan_out(&mut conn, 500).await.expect("the fan-out");

    let now = OffsetDateTime::now_utc();
    let mut deliveries = due_for(&pool, &endpoint, now + Duration::minutes(1)).await;
    deliveries.sort_by(|a, b| a.outbox_id.cmp(&b.outbox_id));
    assert_eq!(
        deliveries.len(),
        2,
        "both events were addressed to the endpoint"
    );
    let bodies: Vec<serde_json::Value> = deliveries
        .iter()
        .map(|delivery| serde_json::from_str(&envelope(delivery)).expect("a JSON body"))
        .collect();

    // The body names the EVENT: the outbox row's id, its type, its commit time and its facts.
    assert_eq!(bodies[0]["id"], first.as_str());
    assert_eq!(bodies[1]["id"], second.as_str());
    assert_eq!(bodies[0]["type"], "account.activated");
    assert_eq!(bodies[0]["data"]["fact"], 1);
    assert_eq!(
        bodies[0]["timestamp"],
        deliveries[0].created_at.unix_timestamp(),
        "the body's timestamp is the commit, not the attempt"
    );
    // The control: two events, two ids — and neither is the delivery id the header carries.
    assert_ne!(bodies[0]["id"], bodies[1]["id"]);
    assert_ne!(bodies[0]["id"], deliveries[0].id.as_str());

    // The first attempt fails; the ladder schedules the next. The retry is the same delivery and
    // the same bytes — only the signed header's clock moves, and that is the sender's business.
    let original = envelope(&deliveries[0]);
    let gave_up = mark_failed(&mut conn, &deliveries[0].id, Some(503), "non-2xx", now)
        .await
        .expect("an attempt recorded");
    assert!(!gave_up, "one failure does not spend the ladder");
    let retry = due_for(&pool, &endpoint, now + Duration::hours(1))
        .await
        .into_iter()
        .find(|delivery| delivery.outbox_id == first)
        .expect("the retry is due");
    assert_eq!(
        retry.id, deliveries[0].id,
        "webhook-id is the delivery, kept across attempts"
    );
    assert_eq!(retry.attempts, 1);
    assert_eq!(
        envelope(&retry),
        original,
        "a retry's body is byte-identical"
    );
    // Hygiene on a shared database: nothing may go on posting this test's leftovers.
    sqlx::query("UPDATE p_webhooks.endpoint SET disabled_at = now() WHERE id = $1")
        .bind(&endpoint)
        .execute(&pool)
        .await
        .expect("disable the test's endpoint");
}
