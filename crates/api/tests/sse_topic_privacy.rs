// SPDX-License-Identifier: Apache-2.0
//! What a stranger on a public topic is allowed to learn (D74 §2.14).
//!
//! `/rt/sse` takes no credential and accepts any topic string, so `seller/{handle}` — the topic the
//! auction plugin publishes every sale and every bid to — is readable by anybody who knows a
//! seller's handle. That is deliberate: a seller's market is public, and the amounts, the slot and
//! the seller are exactly what a watcher is there for.
//!
//! What must NOT be on that wire is **who bought**. A signed-in buyer bids as their
//! ACCOUNT ULID — the same stable identifier their session, their wallet and every future purchase
//! key on — and that identifier travels on `time.slot_won` (`buyer`) and on `auction.bid_leading`
//! (`displaced.bidder`). A stranger who parks a `curl -N` on a seller's topic therefore harvests
//! stable account identifiers and can correlate one person's purchases across time.
//!
//! # Why the identifiers cannot simply be dropped at the source
//!
//! `crates/plugins/notify` consumes the SAME committed events and resolves its recipients from
//! `buyer` and from `displaced.bidder` — it reads `ever_now_outbox` directly, while SSE subscribers are
//! fed from that table by the relay through the hub. So the two consumers are already on
//! different sides of a seam, and the test asserts BOTH sides of it: the committed row still names
//! the people (or the mail stops going out), and the anonymous socket does not.
//!
//! # The controls, because an absence assertion on its own proves nothing
//!
//! A stream that delivered nothing would satisfy "the ULID is absent" perfectly. So the same frames
//! are asserted to have arrived, and to still carry every public fact — the amount, the slot, the
//! seller, the next minimum — so that a future fix cannot pass by publishing less.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ever_now_api::{AppState, plugins, router};
use ever_now_auth::{create_session, issue_login, verify_login};
use ever_now_core::{Currency, Money};
use ever_now_db::{
    ListenSettings, OutboxWriter, PgAnnouncements, PgOutboxSource, PgPool,
    apply as apply_migrations, connect,
};
use ever_now_plugin_api::Effect;
use ever_now_plugin_auction::engine::{PendingRelease, decide_release};
use ever_now_realtime::{Dispatcher, Hub, Relay};
use serde_json::{Value, json};
use sqlx::{Acquire as _, Row as _};
use time::OffsetDateTime;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

/// A pool for ONE test, never hoisted into a static: `sqlx` keeps background tasks on the runtime
/// that built the pool, and every `#[tokio::test]` builds its own.
///
/// Eight connections because this test holds a live SSE connection, a dispatcher polling the outbox,
/// a relay fetching what it hears and sending heartbeats, and a handler resolving a session on one
/// connection while running its transaction on the next.
async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — what a public topic discloses is a security path"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 8).await.expect("unreachable database");
    for set in plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    Some(pool)
}

