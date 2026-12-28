// SPDX-License-Identifier: Apache-2.0
//! The drain against real Postgres and a fake Resend: sent exactly once, retried on the ladder,
//! stopped on a refusal, and never doubled under concurrency.
//!
//! # The fake
//!
//! A loopback axum listener that records every request it receives — headers and decoded body —
//! and answers by the recipient's address: `always500-…` fails for ever, `once500-…` fails the
//! first time only, `reject422-…` is refused, anything else is accepted with a fake id. Routing
//! by recipient rather than by call order is what makes the script deterministic when the drain
//! also sweeps up rows other suites left in the shared database.
//!
//! # The shared database
//!
//! `cargo test --workspace` runs every Postgres-backed suite against one database, and the auth
//! suites leave unsent `mail_outbox` rows behind. A pass here claims those too — they go to this
//! file's fake and are accepted — so every assertion is scoped to the recipient it inserted, and
//! every "reaches my row" wait is a bounded loop rather than one pass. The tests in this file
//! serialise on `DB_LOCK` because two of them draining at once would deliver each other's rows to
//! the wrong fake.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_notifier_api::MailDelivery;
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_mail_resend::{
    MAX_AGE, MAX_ATTEMPTS, MIGRATIONS, MailConfig, PROVIDER_HOLD, ResendDelivery, drain_pass,
    given_up_count,
};
use sqlx::{PgConnection, PgPool, Row};

/// See the module doc: passes from two tests at once deliver each other's rows.
static DB_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// How long the fake takes to answer a `slow…` recipient — long enough that a stamp taken at
/// the transaction's start and one taken when the answer arrived are unmistakably different,
/// short enough not to matter to the suite.
const SLOW_DELAY: Duration = Duration::from_millis(2500);

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — mail delivery gates every login"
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
            schema: "p_mail_resend",
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("mail-resend migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{nanos}-{seq}")
}

// ── the fake Resend ─────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct Seen {
    to: String,
    authorization: Option<String>,
    content_type: Option<String>,
    idempotency_key: Option<String>,
    body: serde_json::Value,
}

#[derive(Debug)]
struct FakeResend {
    seen: Mutex<Vec<Seen>>,
    /// Added to every answer, so two passes racing this fake overlap on the wire.
    delay: Duration,
}

impl FakeResend {
    fn seen_for(&self, to: &str) -> Vec<Seen> {
        self.seen
            .lock()
            .expect("fake state")
            .iter()
            .filter(|s| s.to == to)
            .cloned()
            .collect()
    }
}

async fn emails(
    State(fake): State<Arc<FakeResend>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> (StatusCode, Json<serde_json::Value>) {
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let to = json
        .pointer("/to/0")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let times_before = {
        let mut seen = fake.seen.lock().expect("fake state");
        let before = seen.iter().filter(|s| s.to == to).count();
        seen.push(Seen {
            to: to.clone(),
            authorization: header("authorization"),
            content_type: header("content-type"),
            idempotency_key: header("idempotency-key"),
            body: json,
        });
        before
    };
    tokio::time::sleep(fake.delay).await;
    // A `slow…` recipient is answered late, whatever the answer: the clock tests need the
    // provider to take real time, and nothing else in the suite should pay for it.
    if to.starts_with("slow") {
        tokio::time::sleep(SLOW_DELAY).await;
    }
    let error = |status: StatusCode, name: &str| {
        (
            status,
            Json(serde_json::json!({
                "statusCode": status.as_u16(), "name": name, "message": format!("scripted {name}")
            })),
        )
    };
    let fails_once = to.starts_with("once500-") || to.starts_with("slow500-");
    if to.starts_with("always500-") || (fails_once && times_before == 0) {
        return error(StatusCode::INTERNAL_SERVER_ERROR, "internal_server_error");
    }
    if to.starts_with("reject422-") {
        return error(StatusCode::UNPROCESSABLE_ENTITY, "validation_error");
    }
    // The CALLER refused — Resend's answer to a revoked key. Scripted by recipient like the rest,
    // so one bad row can stand in for a bad key without the whole fake going dark.
    if to.starts_with("halt401-") {
        return error(StatusCode::UNAUTHORIZED, "invalid_api_key");
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({ "id": format!("fake-{}", unique(&to)) })),
    )
}

