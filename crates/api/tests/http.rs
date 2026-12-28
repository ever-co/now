// SPDX-License-Identifier: Apache-2.0
//! HTTP-level tests: the server is started for real and driven over a socket.
//!
//! Calling a handler function directly would test the function; these test the *server* — the
//! router, the layers, and the headers a proxy will actually see. The real-time headers in
//! particular exist to defeat intermediaries, so asserting them anywhere but on a real response
//! would prove nothing.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use ever_now_api::{AppState, router};
use ever_now_core::Event;
use ever_now_realtime::{Hub, PublicProjection};
use serde_json::json;
use time::macros::datetime;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};
use ulid::Ulid;

/// Publishing in these tests goes through a projection, exactly as the relay does — the hub
/// accepts nothing else, because [`PublicProjection::redact`] is the only thing that can mint the
/// `PublicEvent` it takes.
///
/// The two types are classified with the fields these tests assert on. That is deliberate rather
/// than incidental: an unclassified type would arrive with an EMPTY payload, and a test asserting
/// on `amount` would fail loudly — which is the deny-by-default rule working, not a broken test.
fn stream_projection() -> PublicProjection {
    PublicProjection::nothing()
        .publishing("time.bid_placed", &["amount"])
        .publishing("rank.changed", &["position"])
}

/// Starts the server on an ephemeral port and returns its address plus the hub feeding it.
async fn serve() -> (std::net::SocketAddr, Hub) {
    let hub = Hub::new();
    // The posture is stated, not inherited. `AppState::new` reads `EVER_NOW_REQUIRE_AUTH` from the
    // environment, so a shell that happens to export it would silently flip this suite into the
    // closed posture and change what these tests are about. `require_auth.rs` owns that posture
    // deliberately; this file is the open one, and says so.
    let mut state = AppState::new(hub.clone());
    state.require_auth = false;
    // A gap's resync is held back up to 10 s per stream in production; these tests assert what the
    // frame is, not when, so they take it at once.
    state.resync_spread = std::time::Duration::ZERO;
    let app = router(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, hub)
}

async fn get(addr: std::net::SocketAddr, path: &str) -> (String, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .expect("write");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read");
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((text.as_str(), ""));
    (head.to_owned(), body.to_owned())
}

#[tokio::test]
async fn health_answers_without_a_database() {
    let (addr, _hub) = serve().await;
    let (head, body) = get(addr, "/healthz").await;
    assert!(head.starts_with("HTTP/1.1 200"), "got: {head}");
    assert!(body.contains("ok"), "got: {body:?}");
}

#[tokio::test]
async fn version_reports_the_running_build() {
    let (addr, _hub) = serve().await;
    let (head, body) = get(addr, "/healthz/version").await;
    assert!(head.starts_with("HTTP/1.1 200"), "got: {head}");
    assert!(
        body.contains('.'),
        "a version should look like a version; got {body:?}"
    );
}

/// The full live contract on a real connection: the headers that defeat proxy buffering, the
/// immediate hello frame, and a published event arriving as an SSE frame with a resumable id.
#[tokio::test]
async fn the_live_stream_sends_its_headers_a_hello_frame_and_then_events() {
    let (addr, hub) = serve().await;

    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(
            b"GET /rt/sse?topics=board:today HTTP/1.1\r\nHost: localhost\r\n\
              Accept: text/event-stream\r\n\r\n",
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

    let lower = headers.to_lowercase();
    assert!(lower.contains("200 ok"), "got: {headers}");
    assert!(
        lower.contains("content-type: text/event-stream"),
        "got: {headers}"
    );
    // A cached event stream never updates; a buffered one arrives in batches and looks like our bug.
    assert!(lower.contains("cache-control: no-store"), "got: {headers}");
    assert!(lower.contains("x-accel-buffering: no"), "got: {headers}");

    // The hello frame proves the connection is open before any event exists.
    let mut hello = String::new();
    for _ in 0..4 {
        let mut line = String::new();
        if reader.read_line(&mut line).await.expect("read") == 0 {
            break;
        }
        hello.push_str(&line);
        if hello.contains("sys.hello") && hello.contains("data:") {
            break;
        }
    }
    assert!(
        hello.contains("sys.hello"),
        "expected an immediate hello frame; got {hello:?}"
    );

    // Now a real event, published exactly as the relay would.
    hub.publish(stream_projection().redact(Event::new(
        Ulid::new(),
        42,
        "board:today",
        "time.bid_placed",
        datetime!(2026-08-29 12:00:00 UTC),
        json!({ "amount": 9_600 }),
    )));

    let mut frame = String::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let mut line = String::new();
        match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            reader.read_line(&mut line),
        )
        .await
        {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(_)) => {
                frame.push_str(&line);
                if frame.contains("time.bid_placed") && frame.contains("9600") {
                    break;
                }
            }
            Ok(Err(error)) => panic!("read failed: {error}"),
        }
    }

    assert!(
        frame.contains("event: time.bid_placed"),
        "expected the event frame; got {frame:?}"
    );
    assert!(
        frame.contains("9600"),
        "expected the payload; got {frame:?}"
    );
    // The id is what the browser returns as Last-Event-ID, so it must locate the resume point.
    assert!(
        frame.contains("id: board:today:42"),
        "the frame id must carry topic and sequence for resume; got {frame:?}"
    );
}