/// A name no other test — or parallel thread — shares. The nanosecond clock alone is not enough:
/// two threads routinely read the same tick.
fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("{label}-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The server, the hub, the relay and the dispatcher, wired exactly as `main.rs` wires them.
///
/// The relay is not decoration. The outbox is what the notification plugin reads and the hub is
/// what SSE subscribers read, and the relay is the only thing that crosses between them — so a
/// redaction that lands anywhere on that path has to be exercised through it or the test would
/// still be green with the leak intact.
struct Stack {
    addr: SocketAddr,
    cancel: tokio_util::sync::CancellationToken,
    dispatcher: tokio::task::JoinHandle<()>,
    relay: tokio::task::JoinHandle<()>,
}

impl Drop for Stack {
    fn drop(&mut self) {
        self.cancel.cancel();
        // Cancellation is cooperative and only observed between passes. `abort` is what actually
        // stops a dispatcher mid-pass — see `ONE_DISPATCHER`.
        self.dispatcher.abort();
        self.relay.abort();
    }
}

/// One stack at a time, for the whole file.
///
/// Every stack's relay hears every row any stack's dispatcher marks, so two stacks alive at once
/// no longer miss each other's events. The guard keeps the other cost out: a stack still running
/// while the next test drains its socket adds its work to a drain whose budget was sized for one.
///
/// Each test holds this for its entire body and takes it **before** building its stack, so the
/// guard is declared first and therefore dropped last — after the stack's teardown has aborted the
/// dispatcher.
static ONE_DISPATCHER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn serve(pool: &PgPool) -> Stack {
    let hub = Hub::new();
    // The launch posture (`EVER_NOW_REQUIRE_AUTH=1`), set on the struct rather than through the
    // environment so a parallel test cannot decide it. It is the posture that matters here: with
    // the gate shut every bidder IS an account, which is precisely when the disclosure below is
    // worst — a guest bid would have leaked a throwaway string.
    let mut state = AppState::new(hub.clone()).with_pool(pool.clone());
    state.require_auth = true;

    let cancel = tokio_util::sync::CancellationToken::new();
    // Listening before the dispatcher starts, so nothing it marks goes unheard — and vouching
    // before the first stream opens, or that stream is told it is not live (`sys.stale`) and sent
    // nothing until the relay hears. A fast heartbeat makes that the first tenth of a second.
    let feed = PgAnnouncements::connect(
        pool.clone(),
        ListenSettings {
            heartbeat: Some(Duration::from_millis(100)),
            ..ListenSettings::default()
        },
    )
    .await
    .expect("the relay listens");
    let mut vouched = hub.listening();
    let relay = tokio::spawn(Relay::new(feed, hub).run(cancel.clone()));
    tokio::time::timeout(
        Duration::from_secs(5),
        vouched.wait_for(|listening| *listening),
    )
    .await
    .expect("the relay heard its first heartbeat")
    .expect("the hub is alive");
    let dispatcher = Dispatcher::new(PgOutboxSource::new(pool.clone()));
    let dispatch_cancel = cancel.clone();
    let dispatcher = tokio::spawn(async move {
        dispatcher
            .run(Duration::from_millis(50), dispatch_cancel)
            .await;
    });

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = router(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    Stack {
        addr,
        cancel,
        dispatcher,
        relay,
    }
}

/// One request over a real socket. `Connection: close` so the whole response can be read to end;
/// the live stream below deliberately does not use this.
async fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    payload: Option<&Value>,
) -> (String, String) {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let body = payload.map(ToString::to_string).unwrap_or_default();
    let mut wire = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if let Some(token) = token {
        write!(wire, "x-ever-now-session: {token}\r\n").expect("writing to a String cannot fail");
    }
    if payload.is_some() {
        write!(
            wire,
            "content-type: application/json\r\ncontent-length: {}\r\n",
            body.len()
        )
        .expect("writing to a String cannot fail");
    }
    wire.push_str("\r\n");
    wire.push_str(&body);

    stream.write_all(wire.as_bytes()).await.expect("write");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read");
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    (head.to_owned(), body.to_owned())
}

/// A live session and the account behind it, minted the way `/v1/auth/verify` mints one.
async fn sign_in(pool: &PgPool, label: &str) -> (String, String) {
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    let issued = issue_login(
        &mut tx,
        &format!("{label}@example.test"),
        "http://web.test/login/verify",
        now,
    )
    .await
    .expect("a login link");
    let account = verify_login(&mut tx, &issued.raw, now)
        .await
        .expect("a verified link");
    let session = create_session(&mut tx, &account.id, now)
        .await
        .expect("a session");
    tx.commit().await.expect("commit");
    (session.raw, account.id)
}

/// A seller with time on sale. Written through the store rather than the listing route because the
/// seller is scenery here — the disclosure under test is the BUYER's.
async fn list_time(pool: &PgPool, seller: &str, escrow: bool) {
    let mut conn = pool.acquire().await.expect("a connection");
    let mut tx = conn.begin().await.expect("begin");
    ever_now_plugin_auction::store::upsert_listing(
        &mut tx,
        seller,
        time::Duration::minutes(30),
        Money::from_minor(1_000, Currency::Usd),
        time::Duration::ZERO,
        escrow,
    )
    .await
    .expect("a listing");
    tx.commit().await.expect("commit");
}

fn bid_body(minor: i64, key: &str) -> Value {
    // `bidder` is ignored under the gate — the session pins it to the account. It is sent anyway,
    // as a real client would, so nothing below can be explained by an empty field.
    json!({
        "bidder": "ignored-under-the-gate",
        "amount_minor": minor,
        "currency": "USD",
        "idempotency_key": key,
    })
}

/// Opens the attacker's connection: no cookie, no bearer, no account — a bare socket and a topic
/// string. Returns the reader positioned immediately after the response headers.
async fn watch(addr: SocketAddr, topic: &str) -> BufReader<TcpStream> {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(
            format!(
                "GET /rt/sse?topics={topic} HTTP/1.1\r\nHost: localhost\r\n\
                 Accept: text/event-stream\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write");

    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).await.expect("read header");
        if read == 0 || line == "\r\n" {
            break;
        }
        headers.push_str(&line);
    }
    assert!(
        headers.to_lowercase().contains("200 ok"),
        "an unauthenticated subscription to a seller topic is accepted today; got: {headers}"
    );
    reader
}