/// Boots the fake on a free loopback port and returns it with the provider pointed at it.
async fn fake_resend(delay: Duration) -> (Arc<FakeResend>, ResendDelivery) {
    let fake = Arc::new(FakeResend {
        seen: Mutex::new(Vec::new()),
        delay,
    });
    let app = Router::new()
        .route("/emails", post(emails))
        .with_state(Arc::clone(&fake));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback port");
    let endpoint = format!("http://{}", listener.local_addr().expect("addr"));
    tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("fake resend serves");
    });
    let MailConfig::Resend(config) = MailConfig::from_parts(
        Some("resend"),
        Some("Ever Now <notify@now.ever.co>"),
        Some("test"),
    )
    .expect("valid config") else {
        panic!("expected the resend provider");
    };
    // Pacing off: the shared database can hold hundreds of other suites' rows, and half a second
    // each would turn one pass into minutes.
    let provider = ResendDelivery::with_endpoint(
        &endpoint,
        &config,
        |_| Some("re_test_key_never_sent_anywhere_real".to_owned()),
        Duration::ZERO,
    )
    .expect("provider builds");
    (fake, provider)
}

// ── database helpers ────────────────────────────────────────────────────────────────────────

async fn queue(conn: &mut PgConnection, to: &str, sent: bool) -> i64 {
    sqlx::query(
        "INSERT INTO mail_outbox (to_email, subject, body, sent_at)
         VALUES ($1, $2, $3, CASE WHEN $4::bool THEN now() END) RETURNING id",
    )
    .bind(to)
    .bind(format!("Subject for {to}"))
    .bind(format!("Body for {to}\n"))
    .bind(sent)
    .fetch_one(&mut *conn)
    .await
    .expect("queue mail")
    .try_get("id")
    .expect("id")
}

/// Queues an unsent mail that was created `age` ago — the row a stack running with
/// `EVER_NOW_MAIL_PROVIDER=none` leaves behind for the day the provider is switched on.
async fn queue_aged(conn: &mut PgConnection, to: &str, age: Duration) -> i64 {
    sqlx::query(
        "INSERT INTO mail_outbox (to_email, subject, body, created_at)
         VALUES ($1, $2, $3, clock_timestamp() - make_interval(secs => $4::float8)) RETURNING id",
    )
    .bind(to)
    .bind(format!("Subject for {to}"))
    .bind(format!("Body for {to}\n"))
    .bind(age.as_secs_f64())
    .fetch_one(&mut *conn)
    .await
    .expect("queue aged mail")
    .try_get("id")
    .expect("id")
}

#[derive(Debug)]
struct Delivery {
    sent_at: Option<time::OffsetDateTime>,
    /// Seconds between `sent_at` and the moment this row was read; `None` while unsent.
    sent_ago: Option<f64>,
    attempts: i32,
    last_error: Option<String>,
    provider_id: Option<String>,
    given_up: bool,
    /// Seconds from now until the next attempt (negative when already due).
    due_in: f64,
}