/// A gap in what this process heard reaches an open stream as `sys.stale` at once (the page is
/// labelled "paused") and then ONE `sys.resync` — the frame every live client answers by
/// re-reading its snapshot — however many topics the stream holds. Nothing goes between the two,
/// and the stream stays open for what comes after.
#[tokio::test]
async fn a_gap_reaches_an_open_stream_as_one_sys_resync() {
    let (addr, hub) = serve().await;
    let mut reader = open_stream(addr, "board:today,profile:maria").await;

    assert_eq!(
        hub.resync_all(),
        2,
        "both of the stream's subscriptions were told"
    );
    let mut frames = read_until(&mut reader, r#""skipped":null"#).await;
    // The control: an event after the resync arrives on the same stream.
    hub.publish(bid(43, 9_700));
    frames.push_str(&read_until(&mut reader, "9700").await);

    let stale = frames
        .find("event: sys.stale")
        .unwrap_or_else(|| panic!("no sys.stale frame: {frames:?}"));
    let resync = frames
        .find("event: sys.resync")
        .unwrap_or_else(|| panic!("no sys.resync frame: {frames:?}"));
    let event = frames
        .find("event: time.bid_placed")
        .expect("the event frame");
    assert!(stale < resync && resync < event, "out of order: {frames:?}");
    assert_eq!(
        frames.matches("event: sys.resync").count(),
        1,
        "one gap, one resync: {frames:?}"
    );
}

/// **Coalescing, proved on the wire rather than in the unit** (ruling D64).
///
/// The unit tests in `ever-now-realtime` prove the collapsing function is correct. This proves the
/// *server* applies it — that the policy is actually wired into the response body and not merely
/// constructed and dropped, which is exactly the kind of thing a unit test cannot notice.
///
/// The bids are the control. If they ever collapse, the stream is deleting facts, and a bid feed
/// that silently loses bids is worse than one that lags.
#[tokio::test]
async fn a_burst_collapses_gauges_on_the_wire_and_never_collapses_records() {
    let (addr, hub) = serve().await;

    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(
            b"GET /rt/sse?topics=board:today HTTP/1.1\r\nHost: localhost\r\n\
              Accept: text/event-stream\r\n\r\n",
        )
        .await
        .expect("write");

    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line).await.expect("read header");
        if read == 0 || line == "\r\n" {
            break;
        }
    }

    // A burst inside one flush window: ten rank changes interleaved with three bids.
    for seq in 1..=10 {
        hub.publish(stream_projection().redact(Event::new(
            Ulid::new(),
            seq,
            "board:today",
            "rank.changed",
            datetime!(2026-08-29 12:00:00 UTC),
            json!({ "position": seq }),
        )));
        if seq % 4 == 0 {
            hub.publish(stream_projection().redact(Event::new(
                Ulid::new(),
                1_000 + seq,
                "board:today",
                "time.bid_placed",
                datetime!(2026-08-29 12:00:00 UTC),
                json!({ "amount": 100 + seq }),
            )));
        }
    }

    // Read until the stream goes quiet — a keep-alive comment means nothing further is coming.
    let mut body = String::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let mut line = String::new();
        match tokio::time::timeout(
            std::time::Duration::from_millis(900),
            reader.read_line(&mut line),
        )
        .await
        {
            Ok(Ok(0)) | Err(_) => break,
            Ok(Ok(_)) => body.push_str(&line),
            Ok(Err(error)) => panic!("read failed: {error}"),
        }
    }

    let ranks = body.matches("event: rank.changed").count();
    let bids = body.matches("event: time.bid_placed").count();

    assert_eq!(
        ranks, 1,
        "ten rank changes are nine stale readings and one truth; got {ranks} frames in {body:?}"
    );
    assert!(
        body.contains("\"position\":10"),
        "the surviving rank must be the LATEST value, not the first; got {body:?}"
    );
    assert_eq!(
        bids, 2,
        "every bid is a fact somebody may be counting — none may be dropped; got {bids} in {body:?}"
    );
}