/// Drains whatever the socket has buffered, up to `budget`.
///
/// The purchases happen while nobody is reading this socket, so the frames are already sitting in
/// the receive buffer by the time this runs; the budget only has to cover the dispatcher's poll,
/// the relay's fetch and the stream's 250 ms flush window.
///
/// The body arrives `chunked`, so the transfer encoding's size lines are dropped here rather than
/// left to confuse the frame parser and, more importantly, the failure message: what this test
/// reports has to be what a subscriber actually read. A size line is unambiguous — every real line
/// in an event stream starts with `id:`, `event:`, `data:` or `:`.
async fn drain(reader: &mut BufReader<TcpStream>, budget: Duration) -> String {
    fn is_chunk_size(line: &str) -> bool {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_hexdigit())
    }

    let deadline = tokio::time::Instant::now() + budget;
    let mut text = String::new();
    while tokio::time::Instant::now() < deadline {
        let mut line = String::new();
        match tokio::time::timeout(Duration::from_millis(300), reader.read_line(&mut line)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(_)) if is_chunk_size(&line) => {}
            Ok(Ok(_)) => match line.strip_suffix("\r\n") {
                Some(head) => {
                    text.push_str(head);
                    text.push('\n');
                }
                None => text.push_str(&line),
            },
            Ok(Err(error)) => panic!("read failed: {error}"),
            // A quiet tick is not the end of the stream: keep waiting out the budget.
            Err(_) => {}
        }
    }
    text
}

/// One SSE frame as the subscriber received it.
#[derive(Debug)]
struct Frame {
    event: String,
    data: Value,
    raw: String,
}

/// Parses the frames out of the raw stream text. Keep-alive comments carry no `event:` line and
/// drop out here, which is what makes "the frame arrived" assertable rather than inferred.
fn frames(text: &str) -> Vec<Frame> {
    text.split("\n\n")
        .filter_map(|block| {
            let mut event = None;
            let mut data = None;
            for line in block.lines() {
                if let Some(value) = line.strip_prefix("event: ") {
                    event = Some(value.trim().to_owned());
                } else if let Some(value) = line.strip_prefix("data: ") {
                    data = Some(value.trim().to_owned());
                }
            }
            Some(Frame {
                event: event?,
                data: serde_json::from_str(data.as_deref().unwrap_or("null"))
                    .unwrap_or(Value::Null),
                raw: block.trim().to_owned(),
            })
        })
        .collect()
}