async fn delivery(conn: &mut PgConnection, id: i64) -> Option<Delivery> {
    let row = sqlx::query(
        "SELECT m.sent_at, d.attempts, d.last_error, d.provider_id,
                d.given_up_at IS NOT NULL AS given_up,
                EXTRACT(EPOCH FROM (d.next_attempt_at - clock_timestamp()))::float8 AS due_in,
                EXTRACT(EPOCH FROM (clock_timestamp() - m.sent_at))::float8 AS sent_ago
           FROM mail_outbox m JOIN p_mail_resend.delivery d ON d.outbox_id = m.id
          WHERE m.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await
    .expect("delivery row")?;
    Some(Delivery {
        sent_at: row.try_get("sent_at").expect("sent_at"),
        sent_ago: row.try_get("sent_ago").expect("sent_ago"),
        attempts: row.try_get("attempts").expect("attempts"),
        last_error: row.try_get("last_error").expect("last_error"),
        provider_id: row.try_get("provider_id").expect("provider_id"),
        given_up: row.try_get("given_up").expect("given_up"),
        due_in: row.try_get("due_in").expect("due_in"),
    })
}

/// The migration's documented re-arm statement, verbatim in intent: the row becomes claimable
/// again with a fresh attempt budget.
async fn rearm_given_up(conn: &mut PgConnection, id: i64) {
    sqlx::query(
        "UPDATE p_mail_resend.delivery
            SET given_up_at = NULL, attempts = 0, next_attempt_at = now()
          WHERE outbox_id = $1",
    )
    .bind(id)
    .execute(&mut *conn)
    .await
    .expect("re-arm a given-up row");
}

async fn sent_at(conn: &mut PgConnection, id: i64) -> Option<time::OffsetDateTime> {
    sqlx::query("SELECT sent_at FROM mail_outbox WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *conn)
        .await
        .expect("outbox row")
        .try_get("sent_at")
        .expect("sent_at")
}

async fn rearm(conn: &mut PgConnection, id: i64) {
    sqlx::query("UPDATE p_mail_resend.delivery SET next_attempt_at = now() WHERE outbox_id = $1")
        .bind(id)
        .execute(&mut *conn)
        .await
        .expect("rearm");
}

/// Runs passes until the drain has nothing left to claim: the backlog other suites left is
/// behind us, and anything still unsent is either not due or given up.
async fn drain_until_idle(conn: &mut PgConnection, provider: &dyn MailDelivery) {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let report = drain_pass(conn, provider, 50).await.expect("drain pass");
        if report.is_idle() {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the drain never went idle within the budget; last pass: {report:?}"
        );
    }
}

/// Runs passes until `id` has a delivery row with at least `attempts` attempts.
async fn drain_until_attempted(
    conn: &mut PgConnection,
    provider: &dyn MailDelivery,
    id: i64,
    attempts: i32,
) -> Delivery {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(row) = delivery(conn, id).await
            && row.attempts >= attempts
        {
            return row;
        }
        let report = drain_pass(conn, provider, 50).await.expect("drain pass");
        assert!(
            std::time::Instant::now() < deadline,
            "row {id} never reached {attempts} attempt(s) within the budget; last pass: {report:?}"
        );
        if report.is_idle() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

// ── the tests ───────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_queued_row_is_sent_exactly_once_with_the_documented_request() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    let to = format!("{}@example.test", unique("accepted"));
    let id = queue(&mut conn, &to, false).await;
    let row = drain_until_attempted(&mut conn, &provider, id, 1).await;

    // The outcome and `sent_at` were written together.
    assert!(row.sent_at.is_some(), "sent_at is the success marker");
    assert_eq!(row.attempts, 1);
    assert!(!row.given_up);
    assert_eq!(row.last_error, None);
    // The provider's id is on the row, so an operator can find the mail from the database.
    assert!(
        row.provider_id
            .as_deref()
            .is_some_and(|fid| fid.starts_with("fake-")),
        "provider_id must be Resend's id for the mail: {:?}",
        row.provider_id
    );

    // Exactly one request, shaped as Resend documents it, carrying the row id as its key.
    let seen = fake.seen_for(&to);
    assert_eq!(seen.len(), 1, "one request for this recipient: {seen:?}");
    let request = &seen[0];
    assert_eq!(
        request.authorization.as_deref(),
        Some("Bearer re_test_key_never_sent_anywhere_real")
    );
    assert_eq!(request.content_type.as_deref(), Some("application/json"));
    assert_eq!(
        request.idempotency_key.as_deref(),
        Some(format!("ever-now-test-mail-outbox-{id}").as_str())
    );
    assert_eq!(request.body["from"], "Ever Now <notify@now.ever.co>");
    assert_eq!(request.body["to"], serde_json::json!([to]));
    assert_eq!(request.body["subject"], format!("Subject for {to}"));
    assert_eq!(request.body["text"], format!("Body for {to}\n"));
    assert!(request.body.get("html").is_none(), "{}", request.body);

    // ONCE: further passes never touch a row that has `sent_at`. (Control: with `m.sent_at IS NULL` removed from the claim, this fails with 2 requests.)
    drain_until_idle(&mut conn, &provider).await;
    assert_eq!(
        fake.seen_for(&to).len(),
        1,
        "a sent row is never sent again"
    );
}

#[tokio::test]
async fn a_row_that_is_already_sent_is_never_sent_while_its_unsent_sibling_is() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    let already = format!("{}@example.test", unique("already-sent"));
    let already_id = queue(&mut conn, &already, true).await;
    // The control for the zero below: a row this pass CAN send, so an idle drain is not why the
    // sent row saw nothing.
    let fresh = format!("{}@example.test", unique("fresh"));
    let fresh_id = queue(&mut conn, &fresh, false).await;

    drain_until_attempted(&mut conn, &provider, fresh_id, 1).await;
    drain_until_idle(&mut conn, &provider).await;

    assert_eq!(fake.seen_for(&fresh).len(), 1, "the control row was sent");
    assert_eq!(
        fake.seen_for(&already).len(),
        0,
        "a row with sent_at is never handed to the provider"
    );
    assert!(
        delivery(&mut conn, already_id).await.is_none(),
        "and never even gets a delivery row"
    );
    assert!(sent_at(&mut conn, already_id).await.is_some());
}