/// The dev-mail door may only exist where only the machine itself can reach it.
///
/// `EVER_NOW_DEV_MAIL=1` makes `/v1/auth/login` hand the raw magic-link token to an anonymous caller
/// and `/v1/dev/mail?to=` read any address's mailbox — account takeover for everyone on the
/// instance, for anybody who can reach it. Tied to the BIND rather than to an environment name so
/// it cannot be defeated by forgetting to set something.
#[test]
fn the_dev_mail_door_refuses_to_boot_on_a_reachable_address() {
    use std::net::IpAddr;

    let public: IpAddr = "0.0.0.0".parse().expect("addr");
    let refusal = ever_now_api::check_dev_mail_binding(true, public)
        .expect_err("an open mailbox door on a reachable bind must refuse to boot");
    assert!(
        refusal.contains("loopback"),
        "the refusal must say what would make it legal: {refusal}"
    );
    assert!(
        ever_now_api::check_dev_mail_binding(true, "192.168.1.10".parse().expect("addr")).is_err(),
        "a LAN address is reachable too — loopback is the rule, not 'not 0.0.0.0'"
    );

    // The controls, both directions: the door is allowed on loopback (v4 and v6), and a reachable
    // bind is fine when the door is shut — otherwise this guard would just refuse everything.
    assert!(ever_now_api::check_dev_mail_binding(true, "127.0.0.1".parse().expect("addr")).is_ok());
    assert!(ever_now_api::check_dev_mail_binding(true, "::1".parse().expect("addr")).is_ok());
    assert!(ever_now_api::check_dev_mail_binding(false, public).is_ok());
}

/// Opens `/rt/sse` on `topics` and reads up to the end of the hello frame, so every subscription
/// exists before the test acts.
async fn open_stream(addr: std::net::SocketAddr, topics: &str) -> BufReader<tokio::net::TcpStream> {
    open_stream_with(addr, topics, "").await.0
}

/// As [`open_stream`], with extra request headers (each ending `\r\n`); also returns the hello
/// frame as read.
async fn open_stream_with(
    addr: std::net::SocketAddr,
    topics: &str,
    headers: &str,
) -> (BufReader<tokio::net::TcpStream>, String) {
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(
            format!(
                "GET /rt/sse?topics={topics} HTTP/1.1\r\nHost: localhost\r\n\
                 Accept: text/event-stream\r\n{headers}\r\n"
            )
            .as_bytes(),
        )
        .await
        .expect("write");
    let mut reader = BufReader::new(stream);
    let mut hello = read_until(&mut reader, "sys.hello").await;
    hello.push_str(&read_until(&mut reader, "data:").await);
    (reader, hello)
}

/// Reads lines until one contains `needle`, and returns everything read.
async fn read_until(reader: &mut BufReader<tokio::net::TcpStream>, needle: &str) -> String {
    let mut seen = String::new();
    while !seen.contains(needle) {
        let mut line = String::new();
        let read = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            reader.read_line(&mut line),
        )
        .await
        .unwrap_or_else(|_| panic!("no {needle:?} within 5 s; read {seen:?}"))
        .expect("read");
        assert!(read > 0, "the stream closed before {needle:?}: {seen:?}");
        seen.push_str(&line);
    }
    seen
}

/// Everything the stream sends within `window` (longer than the 250 ms flush window).
async fn read_for(
    reader: &mut BufReader<tokio::net::TcpStream>,
    window: std::time::Duration,
) -> String {
    let mut seen = String::new();
    let deadline = tokio::time::Instant::now() + window;
    loop {
        let mut line = String::new();
        match tokio::time::timeout_at(deadline, reader.read_line(&mut line)).await {
            Ok(Ok(read)) if read > 0 => seen.push_str(&line),
            _ => return seen,
        }
    }
}

fn bid(seq: u64, amount: i64) -> ever_now_realtime::PublicEvent {
    stream_projection().redact(Event::new(
        Ulid::new(),
        seq,
        "board:today",
        "time.bid_placed",
        datetime!(2026-08-29 12:00:00 UTC),
        json!({ "amount": amount }),
    ))
}