fn only<'a>(received: &'a [Frame], event: &str) -> &'a Frame {
    let mut matching = received.iter().filter(|frame| frame.event == event);
    let first = matching.next().unwrap_or_else(|| {
        panic!("the subscriber never received `{event}`; frames: {received:#?}")
    });
    assert!(
        matching.next().is_none(),
        "expected exactly one `{event}`; frames: {received:#?}"
    );
    first
}

/// The committed event as the outbox holds it — what the notification plugin reads.
async fn committed(pool: &PgPool, topic: &str, event_type: &str) -> Value {
    let mut conn = pool.acquire().await.expect("a connection");
    let row = sqlx::query(
        "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 ORDER BY seq DESC LIMIT 1",
    )
    .bind(topic)
    .bind(event_type)
    .fetch_optional(&mut *conn)
    .await
    .expect("the outbox is readable")
    .unwrap_or_else(|| panic!("no committed `{event_type}` on `{topic}`"));
    row.try_get("data").expect("event data")
}

/// One signed-in account buying through the ordinary route, over a real socket.
///
/// Returns the account ULID the sale booked to. The response's own `outcome` is asserted here so
/// that a market which quietly stopped selling — a rejected bid writes no event at all — shows up
/// as a failure about the purchase rather than as a suspiciously private stream downstream.
async fn buy(pool: &PgPool, stack: &Stack, seller: &str, minor: i64, expected: &str) -> String {
    let (token, account) = sign_in(pool, &unique("buyer")).await;
    let (head, answer) = request(
        stack.addr,
        "POST",
        &format!("/v1/sellers/{seller}/bids"),
        Some(&token),
        Some(&bid_body(minor, &unique("k"))),
    )
    .await;
    assert!(head.starts_with("HTTP/1.1 200"), "{head}\n{answer}");
    assert!(
        answer.contains(&format!("\"{expected}\"")),
        "expected `{expected}`: {answer}"
    );
    account
}

