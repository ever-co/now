// SPDX-License-Identifier: Apache-2.0
//! **A pinned endpoint is posted the version it pinned, for 90 days** (spec 033 FR-002, OP-033-4).
//!
//! Every version this product has published so far is a strict superset of the one before, so no
//! real type needs a converter yet — which is exactly when the mechanism must be proved, before an
//! integrator depends on it. So this file publishes a FIXTURE type whose version 2 is a breaking
//! change (`name` renamed `title`), with the converter a real version would ship, and drives a real
//! fan-out and the sender's own read on real Postgres:
//!
//! - an endpoint pinned to version 1 is posted `{name}` at `schema_version` 1, while an unpinned
//!   endpoint is posted the same event as written — both versions live, each where it was asked
//!   for, and one delivery per endpoint either way;
//! - the version is decided when the delivery is addressed and stored on it: a retry is the same
//!   bytes even after the endpoint's pins change; the changed pin applies to the next event (the
//!   control);
//! - the 90 days run from the first row of version 2 the fan-out ever addressed, not from a date
//!   in the code: with version 2 first written 91 days ago the pin has lapsed and the event is
//!   posted as written, and with it first written now the pin holds;
//! - a refund's seller copy, which version 2 introduced, is withheld from an endpoint pinned to
//!   version 1 while the pin holds, and posted once it lapses.
//!
//! Each run uses a type name of its own: `version_first_seen` is shared by everything that runs on
//! the database.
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
use ever_now_plugin_webhooks::catalogue::{Entry, Family, Schema};
use ever_now_plugin_webhooks::pins::OVERLAP_DAYS;
use ever_now_plugin_webhooks::store::{
    Due, due, envelope, envelope_with, fan_out, mark_failed, register,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use ulid::Ulid;

/// One `fan_out` at a time in this file. A pass loads every endpoint and its pins first, then reads
/// each endpoint's rows, so a pass the OTHER test started could load an endpoint before its pins
/// were written (or cleared) and address this test's event after it, under the old pins — which
/// shows as `post_version: None` where the pin says 1. Production writes an endpoint and its pins
/// in one statement; these tests write pins in a second one on purpose (the fixture type is not
/// in the real catalogue the route validates against). Test binaries run one at a time, so this
/// file's own lock is enough.
static FAN_OUT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const V1: &str = r#"{"properties": {"schema_version": {}, "name": {}}}"#;
const V2: &str = r#"{"properties": {"schema_version": {}, "title": {}, "extra": {}}}"#;

/// Version 2 renamed `name` to `title`: its body in version 1's shape.
fn renamed_back(body: &Value) -> Value {
    json!({ "schema_version": body["schema_version"], "name": body["title"] })
}

/// A fixture type of this run's own, and a catalogue holding only it.
fn fixture() -> (&'static str, Vec<Entry>) {
    let event_type: &'static str = Box::leak(
        format!("fixture.renamed{}", Ulid::new().to_string().to_lowercase()).into_boxed_str(),
    );
    let schemas: &'static [Schema] = Box::leak(Box::new([
        Schema {
            version: 1,
            file: "fixture.renamed.v1.schema.json",
            json: V1,
            downgrade: None,
        },
        Schema {
            version: 2,
            file: "fixture.renamed.v2.schema.json",
            json: V2,
            downgrade: Some(renamed_back),
        },
    ]));
    let catalogue = vec![Entry {
        event_type,
        latest: 2,
        families: &[Family::Account],
        summary: "A fixture version, for the pin mechanism's own test.",
        public: &[],
        schemas,
        pending: None,
    }];
    (event_type, catalogue)
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what shape a pinned \
             integration is posted must not be skipped silently"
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

/// The delivery of `outbox` to `endpoint`, read through the sender's own query.
async fn delivery(pool: &PgPool, endpoint: &str, outbox: &str, at: OffsetDateTime) -> Due {
    let mut conn = pool.acquire().await.expect("connection");
    let id: String = sqlx::query_scalar(
        "SELECT id FROM p_webhooks.delivery WHERE endpoint_id = $1 AND outbox_id = $2",
    )
    .bind(endpoint)
    .bind(outbox)
    .fetch_one(&mut *conn)
    .await
    .expect("the delivery was addressed");
    due(&mut conn, at, 1_000_000)
        .await
        .expect("the due read")
        .into_iter()
        .find(|due| due.id == id)
        .expect("the delivery is due")
}

fn data(body: &str) -> Value {
    serde_json::from_str::<Value>(body).expect("a JSON body")["data"].clone()
}