/// A stream that opens while this process cannot vouch for it — its relay has not heard since the
/// listener was lost — is told it is not live (`sys.stale`) and sent nothing else: no event, and
/// no `sys.resync` for a gap told meanwhile, which would reload the page into the same state. Once
/// the relay hears, it gets the normal `sys.resync`, and events after it.
#[tokio::test]
async fn a_stream_opened_while_not_listening_is_told_so_and_resynced_once_heard() {
    let (addr, hub) = serve().await;
    hub.set_listening(false);
    let mut reader = open_stream(addr, "board:today").await;

    let told = read_until(&mut reader, "not_listening").await;
    assert!(told.contains("event: sys.stale"), "{told:?}");

    hub.publish(bid(1, 1_111));
    assert_eq!(
        hub.resync_all(),
        1,
        "the gap reached the stream's subscription"
    );
    let meanwhile = read_for(&mut reader, std::time::Duration::from_millis(700)).await;
    assert!(
        !meanwhile.contains("event:"),
        "a stream that is not live was sent a frame: {meanwhile:?}"
    );

    hub.set_listening(true);
    let resynced = read_until(&mut reader, r#""skipped":null"#).await;
    assert!(resynced.contains("event: sys.resync"), "{resynced:?}");
    hub.publish(bid(2, 2_222));
    let after = read_until(&mut reader, "2222").await;
    assert!(
        !after.contains("1111"),
        "the held event was sent late: {after:?}"
    );
}

/// The control: a stream that opens while the process can vouch for it is never told it is stale,
/// and gets its events.
#[tokio::test]
async fn a_stream_opened_while_listening_is_live() {
    let (addr, hub) = serve().await;
    let mut reader = open_stream(addr, "board:today").await;

    hub.publish(bid(1, 3_333));
    let frames = read_until(&mut reader, "3333").await;
    assert!(!frames.contains("sys.stale"), "{frames:?}");
    assert!(!frames.contains("sys.resync"), "{frames:?}");
}

/// A gap that leaves the process unable to vouch (the listener lost, not a fetch that failed) turns
/// a live stream into a not-live one rather than reloading it now; the resync waits for the relay
/// to hear. A gap that leaves it able to vouch is the plain `sys.resync` the other test covers.
#[tokio::test]
async fn a_gap_that_leaves_the_process_deaf_makes_a_live_stream_not_live() {
    let (addr, hub) = serve().await;
    let mut reader = open_stream(addr, "board:today").await;

    // The relay's order: the state first, then the gap.
    hub.set_listening(false);
    hub.resync_all();
    let told = read_until(&mut reader, "event: sys.stale").await;
    assert!(!told.contains("sys.resync"), "{told:?}");

    hub.set_listening(true);
    read_until(&mut reader, "event: sys.resync").await;
}

/// A reconnect missed whatever happened while it was away, and nothing can replay it yet (spec 004
/// FR-15). The browser says it is one by sending back the last id it saw — which every page has,
/// because the hello frame carries one — so it is told it is not live and resynchronised, like a
/// page after a gap, rather than shown "live" over what it missed. Events flow after the resync.
#[tokio::test]
async fn a_reconnect_is_told_it_is_not_live_and_resynced() {
    let (addr, hub) = serve().await;
    let (mut reader, _) = open_stream_with(addr, "board:today", "Last-Event-ID: hello\r\n").await;

    let frames = read_until(&mut reader, r#""skipped":null"#).await;
    let stale = frames
        .find("event: sys.stale")
        .expect("told it is not live");
    let resync = frames.find("event: sys.resync").expect("resynchronised");
    assert!(stale < resync, "{frames:?}");

    hub.publish(bid(1, 4_444));
    read_until(&mut reader, "4444").await;
}

/// The control for the reconnect: a first connection sends no `Last-Event-ID`, gets a hello that
/// gives it one to send back, and is live.
#[tokio::test]
async fn a_first_connection_is_live_and_its_hello_carries_an_id() {
    let (addr, hub) = serve().await;
    let (mut reader, hello) = open_stream_with(addr, "board:today", "").await;
    assert!(hello.contains("id: hello"), "{hello:?}");

    hub.publish(bid(1, 5_555));
    let frames = read_until(&mut reader, "5555").await;
    assert!(!frames.contains("sys.stale"), "{frames:?}");
}