#[tokio::test]
async fn a_500_is_retried_on_the_backoff_ladder_and_the_row_stays_unsent_until_it_succeeds() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    let to = format!("{}@example.test", unique("once500"));
    let id = queue(&mut conn, &to, false).await;

    let row = drain_until_attempted(&mut conn, &provider, id, 1).await;
    assert!(row.sent_at.is_none(), "a 500 does not mark the row sent");
    assert!(!row.given_up, "a 500 is not a verdict");
    assert_eq!(row.attempts, 1);
    assert!(
        row.last_error
            .as_deref()
            .is_some_and(|e| e.contains("500") && e.contains("internal_server_error")),
        "the provider's answer is recorded: {:?}",
        row.last_error
    );
    // First rung of the shared ladder: 15 seconds, give or take the time this test took.
    assert!(
        (10.0..=15.5).contains(&row.due_in),
        "next attempt should be ~15s out, got {}s",
        row.due_in
    );

    // Not before its time. (Absence — control C2: with `next_attempt_at <= now()` removed, the
    // drain re-asks immediately and this sees 2 requests.)
    drain_until_idle(&mut conn, &provider).await;
    assert_eq!(
        fake.seen_for(&to).len(),
        1,
        "no retry before the ladder says so"
    );
    assert!(sent_at(&mut conn, id).await.is_none());

    // Time passes (we do not wait fifteen seconds in a test): the row is due, the fake now
    // accepts, and the same idempotency key goes out again.
    rearm(&mut conn, id).await;
    let row = drain_until_attempted(&mut conn, &provider, id, 2).await;
    assert!(row.sent_at.is_some(), "the retry succeeded: {row:?}");
    assert_eq!(row.attempts, 2);
    assert_eq!(row.last_error, None, "a success clears the last error");
    assert!(row.provider_id.is_some());
    let seen = fake.seen_for(&to);
    assert_eq!(seen.len(), 2);
    assert_eq!(
        seen[0].idempotency_key, seen[1].idempotency_key,
        "a retry is the same key, so the provider can dedupe it: {seen:?}"
    );
}

