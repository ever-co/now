// SPDX-License-Identifier: Apache-2.0
//! **The bytes the worker posts are the `/v1/events` item, byte for byte** (spec 033 FR-001, A3).
//!
//! The other A3 tests compare `store::envelope` with the replay — the function the sender calls,
//! not what it sends. This one runs the worker's own `send_webhook`, with the worker's own client,
//! against a receiver on a loopback socket, and holds the raw request body it received to the item
//! `GET /v1/events` hands the same account for the same event: one fact, one body, pushed or
//! pulled. The control is the second event: its body is its own item, and not the first's.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_core::PendingEvent;
use ever_now_db::{OutboxWriter, PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_realtime::Hub;
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::OffsetDateTime;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tower::ServiceExt as _;
use ulid::Ulid;

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP webhook_wire: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// A request as the receiver read it off the socket: its headers' text and its raw body.
struct Received {
    head: String,
    body: Vec<u8>,
}

/// Accepts `count` connections on `listener`, one request each, answering `204` and closing — so
/// the sender opens a fresh connection per delivery and each body is read whole on its own.
async fn receive(listener: tokio::net::TcpListener, count: usize) -> Vec<Received> {
    let mut received = Vec::with_capacity(count);
    for _ in 0..count {
        received.push(receive_one(&listener).await);
    }
    received
}

/// Reads one HTTP/1.1 request whole off the next connection, answers `204`.
async fn receive_one(listener: &tokio::net::TcpListener) -> Received {
    let (mut socket, _) = listener.accept().await.expect("a connection");
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];
    let (head, mut body, length) = loop {
        let read = socket.read(&mut chunk).await.expect("readable");
        assert!(read > 0, "the sender closed before the headers ended");
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buffer[..end]).to_ascii_lowercase();
            let length: usize = head
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .map(|value| value.trim().parse().expect("a length"))
                .expect("the sender states a content length");
            break (head, buffer[end + 4..].to_vec(), length);
        }
    };
    while body.len() < length {
        let read = socket.read(&mut chunk).await.expect("readable");
        assert!(read > 0, "the sender closed before the body ended");
        body.extend_from_slice(&chunk[..read]);
    }
    socket
        .write_all(b"HTTP/1.1 204 No Content\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
        .await
        .expect("an answer");
    Received { head, body }
}

/// A person with a session, the way `/v1/events` is read.
async fn person(pool: &PgPool) -> (String, String) {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = ever_now_auth::issue_login(
        &mut tx,
        &format!("{}@example.test", unique("wire")),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login");
    let account = ever_now_auth::verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verification");
    let session = ever_now_auth::create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    (account.id, session.raw)
}

/// `GET /v1/events?after=` for this session, through the assembled router: the page's RAW bytes,
/// exactly as the route wrote them, and its items parsed.
async fn replay(pool: &PgPool, session: &str, after: &str) -> (Vec<u8>, Vec<Value>) {
    let response = router(AppState::new(Hub::new()).with_pool(pool.clone()))
        .oneshot(
            Request::builder()
                .uri(format!("/v1/events?after={after}"))
                .header("x-ever-now-session", session)
                .body(Body::empty())
                .expect("a request"),
        )
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK);
    let raw = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a body")
        .to_vec();
    let page: Value = serde_json::from_slice(&raw).expect("JSON");
    let items = page["events"].as_array().expect("events").clone();
    (raw, items)
}

/// Where `needle` occurs in `haystack`, byte for byte.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[tokio::test]
async fn the_body_the_worker_posts_is_the_replay_item_byte_for_byte() {
    let Some(pool) = pool().await else { return };
    let (account, session) = person(&pool).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let port = listener.local_addr().expect("an address").port();
    let mut conn = pool.acquire().await.expect("connection");
    let endpoint = ever_now_plugin_webhooks::store::register(
        &mut conn,
        &account,
        &format!("http://127.0.0.1:{port}/hook"),
        &[],
    )
    .await
    .expect("a loopback endpoint")
    .endpoint
    .id;

    let before = Ulid::new().to_string();
    let mut ids = Vec::new();
    for amount in [500, 700] {
        let mut tx = conn.begin().await.expect("begin");
        let row = OutboxWriter::append(
            &mut tx,
            &PendingEvent::new(
                format!("account/{account}"),
                "account.activated",
                json!({ "schema_version": 1, "account": account, "amount_minor": amount,
                        "currency": "USD", "note": "café ☕" }),
            ),
        )
        .await
        .expect("an event");
        tx.commit().await.expect("commit");
        ids.push(row.id.to_string());
    }
    ever_now_plugin_webhooks::store::fan_out(&mut conn, 500)
        .await
        .expect("the fan-out");
    let mut due: Vec<_> =
        ever_now_plugin_webhooks::store::due(&mut conn, OffsetDateTime::now_utc(), 1_000_000)
            .await
            .expect("the due read")
            .into_iter()
            .filter(|delivery| ids.contains(&delivery.outbox_id))
            .collect();
    due.sort_by(|a, b| a.outbox_id.cmp(&b.outbox_id));
    assert_eq!(due.len(), 2, "both events were addressed to {endpoint}");

    // The worker's own sender and client, over a real socket, one delivery after the other.
    let server = tokio::spawn(receive(listener, due.len()));
    let client = ever_now_worker::webhook_client();
    for delivery in &due {
        let spent =
            ever_now_worker::send_webhook(&mut conn, &client, delivery, OffsetDateTime::now_utc())
                .await;
        assert!(!spent, "a 2xx is a delivery, not a spent ladder");
    }
    let requests = server.await.expect("the receiver");
    let mut bodies = Vec::new();
    for (delivery, request) in due.iter().zip(requests) {
        assert!(
            request
                .head
                .contains(&format!("webhook-id: {}", delivery.id.to_ascii_lowercase())),
            "the header names the delivery: {}",
            request.head
        );
        bodies.push(request.body);
    }

    // Raw bytes against raw bytes: each posted body appears VERBATIM in the page
    // the route wrote, as a whole element of `events` — nothing re-serialised on either side.
    let (raw, items) = replay(&pool, &session, &before).await;
    assert_eq!(items.len(), 2, "{items:?}");
    let mut at = Vec::new();
    for (index, body) in bodies.iter().enumerate() {
        let found = find(&raw, body).unwrap_or_else(|| {
            panic!(
                "the posted body is not in the replay page byte for byte:\n{}\n{}",
                String::from_utf8_lossy(body),
                String::from_utf8_lossy(&raw)
            )
        });
        assert!(
            matches!(raw.get(found.wrapping_sub(1)), Some(b'[' | b','))
                && matches!(raw.get(found + body.len()), Some(b']' | b',')),
            "the posted body is a fragment of an element, not an element"
        );
        let parsed: Value = serde_json::from_slice(body).expect("a JSON body");
        assert_eq!(
            parsed["id"], items[index]["id"],
            "the element is this event's"
        );
        at.push(found);
    }
    // The control: two events, two bodies, two places — the matches above are per event.
    assert_ne!(bodies[0], bodies[1], "two events posted the same body");
    assert_ne!(at[0], at[1]);
    // Hygiene on a shared database: nothing may go on posting this test's leftovers.
    sqlx::query("UPDATE p_webhooks.endpoint SET disabled_at = now() WHERE id = $1")
        .bind(&endpoint)
        .execute(&pool)
        .await
        .expect("disable the test's endpoint");
}