/// An endpoint of a fresh account, pinned as `pins` says (stored as a route would store it: the
/// route refuses a type the real catalogue does not publish).
async fn endpoint(pool: &PgPool, account: &str, url: &str, pins: Value) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    let id = register(&mut conn, account, url, &[])
        .await
        .expect("an endpoint")
        .endpoint
        .id;
    sqlx::query("UPDATE p_webhooks.endpoint SET event_versions = $2 WHERE id = $1")
        .bind(&id)
        .bind(pins)
        .execute(&mut *conn)
        .await
        .expect("the pins");
    id
}

/// A committed event of `event_type` on `account`'s topic, written at version 2.
async fn written_v2(pool: &PgPool, account: &str, event_type: &str, title: &str) -> String {
    let outbox = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data)
         VALUES ($1, $2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM ever_now_outbox WHERE topic = $2),
                 $3, $4)",
    )
    .bind(&outbox)
    .bind(format!("account/{account}"))
    .bind(event_type)
    .bind(json!({ "schema_version": 2, "title": title, "extra": 7 }))
    .execute(pool)
    .await
    .expect("an event written at version 2");
    let mut conn = pool.acquire().await.expect("connection");
    fan_out(&mut conn, 500).await.expect("the fan-out");
    outbox
}

async fn disable(pool: &PgPool, endpoints: Vec<String>) {
    sqlx::query("UPDATE p_webhooks.endpoint SET disabled_at = now() WHERE id = ANY($1)")
        .bind(endpoints)
        .execute(pool)
        .await
        .expect("disable the test's endpoints");
}

#[tokio::test]
async fn a_pinned_endpoint_is_posted_its_version_and_an_unpinned_one_the_current() {
    let _serial = FAN_OUT.lock().await;
    let Some(pool) = pool().await else { return };
    let (event_type, live) = fixture();
    let account = Ulid::new().to_string();
    let pinned = endpoint(
        &pool,
        &account,
        "https://hooks.example.test/pinned",
        json!({ event_type: 1 }),
    )
    .await;
    let current = endpoint(
        &pool,
        &account,
        "https://hooks.example.test/current",
        json!({}),
    )
    .await;
    let outbox = written_v2(&pool, &account, event_type, "Atlas").await;

    let now = OffsetDateTime::now_utc();
    let to_pinned = delivery(&pool, &pinned, &outbox, now + Duration::minutes(1)).await;
    let to_current = delivery(&pool, &current, &outbox, now + Duration::minutes(1)).await;
    assert_eq!(to_pinned.post_version, Some(1), "decided at the fan-out");
    assert_eq!(to_current.post_version, None);
    let posted = envelope_with(&live, &to_pinned);
    assert_eq!(
        data(&posted),
        json!({ "schema_version": 1, "name": "Atlas" }),
        "the pinned endpoint is posted version 1, converted by version 2's own converter"
    );
    assert_eq!(
        data(&envelope_with(&live, &to_current)),
        json!({ "schema_version": 2, "title": "Atlas", "extra": 7 }),
        "an unpinned endpoint is posted what was written"
    );
    let pinned_body: Value = serde_json::from_str(&posted).expect("JSON");
    assert_eq!(
        pinned_body["id"],
        json!(outbox),
        "the pin changes the shape, never the identity"
    );
    // The real catalogue does not know the type: nothing to convert, posted as written — so the
    // conversion above is the fixture catalogue's doing.
    assert_eq!(
        data(&envelope(&to_pinned)),
        json!({ "schema_version": 2, "title": "Atlas", "extra": 7 })
    );

    // The pins change between two attempts: the retry is still the same bytes...
    sqlx::query("UPDATE p_webhooks.endpoint SET event_versions = '{}'::jsonb WHERE id = $1")
        .bind(&pinned)
        .execute(&pool)
        .await
        .expect("the pins cleared");
    let mut conn = pool.acquire().await.expect("connection");
    mark_failed(&mut conn, &to_pinned.id, Some(503), "non-2xx", now)
        .await
        .expect("an attempt");
    let retry = delivery(&pool, &pinned, &outbox, now + Duration::hours(2)).await;
    assert_eq!(retry.id, to_pinned.id);
    assert_eq!(
        envelope_with(&live, &retry),
        posted,
        "a retry's body is byte-identical"
    );
    // ...and the next event is addressed under the pins as they now stand (the control).
    let next = written_v2(&pool, &account, event_type, "Borealis").await;
    let after = delivery(&pool, &pinned, &next, now + Duration::minutes(1)).await;
    assert_eq!(after.post_version, None);
    assert_eq!(
        data(&envelope_with(&live, &after)),
        json!({ "schema_version": 2, "title": "Borealis", "extra": 7 })
    );
    disable(&pool, vec![pinned, current]).await;
}