/// A stranger watching a seller's public topic learns no account ULID, of any bidder.
///
/// Both shapes, on one connection, in the order a real market produces them: a buy-now names its
/// `buyer`, and the outbid that follows names the `displaced.bidder` it pushed out.
#[tokio::test]
async fn a_public_seller_topic_never_carries_the_buyers_account_id() {
    let _one_dispatcher = ONE_DISPATCHER.lock().await;
    let Some(pool) = pool().await else { return };
    let stack = serve(&pool).await;
    let seller = unique("privseller");
    let topic = format!("seller/{seller}");
    list_time(&pool, &seller, false).await;

    // The attacker subscribes FIRST, with nothing. Everything below happens in front of them.
    let mut spy = watch(stack.addr, &topic).await;

    // A real authed purchase: the buy-now that wins the idle seller's next slot. That sale then
    // opens the round for the NEXT slot, and the two bids after it produce the outbid — which is
    // the only way `displaced.bidder` is ever populated.
    let winner_account = buy(&pool, &stack, &seller, 1_000, "won").await;
    let outbid_account = buy(&pool, &stack, &seller, 1_000, "leading").await;
    let taker_account = buy(&pool, &stack, &seller, 1_500, "leading").await;

    let text = drain(&mut spy, Duration::from_secs(6)).await;
    let received = frames(&text);

    // ── Control: the events REACHED the anonymous subscriber ────────────────────────────────────
    // Without this, every absence assertion below would pass on an empty stream.
    only(&received, "sys.hello");
    let won = only(&received, "time.slot_won");
    let leads: Vec<&Frame> = received
        .iter()
        .filter(|frame| frame.event == "auction.bid_leading")
        .collect();
    assert_eq!(
        leads.len(),
        2,
        "both bids on the open round must reach the watcher; frames: {received:#?}"
    );
    let displacing = leads
        .iter()
        .find(|frame| frame.data["amount_minor"] == 1_500)
        .unwrap_or_else(|| panic!("the displacing bid never arrived; frames: {received:#?}"));

    // ── Control: the PUBLIC facts are all still there ───────────────────────────────────────────
    // A seller's market is public. A fix that redacts by publishing nothing, or by publishing an
    // event a watcher cannot render, fails here rather than passing the assertions below.
    assert_eq!(won.data["seller"], seller.as_str(), "{won:#?}");
    assert_eq!(won.data["amount_minor"], 1_000, "{won:#?}");
    assert_eq!(won.data["currency"], "USD", "{won:#?}");
    assert!(won.data["slot"]["start"].is_string(), "{won:#?}");
    assert!(won.data["slot"]["end"].is_string(), "{won:#?}");
    assert_eq!(
        displacing.data["seller"],
        seller.as_str(),
        "{displacing:#?}"
    );
    assert_eq!(
        displacing.data["minimum_next_bid_minor"], 2_000,
        "{displacing:#?}"
    );
    assert!(
        displacing.data["scheduled_close"].is_string(),
        "{displacing:#?}"
    );
    assert!(
        displacing.data["slot"]["start"].is_string(),
        "{displacing:#?}"
    );

    // ── Control: the identities ARE in the committed row ────────────────────────────────────────
    // The notification plugin reads `ever_now_outbox` directly and resolves its recipients from these
    // two fields, so a redaction that deletes them at the source silently stops the mail. This
    // pins the fix to the seam between the outbox and the hub rather than to the engine.
    let committed_won = committed(&pool, &topic, "time.slot_won").await;
    assert_eq!(
        committed_won["buyer"], winner_account,
        "the committed event must still name the buyer, or notify has nobody to mail"
    );
    let committed_lead = committed(&pool, &topic, "auction.bid_leading").await;
    assert_eq!(
        committed_lead["displaced"]["bidder"], outbid_account,
        "the committed event must still name the displaced bidder, or the outbid mail stops"
    );

    // ── The disclosure ──────────────────────────────────────────────────────────────────────────
    // Stable account ULIDs — the identifier sessions, the wallet and every future purchase key on —
    // must not reach a caller who presented no credential. D74 §2.14.
    //
    // All three are gathered before asserting rather than asserted one at a time: stopping at the
    // first leak would hide the second event shape entirely, and `displaced.bidder` is the harder
    // half to fix. The third name is a *forward* guard — the current leader is disclosed nowhere
    // today, and a redaction must not trade one identifier for another by starting to publish it.
    let mut disclosed = Vec::new();
    for (who, account) in [
        ("the winning buyer", &winner_account),
        ("the displaced bidder", &outbid_account),
        ("the current leader", &taker_account),
    ] {
        if !text.contains(account.as_str()) {
            continue;
        }
        let carrier = received
            .iter()
            .find(|frame| frame.raw.contains(account.as_str()))
            .map_or_else(|| text.clone(), |frame| frame.raw.clone());
        disclosed.push(format!(
            "{who}'s account id `{account}` reached the wire in:\n{carrier}"
        ));
    }
    assert!(
        disclosed.is_empty(),
        "an unauthenticated subscriber to a PUBLIC topic received stable account identifiers \
         (D74 §2.14) — a stranger can watch `{topic}` and correlate a person's purchases over \
         time:\n\n{}",
        disclosed.join("\n\n")
    );
}

