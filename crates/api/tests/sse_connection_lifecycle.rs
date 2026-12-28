// SPDX-License-Identifier: Apache-2.0
//! What a closed connection leaves behind — which must be nothing.
//!
//! `/rt/sse` takes no credential and accepts up to 32 arbitrary topic strings per request, so the
//! cost of a connection that never fully goes away is paid by the server, repeatedly, at whatever
//! rate strangers open them. Two things have to end when a browser closes its tab:
//!
//! 1. **The pump task and its subscribers.** The task learns the client is gone from a failed
//!    `send`, and a `send` only happens after an event arrives. On a quiet topic no event ever
//!    arrives, so without another exit the task waits forever and its `Subscriber` receivers stay
//!    alive with it. This is the failure mode that hides: it needs *nothing to happen*, which is
//!    the normal state of most topics.
//! 2. **The hub's entry for the topic.** `Hub` holds a broadcast channel per topic and creates one
//!    for any string a caller names. `prune` drops the ones nobody is listening to, and it only
//!    helps if a closed connection actually reaches it.
//!
//! # Why this test publishes nothing
//!
//! Deliberately, and it is the entire point. Publishing an event to the topic would make the pump
//! notice the departed client through the send path — a failed `send` — and both the task and the
//! entry would go away even with the bug fully present. A regression test for "the quiet case
//! leaks" that makes a noise is a test that passes against the bug it names.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "assertions in tests are the point"
)]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ever_now_api::{AppState, router};
use ever_now_realtime::Hub;
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::TcpStream;

/// A topic string no other test or run shares, so a count is about this test alone.
fn unique_topic() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() % 1_000_000_000)
        .unwrap_or_default();
    format!("lifecycle-{nanos}-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The server with a hub the test keeps a handle on, so it can read what the hub is holding.
///
/// No database: nothing here touches one, and requiring Postgres would make a pure lifecycle test
/// skippable for a reason unrelated to what it proves.
async fn serve() -> (SocketAddr, Hub) {
    let hub = Hub::new();
    let state = AppState::new(hub.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let app = router(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, hub)
}

/// Opens a stream and reads until the `hello` frame, which proves the subscriptions exist.
async fn open(addr: SocketAddr, topics: &[String]) -> TcpStream {
    // ONE `topics=` parameter, comma-separated — repeating the key would silently subscribe to
    // whichever one serde kept, and the count assertions would then be about a different request
    // than the one this test believes it made.
    let query = format!("topics={}", topics.join(","));
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    stream
        .write_all(
            format!("GET /rt/sse?{query} HTTP/1.1\r\nHost: localhost\r\nAccept: text/event-stream\r\n\r\n")
                .as_bytes(),
        )
        .await
        .expect("write");

    let mut reader = BufReader::new(stream);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the stream never sent its hello frame"
        );
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_secs(2), reader.read_line(&mut line))
            .await
            .expect("the hello frame is written immediately")
            .expect("read");
        assert_ne!(read, 0, "the server closed the connection");
        if line.contains("sys.hello") {
            break;
        }
    }
    reader.into_inner()
}

/// Waits for the hub to reach `want` entries, and returns what it actually held when the wait
/// ended.
///
/// Takes the expected count rather than always waiting for zero so that a test expecting a topic to
/// SURVIVE stops as soon as it does, instead of spending the whole budget waiting for a drain it
/// does not want. It still returns the real count on timeout, so the caller asserts the number
/// rather than a boolean and a failure says what was actually there.
async fn settled_topic_count(hub: &Hub, want: usize, budget: Duration) -> usize {
    let deadline = tokio::time::Instant::now() + budget;
    loop {
        let count = hub.topic_count();
        if count == want || tokio::time::Instant::now() >= deadline {
            return count;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// An idle stream that closes leaves neither a live subscriber nor a topic entry behind.
#[tokio::test]
async fn a_closed_idle_stream_leaves_nothing_in_the_hub() {
    let (addr, hub) = serve().await;
    let topics: Vec<String> = (0..3).map(|_| unique_topic()).collect();

    assert_eq!(
        hub.topic_count(),
        0,
        "the hub starts empty, or the counts below mean nothing"
    );

    let stream = open(addr, &topics).await;

    // ── Control: the subscriptions are REAL ─────────────────────────────────────────────────────
    // Without this, "the hub is empty at the end" would pass on a request that never subscribed to
    // anything — which is the same green for the opposite reason.
    assert_eq!(
        hub.topic_count(),
        topics.len(),
        "the open stream must hold one hub entry per topic it named"
    );

    // The tab closes. Nothing is published — see the module docs.
    drop(stream);

    let remaining = settled_topic_count(&hub, 0, Duration::from_secs(10)).await;
    assert_eq!(
        remaining, 0,
        "a closed idle stream left {remaining} topic(s) in the hub. The pump only notices a \
         departed client when a send fails, and on a quiet topic no send ever happens — so the \
         task, its subscribers and these entries outlive the connection that made them."
    );
}

/// Two connections, and only the one that closed is cleaned up.
///
/// The guard against fixing the leak too enthusiastically: pruning is safe only because it keeps
/// every topic somebody is still listening to. A `prune` that dropped entries by age, or that ran
/// without checking receivers, would pass the test above and silently cut live subscribers off
/// from events — a failure that looks like "the page stopped updating" and is far harder to trace
/// than the leak it replaced.
#[tokio::test]
async fn closing_one_stream_does_not_disturb_another() {
    let (addr, hub) = serve().await;
    let shared = unique_topic();
    let lonely = unique_topic();

    let staying = open(addr, std::slice::from_ref(&shared)).await;
    let leaving = open(addr, &[shared.clone(), lonely.clone()]).await;
    assert_eq!(
        hub.topic_count(),
        2,
        "two distinct topics across the two connections"
    );

    drop(leaving);

    // The shared topic still has a listener, so the hub must keep it: settling to zero here would
    // mean the surviving connection had been quietly cut off.
    let remaining = settled_topic_count(&hub, 1, Duration::from_secs(10)).await;
    assert_eq!(
        remaining, 1,
        "the topic the remaining connection still listens to must survive its neighbour's exit"
    );

    drop(staying);
    assert_eq!(
        settled_topic_count(&hub, 0, Duration::from_secs(10)).await,
        0,
        "and once the last listener goes, so does the entry"
    );
}