/// The overlap runs from the first row of the newer version, not from a date in the code.
#[tokio::test]
async fn the_overlap_runs_from_the_newer_version_s_first_row() {
    let _serial = FAN_OUT.lock().await;
    let Some(pool) = pool().await else { return };
    let (event_type, live) = fixture();
    let account = Ulid::new().to_string();
    let pinned = endpoint(
        &pool,
        &account,
        "https://hooks.example.test/lapsing",
        json!({ event_type: 1 }),
    )
    .await;
    // Version 2 of this type was first written OVERLAP_DAYS + 1 days ago.
    sqlx::query(
        "INSERT INTO p_webhooks.version_first_seen (event_type, version, first_seen_at)
         VALUES ($1, 2, now() - make_interval(days => $2::INT))",
    )
    .bind(event_type)
    .bind(i32::try_from(OVERLAP_DAYS + 1).expect("small"))
    .execute(&pool)
    .await
    .expect("an old first row");
    let outbox = written_v2(&pool, &account, event_type, "Atlas").await;
    let lapsed = delivery(
        &pool,
        &pinned,
        &outbox,
        OffsetDateTime::now_utc() + Duration::minutes(1),
    )
    .await;
    assert_eq!(lapsed.post_version, None, "the pin outlived its overlap");
    assert_eq!(
        data(&envelope_with(&live, &lapsed)),
        json!({ "schema_version": 2, "title": "Atlas", "extra": 7 })
    );

    // The control: the same pin, with version 2 first written now (a fresh type), holds.
    let (fresh_type, fresh) = fixture();
    let fresh_pinned = endpoint(
        &pool,
        &account,
        "https://hooks.example.test/fresh",
        json!({ fresh_type: 1 }),
    )
    .await;
    let fresh_outbox = written_v2(&pool, &account, fresh_type, "Atlas").await;
    let held = delivery(
        &pool,
        &fresh_pinned,
        &fresh_outbox,
        OffsetDateTime::now_utc() + Duration::minutes(1),
    )
    .await;
    assert_eq!(held.post_version, Some(1));
    assert_eq!(
        data(&envelope_with(&fresh, &held)),
        json!({ "schema_version": 1, "name": "Atlas" })
    );
    let first: OffsetDateTime = sqlx::query_scalar(
        "SELECT first_seen_at FROM p_webhooks.version_first_seen WHERE event_type = $1 AND version = 2",
    )
    .bind(fresh_type)
    .fetch_one(&pool)
    .await
    .expect("the fan-out recorded the first row");
    let committed: OffsetDateTime =
        sqlx::query_scalar("SELECT created_at FROM ever_now_outbox WHERE id = $1")
            .bind(&fresh_outbox)
            .fetch_one(&pool)
            .await
            .expect("the row");
    assert_eq!(
        first, committed,
        "the window starts at the row's own commit"
    );
    disable(&pool, vec![pinned, fresh_pinned]).await;
}

/// A committed row of `event_type` on `topic`, with `data`, committed at `at`.
async fn committed(
    pool: &PgPool,
    topic: &str,
    event_type: &str,
    data: &Value,
    at: OffsetDateTime,
) -> String {
    let outbox = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO ever_now_outbox (id, topic, seq, event_type, data, created_at)
         VALUES ($1, $2, (SELECT COALESCE(MAX(seq), 0) + 1 FROM ever_now_outbox WHERE topic = $2),
                 $3, $4, $5)",
    )
    .bind(&outbox)
    .bind(topic)
    .bind(event_type)
    .bind(data)
    .bind(at)
    .execute(pool)
    .await
    .expect("a committed row");
    outbox
}

/// The version `endpoint` was addressed `outbox` at: `None` for no delivery, `Some(None)` for the
/// body as written, `Some(Some(n))` for a pinned version.
async fn addressed(pool: &PgPool, endpoint: &str, outbox: &str) -> Option<Option<i32>> {
    sqlx::query_scalar(
        "SELECT schema_version FROM p_webhooks.delivery WHERE endpoint_id = $1 AND outbox_id = $2",
    )
    .bind(endpoint)
    .bind(outbox)
    .fetch_optional(pool)
    .await
    .expect("the delivery read")
}