#[tokio::test]
async fn a_422_is_permanent_and_the_row_is_never_asked_again() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    let to = format!("{}@example.test", unique("reject422"));
    let id = queue(&mut conn, &to, false).await;
    let given_up_before = given_up_count(&mut conn).await.expect("count");

    let row = drain_until_attempted(&mut conn, &provider, id, 1).await;
    assert!(row.sent_at.is_none());
    assert!(row.given_up, "a 422 stops the row: {row:?}");
    assert_eq!(row.attempts, 1, "one ask, not ten");
    assert!(
        row.last_error
            .as_deref()
            .is_some_and(|e| e.contains("422") && e.contains("validation_error")),
        "{:?}",
        row.last_error
    );
    // The operator's number went up by this row (other suites' strays may have gone up too).
    let given_up_after = given_up_count(&mut conn).await.expect("count");
    assert!(
        given_up_after > given_up_before,
        "the given-up count must include this row: {given_up_before} -> {given_up_after}"
    );

    // Even when due, a given-up row is not claimed. (Absence — control C3: with
    // `given_up_at IS NULL` removed from the claim, this sees a second request.)
    rearm(&mut conn, id).await;
    drain_until_idle(&mut conn, &provider).await;
    assert_eq!(
        fake.seen_for(&to).len(),
        1,
        "a permanent refusal is never retried"
    );
    assert!(sent_at(&mut conn, id).await.is_none());

    // Control for that absence, and proof of the migration's documented re-arm: an operator who
    // clears `given_up_at` and resets the budget gets the row asked again — it leaves the
    // operator's count, reaches the provider once more, and (still refused) is given up again
    // with a budget that started from zero.
    rearm_given_up(&mut conn, id).await;
    assert_eq!(
        given_up_count(&mut conn).await.expect("count"),
        given_up_after - 1,
        "a re-armed row is no longer counted as given up"
    );
    let row = drain_until_attempted(&mut conn, &provider, id, 1).await;
    assert_eq!(
        fake.seen_for(&to).len(),
        2,
        "the re-armed row was asked again"
    );
    assert!(row.given_up, "and refused again: {row:?}");
    assert_eq!(row.attempts, 1, "the re-arm reset the budget: {row:?}");
    assert!(sent_at(&mut conn, id).await.is_none());
}

#[tokio::test]
async fn the_attempt_budget_gives_up_loudly_and_leaves_the_row() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    let to = format!("{}@example.test", unique("always500"));
    let id = queue(&mut conn, &to, false).await;

    // Walk the ladder without waiting on it: each rung is rearmed by hand.
    let mut row = drain_until_attempted(&mut conn, &provider, id, 1).await;
    for attempt in 2..=MAX_ATTEMPTS {
        assert!(
            !row.given_up,
            "still trying before the budget is spent: {row:?}"
        );
        rearm(&mut conn, id).await;
        row = drain_until_attempted(&mut conn, &provider, id, attempt).await;
    }
    let budget = usize::try_from(MAX_ATTEMPTS).expect("small");
    assert_eq!(row.attempts, MAX_ATTEMPTS);
    assert!(row.given_up, "the budget is spent: {row:?}");
    assert!(row.sent_at.is_none(), "given up is not sent");
    assert!(row.last_error.as_deref().is_some_and(|e| e.contains("500")));
    assert_eq!(fake.seen_for(&to).len(), budget);

    // And stays given up. (Absence — control C3 again.)
    rearm(&mut conn, id).await;
    drain_until_idle(&mut conn, &provider).await;
    assert_eq!(
        fake.seen_for(&to).len(),
        budget,
        "no attempt past the budget"
    );
}

/// Enough rows that two passes keep meeting on the queue, and a fake slow enough that they
/// overlap on the wire.
const RACED_ROWS: usize = 12;