/// The escrow gate reaches a public watcher as an envelope and nothing else — not even a slot id.
///
/// The obvious redaction here is the wrong one, and this test exists to stop it being reinstated.
/// The escrow payload names no account: it carries a slot ULID, the seller, the amount and a
/// reason. So allowlisting `slot` looks safe. It is not, for two independent reasons, and only the
/// second is durable:
///
/// 1. Today the slot id is a join key. `GET /v1/slots/{id}` takes no credential and names the
///    buyer, so publishing a slot ULID to a public topic hands a stranger the key to an account.
///    SPEC has that endpoint's missing authorization as its own finding, and fixing it is the right
///    fix for it — this test therefore does NOT assert the join, because a test that asserts a
///    vulnerability exists goes red when someone repairs it and reads as though the repair broke
///    privacy.
/// 2. Independently of that endpoint: "the buyer of slot X refused to confirm the seller showed up"
///    is one buyer's private conduct, and the release reason says which. A named seller's prices
///    are the public board (D34); a named buyer's behaviour is not (D74 §2.14). This reason
///    survives the authorization fix, which is why the empty allowlist is not provisional.
///
/// # Why this drives the seam rather than the HTTP gate
///
/// Confirming through `POST /v1/slots/{id}/confirm` would be the fuller journey, and it is not
/// available to an honest test right now: the gate accepts a confirmation before the slot has
/// happened, which contradicts spec 005 (money is allocated only after the time was given) and is
/// SPEC's separate P0. A privacy test that bought a future slot and immediately confirmed would be
/// GREEN *because* of that defect and would go red when it is fixed. So the release is committed
/// through the outbox writer instead, built by the engine's own `decide_release` so the payload
/// shape is production's rather than one typed out here, and carried by the real relay. That
/// is precisely the seam the redaction lives on, and it has no opinion about when a gate may be
/// answered.
#[tokio::test]
async fn the_escrow_gate_reaches_a_public_watcher_carrying_nothing() {
    let _one_dispatcher = ONE_DISPATCHER.lock().await;
    let Some(pool) = pool().await else { return };
    let stack = serve(&pool).await;
    let seller = unique("escrowseller");
    let topic = format!("seller/{seller}");
    let buyer = unique("01BUYERACCOUNTULID");
    let slot_id = unique("01SLOTULID");

    // The stranger is watching before anything happens, with no credential.
    let mut spy = watch(stack.addr, &topic).await;

    let pending = PendingRelease {
        slot_id: slot_id.clone(),
        seller: seller.clone(),
        buyer: buyer.clone(),
        amount: Money::from_minor(1_000, Currency::Usd),
        charged: Money::from_minor(1_050, Currency::Usd),
        capture_ref: unique("cap"),
        start_at: time::OffsetDateTime::now_utc(),
        end_at: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
    };
    let effects = decide_release(&pending, "confirmed");
    let announcement = effects
        .as_slice()
        .iter()
        .find_map(|effect| match effect {
            Effect::Event(event) => Some(event.clone()),
            _ => None,
        })
        .expect("a release announces itself, or there is nothing to redact");

    {
        let mut conn = pool.acquire().await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        OutboxWriter::append(&mut tx, &announcement)
            .await
            .expect("append");
        tx.commit().await.expect("commit");
    }

    let text = drain(&mut spy, Duration::from_secs(6)).await;
    let received = frames(&text);

    // ── Control: the committed row keeps the whole fact ─────────────────────────────────────────
    // The notify plugin reads `ever_now_outbox` directly, so a redaction that deleted these at the
    // source would silently stop the mail. This pins the fix to the outbox→hub seam.
    let committed_release = committed(&pool, &topic, "escrow.released").await;
    assert_eq!(
        committed_release["slot"], slot_id,
        "the committed release must still name its slot"
    );
    assert_eq!(committed_release["amount_minor"], 1_000);
    assert_eq!(committed_release["why"], "confirmed");

    // ── Control: it REACHED the anonymous subscriber ────────────────────────────────────────────
    // An event that never arrived would satisfy every absence assertion below.
    only(&received, "sys.hello");
    let released = only(&received, "escrow.released");

    // ── The rule ────────────────────────────────────────────────────────────────────────────────
    assert_eq!(
        released.data,
        json!({}),
        "the escrow gate must publish no payload at all; got {released:#?}"
    );
    assert!(
        !text.contains(&slot_id),
        "the slot id reached a public watcher; while `GET /v1/slots/{{id}}` is unauthenticated it \
         is a join key to the buyer's account, and the release reason is private conduct regardless"
    );
    assert!(
        !text.contains(&buyer),
        "the buyer's account ULID reached a public watcher (D74 §2.14)"
    );
}