/// A refund's seller copy arrived with version 2, so an endpoint
/// pinned to version 1 is not posted it while its pin holds — version 1's shape names the payer
/// and the sum and nothing else, and a seller would be told that some account was refunded with
/// nothing to say it was their own sale. Withheld, counted as filtered, and passed over so the
/// endpoint does not read it again. The payer's copy goes on reaching its own pinned endpoint,
/// converted. The controls: the same seller's unpinned endpoint is posted the copy, and once the
/// pin has lapsed the pinned endpoint is posted it too, as written.
///
/// The real type, so the overlap is read from this database's own first row of version 2 and the
/// rows are committed relative to it: inside the overlap, and past it.
#[tokio::test]
async fn a_refund_s_seller_copy_is_withheld_from_an_endpoint_pinned_before_it() {
    const REFUND: &str = "money.refund_started";
    let _serial = FAN_OUT.lock().await;
    let Some(pool) = pool().await else { return };
    let seller = Ulid::new().to_string();
    let handle = format!("rp{}", &Ulid::new().to_string().to_lowercase()[..20]);
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&seller)
        .bind(format!("{handle}@seller.example.test"))
        .bind(&handle)
        .execute(&pool)
        .await
        .expect("a seller with a handle");
    let payer = Ulid::new().to_string();
    let pinned = endpoint(
        &pool,
        &seller,
        "https://hooks.example.test/seller-pinned",
        json!({ REFUND: 1 }),
    )
    .await;
    let unpinned = endpoint(
        &pool,
        &seller,
        "https://hooks.example.test/seller-current",
        json!({}),
    )
    .await;
    let payer_pinned = endpoint(
        &pool,
        &payer,
        "https://hooks.example.test/payer-pinned",
        json!({ REFUND: 1 }),
    )
    .await;

    let mut body: Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../contracts/events/fixtures/money.refund_started.v2.valid.json"),
        )
        .expect("the recorded refund"),
    )
    .expect("JSON");
    body["payer"] = json!(payer);
    body["buyer"] = json!(payer);
    body["seller"] = json!(handle);
    body["movement_key"] = json!(format!("money.refund_committed|{}", Ulid::new()));

    // Version 2's first row as this database's fan-out knows it, recorded now if it never saw one.
    let now = OffsetDateTime::now_utc();
    committed(&pool, &format!("money/{payer}"), REFUND, &body, now).await;
    let mut conn = pool.acquire().await.expect("connection");
    fan_out(&mut conn, 500).await.expect("the fan-out");
    let first: OffsetDateTime = sqlx::query_scalar(
        "SELECT MIN(first_seen_at) FROM p_webhooks.version_first_seen
          WHERE event_type = $1 AND version > 1",
    )
    .bind(REFUND)
    .fetch_one(&pool)
    .await
    .expect("version 2 has been seen");

    // Inside the overlap: the payer's copy and the seller's.
    let inside = first + Duration::days(1);
    let payer_copy = committed(&pool, &format!("money/{payer}"), REFUND, &body, inside).await;
    let seller_copy = committed(&pool, &format!("seller/{handle}"), REFUND, &body, inside).await;
    let report = fan_out(&mut conn, 500).await.expect("the fan-out");
    assert_eq!(
        addressed(&pool, &pinned, &seller_copy).await,
        None,
        "the seller copy was posted to an endpoint pinned to a shape without a seller"
    );
    assert!(report.filtered >= 1, "{report:?}");
    assert_eq!(
        addressed(&pool, &unpinned, &seller_copy).await,
        Some(None),
        "the control: the same seller's unpinned endpoint is posted it as written"
    );
    assert_eq!(
        addressed(&pool, &payer_pinned, &payer_copy).await,
        Some(Some(1)),
        "the payer's copy still reaches its pinned endpoint, at version 1"
    );
    // Passed over: the endpoint's start moved to it, so no pass reads or counts it again.
    let start: String =
        sqlx::query_scalar("SELECT since_outbox_id FROM p_webhooks.endpoint WHERE id = $1")
            .bind(&pinned)
            .fetch_one(&pool)
            .await
            .expect("the endpoint");
    assert!(start >= seller_copy, "{start} < {seller_copy}");

    // Past the overlap the pin has lapsed: the endpoint is posted what is written, seller copy and
    // all.
    let lapsed = committed(
        &pool,
        &format!("seller/{handle}"),
        REFUND,
        &body,
        first + Duration::days(OVERLAP_DAYS + 1),
    )
    .await;
    fan_out(&mut conn, 500).await.expect("the fan-out");
    assert_eq!(addressed(&pool, &pinned, &lapsed).await, Some(None));
    disable(&pool, vec![pinned, unpinned, payer_pinned]).await;
}