#[tokio::test]
async fn two_concurrent_drains_never_send_a_row_twice() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::from_millis(40)).await;
    let provider = Arc::new(provider);
    let mut setup = pool.acquire().await.expect("connection");

    let stem = unique("race");
    let recipients: Vec<String> = (0..RACED_ROWS)
        .map(|i| format!("{stem}-{i}@example.test"))
        .collect();
    let mut ids = Vec::new();
    for to in &recipients {
        ids.push(queue(&mut setup, to, false).await);
    }
    drop(setup);

    // Two passes on separate connections, spawned together, small batches so they interleave
    // rather than each draining in one go. Each keeps going until the queue is idle for it.
    let racer = |pool: PgPool, provider: Arc<ResendDelivery>| async move {
        let mut conn = pool.acquire().await.expect("connection");
        let mut idle_in_a_row = 0;
        while idle_in_a_row < 3 {
            let report = drain_pass(&mut conn, provider.as_ref(), 4)
                .await
                .expect("pass");
            idle_in_a_row = if report.is_idle() {
                idle_in_a_row + 1
            } else {
                0
            };
            if report.is_idle() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    };
    let left = tokio::spawn(racer(pool.clone(), Arc::clone(&provider)));
    let right = tokio::spawn(racer(pool.clone(), Arc::clone(&provider)));
    left.await.expect("left racer");
    right.await.expect("right racer");

    let mut conn = pool.acquire().await.expect("connection");
    for (to, id) in recipients.iter().zip(&ids) {
        assert!(
            sent_at(&mut conn, *id).await.is_some(),
            "row {id} for {to} was not sent by either pass"
        );
        // (Absence — control C4: with `FOR UPDATE OF m SKIP LOCKED` removed from the claim, both
        // passes read the same row and this sees 2 requests for it.)
        assert_eq!(
            fake.seen_for(to).len(),
            1,
            "row {id} for {to} must reach the provider exactly once, whichever pass claimed it"
        );
    }
}

/// A revoked key is not a permanent refusal of each row it meets — that would give up every
/// queued login link in one pass, with nothing wrong with any of them. The caller being refused halts
/// the pass, charges nothing, and holds the queue.
#[tokio::test]
async fn a_refused_key_halts_the_pass_charges_no_row_and_holds_the_queue() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    // Clear the backlog other suites left, so the halting row is the first the pass meets.
    drain_until_idle(&mut conn, &provider).await;

    let refused = format!("{}@example.test", unique("halt401"));
    let refused_id = queue(&mut conn, &refused, false).await;
    let behind = format!("{}@example.test", unique("behind"));
    let behind_id = queue(&mut conn, &behind, false).await;

    let report = drain_pass(&mut conn, &provider, 50).await.expect("pass");
    assert!(report.halted, "{report:?}");
    assert_eq!(report.gave_up, 0, "a halt is not a give-up: {report:?}");

    let row = delivery(&mut conn, refused_id)
        .await
        .expect("the refused row is recorded, so an operator can see why");
    assert_eq!(
        row.attempts, 0,
        "the caller was refused, not the mail: {row:?}"
    );
    assert!(!row.given_up, "{row:?}");
    assert!(row.sent_at.is_none());
    assert!(
        row.last_error
            .as_deref()
            .is_some_and(|e| e.contains("401") && e.contains("invalid_api_key")),
        "{:?}",
        row.last_error
    );
    let hold = PROVIDER_HOLD.as_secs_f64();
    assert!(
        (hold - 5.0..=hold + 0.5).contains(&row.due_in),
        "held for PROVIDER_HOLD (~{hold}s), got {}s",
        row.due_in
    );

    // The row behind it was never reached (absence): no request, no ledger row.
    assert_eq!(
        fake.seen_for(&behind).len(),
        0,
        "a halted pass claims nothing further"
    );
    assert!(delivery(&mut conn, behind_id).await.is_none());
    // Control for that absence: the next pass — the refused row now held — reaches it and sends
    // it, so the zero above was the halt and not an idle drain.
    let report = drain_pass(&mut conn, &provider, 50).await.expect("pass");
    assert!(!report.halted, "{report:?}");
    assert_eq!(
        fake.seen_for(&behind).len(),
        1,
        "the drain reaches the row once the hold is on"
    );
    assert!(sent_at(&mut conn, behind_id).await.is_some());
    assert_eq!(
        fake.seen_for(&refused).len(),
        1,
        "the held row is not asked again within the hold"
    );

    // Control for `attempts == 0`: a refusal of the MAIL charges one (the 422 test), and the
    // same row asked again — re-armed by hand, still refused — is charged nothing again.
    rearm(&mut conn, refused_id).await;
    let report = drain_pass(&mut conn, &provider, 50).await.expect("pass");
    assert!(report.halted, "{report:?}");
    let row = delivery(&mut conn, refused_id).await.expect("row");
    assert_eq!(row.attempts, 0, "still not charged: {row:?}");
    assert!(
        !row.given_up,
        "and never given up over the caller's key: {row:?}"
    );
    assert_eq!(fake.seen_for(&refused).len(), 2);
}

/// `now()` is the transaction's start, and the transaction starts before the network call. A
/// send that took the whole timeout, stamped `now() + 15s` on a 15 s first rung, was due again
/// the moment it committed — and re-asked in the same pass while the provider might still have
/// been working on the original. The stamps must come from the wall clock.
/// (Control: with `clock_timestamp()` swapped back to `now()` in the
/// delivery upsert and the sent marker, `due_in` reads ~12.5 s and `sent_ago` ~2.5 s.)
#[tokio::test]
async fn the_backoff_clock_starts_when_the_provider_answered_not_when_the_row_was_claimed() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    let to = format!("{}@example.test", unique("slow500"));
    let id = queue(&mut conn, &to, false).await;

    let started = std::time::Instant::now();
    let row = drain_until_attempted(&mut conn, &provider, id, 1).await;
    assert!(
        started.elapsed() >= SLOW_DELAY,
        "the fake really was slow: {:?}",
        started.elapsed()
    );
    assert!(row.sent_at.is_none(), "{row:?}");
    assert!(!row.given_up, "{row:?}");
    // Measured right after the pass returned: a full first rung from when the answer arrived.
    assert!(
        row.due_in >= 14.0,
        "the rung must be ~15 s from the provider's answer, not from the claim: {}s",
        row.due_in
    );

    // And the success stamp is the moment of acceptance, not the moment of the claim.
    rearm(&mut conn, id).await;
    let row = drain_until_attempted(&mut conn, &provider, id, 2).await;
    assert!(row.sent_at.is_some(), "{row:?}");
    let sent_ago = row.sent_ago.expect("sent");
    assert!(
        sent_ago < 1.0,
        "sent_at must be ~now, not SLOW_DELAY ago: {sent_ago}s"
    );
    assert_eq!(fake.seen_for(&to).len(), 2);
}

/// Rows queue while `EVER_NOW_MAIL_PROVIDER=none`; the day the provider is switched on, the drain
/// would otherwise mail every one of them. Older than a day is given up unsent, without a
/// request; a day younger is sent.
#[tokio::test]
async fn a_row_older_than_a_day_is_given_up_unsent_while_a_younger_one_is_sent() {
    let Some(pool) = pool().await else { return };
    let _serial = DB_LOCK.lock().await;
    let (fake, provider) = fake_resend(Duration::ZERO).await;
    let mut conn = pool.acquire().await.expect("connection");

    let hour = Duration::from_secs(3600);
    let stale = format!("{}@example.test", unique("stale"));
    let stale_id = queue_aged(&mut conn, &stale, MAX_AGE + hour).await;
    let young = format!("{}@example.test", unique("young"));
    let young_id = queue_aged(&mut conn, &young, MAX_AGE.saturating_sub(hour)).await;

    drain_until_attempted(&mut conn, &provider, young_id, 1).await;
    drain_until_idle(&mut conn, &provider).await;

    let row = delivery(&mut conn, stale_id)
        .await
        .expect("the stale row is recorded as given up, with its reason");
    assert!(row.given_up, "{row:?}");
    assert_eq!(row.attempts, 0, "never asked: {row:?}");
    assert!(row.sent_at.is_none());
    assert!(
        row.last_error
            .as_deref()
            .is_some_and(|e| e.contains("not sent by design")),
        "{:?}",
        row.last_error
    );
    assert_eq!(
        fake.seen_for(&stale).len(),
        0,
        "a row past MAX_AGE never reaches the provider"
    );
    // Control for that absence: a row two hours younger, queued in the same breath through the
    // same fake, was sent — so the zero above is the cutoff and not a dark fake.
    assert_eq!(fake.seen_for(&young).len(), 1);
    assert!(sent_at(&mut conn, young_id).await.is_some());
}
