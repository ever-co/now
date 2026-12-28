// SPDX-License-Identifier: Apache-2.0
//! `/rt/sse` — the live stream.
//!
//! Server-Sent Events, not `WebSockets`, and the reason is not preference. Once money actions are
//! excluded — they are ordinary idempotent HTTPS requests, never stream messages — **this endpoint**
//! has no client-to-server traffic left. Everything on it is server-to-client fan-out, which is
//! exactly what SSE does: it survives proxies unchanged, it reconnects on its own, and the browser
//! resends `Last-Event-ID` so a resume needs no protocol of our own.
//!
//! **This is one of two lanes, not the only one.** Ruling **D65** puts the assistant on every
//! page, and the assistant *sends* — so a `tokio-tungstenite` WebSocket lane shares the same hub for
//! it. Transport follows **direction**: SSE where the server only pushes, WS where the client also
//! sends. Bidding stays on neither — a bid is a money action, and what reaches this stream is its
//! *consequence* after commit.
//!
//! # Coalescing (ruling D64)
//!
//! Every page is live now, so fan-out costs scale with viewers rather than sellers. The stream
//! therefore flushes on a short window and collapses **gauges** — a rank, a price, a counter — to
//! their latest value within it. **Records are never collapsed**: ten bids are ten facts, and the
//! policy that draws that line lives in `ever_now_realtime::CoalescePolicy`, defaulting to
//! collapse-nothing so an unclassified event type is delivered whole.
//!
//! The window costs up to `FLUSH_WINDOW` of latency and buys an upper bound on frames per second
//! per connection. Below roughly a quarter-second nobody perceives the individual changes anyway,
//! so the latency is spent on frames no one would have seen.
//!
//! # Three headers that are load-bearing
//!
//! - `Cache-Control: no-store` — a cached event stream is a stream that never updates.
//! - `X-Accel-Buffering: no` — a buffering reverse proxy holds frames until its buffer fills,
//!   which turns "live" into "live in thirty-second batches" and looks exactly like a bug in us.
//! - No compression. A compressor buffers to find something to compress, with the same result.
//!
//! # This endpoint takes no credential, and the payloads assume it
//!
//! Any caller may subscribe to any topic, which is right for a market whose pages are public — and
//! it is exactly why nothing that reaches this stream may name a person. The redaction is **not**
//! here: it is applied through `ever_now_realtime::PublicProjection` on the one crossing from the
//! outbox into the hub (D74 §2.14).
//!
//! So everything this handler can see has already been projected — and the reason that holds for a
//! second lane added later is the type, not this comment: the hub accepts only a
//! `ever_now_realtime::PublicEvent`, which nothing but the projection can construct.
//!
//! # The `hello` frame
//!
//! The first frame is written immediately, before any event exists. It proves to the client — and
//! to a human with `curl -N` — that the connection is open and the server is willing, rather than
//! leaving both staring at silence that could equally mean "no events yet" or "hung".

use std::convert::Infallible;
use std::time::Duration;

use axum::{
    extract::{Query, State},
    response::sse::{Event as SseEvent, KeepAlive, Sse},
};
use ever_now_realtime::{CoalescePolicy, Delivery, Hub, coalesce};
use serde::Deserialize;
use tokio_stream::{Stream, StreamExt as _};

use crate::AppState;

/// How long the stream gathers before flushing a collapsed batch.
///
/// 250 ms holds up: below it a board reads as instant, above
/// it the delay starts to be felt on a bid war. It is also comfortably shorter than the interval at
/// which anyone distinguishes one rank change from the next, so the frames it removes are frames
/// nobody was going to see.
///
/// **It is latency we spend deliberately.** A gauge arrives up to 250 ms late; a record arrives up
/// to 250 ms late but *always arrives*. Neither is a correctness change — the alternative is
/// sending every intermediate value to every viewer of a hot tag, which is the `O(viewers × bids)`
/// cost D64's NFR-4 exists to bound.
const FLUSH_WINDOW: Duration = Duration::from_millis(250);

/// The most deliveries gathered before flushing early, regardless of the clock.
///
/// A burst larger than this is flushed immediately rather than held: the window is there to batch,
/// not to build a backlog, and holding a full buffer for the remainder of a tick would add latency
/// without adding any further collapsing.
const FLUSH_MAX: usize = 256;

/// The window a gap's `sys.resync` is spread over: each stream sends it after its own random delay
/// in `[0, RESYNC_SPREAD)`.
///
/// A gap is a whole process losing track of what it heard (its database listener dropped), and it
/// reaches every stream on that process in the same instant. Every board and counter strip answers
/// `sys.resync` by reloading the page, so without the spread a thousand visitors would ask that
/// process for a thousand server renders at once — at the moment it just had database trouble,
/// which is how one gap becomes the next. Spreading it on the server costs the live scripts no
/// bytes (the board's is at 99% of its budget). It costs no honesty either: the stream is told it
/// is not live (`sys.stale`) at once, and only the re-read waits.
pub const RESYNC_SPREAD: Duration = Duration::from_secs(10);

/// A delay in `[0, spread)`, chosen independently for each stream.
fn resync_delay(spread: Duration) -> Duration {
    let millis = u64::try_from(spread.as_millis()).unwrap_or(u64::MAX);
    if millis == 0 {
        return Duration::ZERO;
    }
    Duration::from_millis(
        u64::try_from(ulid::Ulid::new().random() % u128::from(millis)).unwrap_or(0),
    )
}

/// What the pump hands the response: a hub delivery, or this stream's own state.
enum Out {
    Delivery(Delivery),
    /// This process cannot vouch for the stream (`sys.stale`).
    NotLive,
}

/// Query parameters for the stream.
#[derive(Debug, Deserialize)]
pub struct StreamQuery {
    /// Comma-separated topics, e.g. `?topics=board:today,profile:maria`.
    #[serde(default)]
    pub topics: String,
}

impl StreamQuery {
    /// The requested topics, cleaned and de-duplicated.
    ///
    /// Capped, because the topic list arrives from the client: an unbounded list would let one
    /// request open thousands of subscriptions.
    fn topics(&self) -> Vec<String> {
        const MAX_TOPICS: usize = 32;
        let mut seen = Vec::new();
        for topic in self.topics.split(',') {
            let topic = topic.trim();
            if topic.is_empty() || seen.iter().any(|existing| existing == topic) {
                continue;
            }
            seen.push(topic.to_owned());
            if seen.len() >= MAX_TOPICS {
                break;
            }
        }
        seen
    }
}

/// Opens a live stream over the requested topics.
pub async fn stream(
    State(state): State<AppState>,
    Query(query): Query<StreamQuery>,
    headers: axum::http::HeaderMap,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let topics = query.topics();
    // A browser reconnecting an `EventSource` sends the last id it saw, and every stream's first
    // frame carries one (below), so this header is exactly "this page was connected before". What
    // it missed while it was not cannot be replayed yet (spec 004 FR-15), so it is told it is not
    // live and resynchronised, like a page after a gap — not left showing "live" over what it
    // missed.
    let reconnected = headers.contains_key("last-event-id");

    // The hello frame is emitted from the stream itself rather than written ahead of it, so it is
    // ordered before every event on the same connection by construction. Its id is what makes a
    // reconnect recognisable even on a page that never received an event.
    let hello = tokio_stream::once(Ok(SseEvent::default()
        .id("hello")
        .event("sys.hello")
        .data(serde_json::json!({ "topics": topics }).to_string())));

    let mut merged: std::pin::Pin<Box<dyn Stream<Item = Delivery> + Send>> =
        Box::pin(tokio_stream::empty());
    for topic in &topics {
        let subscriber = state.hub.subscribe(topic).into_stream();
        merged = Box::pin(merged.merge(subscriber));
    }

    // Gather on a window, collapse gauges, then forward one delivery at a time.
    //
    // `chunks_timeout` yields whatever has arrived when either bound is hit, so an idle connection
    // costs nothing: with no events there is no chunk, and the keep-alive below is what holds the
    // connection open. A single event on a quiet topic still waits out the window — 250 ms — which
    // is the price of the bound, paid uniformly rather than only under load.
    //
    // A pump task rather than a combinator chain.
    //
    // Flattening `chunks_timeout` in stream-space needs `flat_map`, which tokio-stream does not
    // provide — and pulling in `futures-util` to get one combinator is a dependency bought for
    // syntax. An explicit task is a few more lines and says exactly what happens: gather, collapse,
    // forward one delivery at a time.
    //
    // The channel is **bounded**, like every channel in this codebase: if the client stops reading,
    // back-pressure reaches this task instead of the backlog being charged to server memory.
    //
    // # Noticing a departed client on a topic that never speaks again
    //
    // A failed `send` tells us the client is gone, and that is only half the story: `send` is
    // reached only after a batch arrives, so on a quiet topic — most topics, most of the time —
    // `chunks.next()` would wait for an event that may never come, and the task, its subscribers
    // and their channel slots would stay alive for the life of the process. Every idle browser
    // that closed its tab would leave one behind, and the leak would be invisible precisely
    // because it needs nothing to happen.
    //
    // So the pump waits on the client's departure and the next batch *together*, `biased` toward
    // departure: there is no point spending a flush window collapsing events for a receiver that
    // has already gone.
    //
    // # And then the topic itself
    //
    // Ending the task drops the subscribers, which is necessary and not sufficient — `Hub` keeps a
    // channel per topic, and the endpoint lets any caller name up to 32 arbitrary topic strings, so
    // the map grows with every distinct string anyone has ever asked for. `prune` exists for
    // exactly this, and it only helps if a closed connection actually reaches it. It runs here,
    // after the block that owns the subscribers has ended, so their
    // receiver count is already zero. Pruning a topic another connection is using cannot happen —
    // `prune` keeps anything with a live receiver — and pruning one nobody holds is free, because a
    // later subscriber simply recreates it.
    let (tx, rx) = tokio::sync::mpsc::channel::<Out>(FLUSH_MAX);
    tokio::spawn(pump(
        merged,
        tx,
        state.hub.clone(),
        state.resync_spread,
        reconnected,
    ));

    let events = tokio_stream::wrappers::ReceiverStream::new(rx).map(|out| {
        let delivery = match out {
            Out::Delivery(delivery) => delivery,
            // Live pages show this as "paused, values as of now" and do not reload.
            Out::NotLive => {
                return Ok(SseEvent::default()
                    .event("sys.stale")
                    .data(serde_json::json!({ "reason": "not_listening" }).to_string()));
            }
        };
        Ok(match delivery {
            Delivery::Event(event) => SseEvent::default()
                    // The SSE id is what the browser sends back as Last-Event-ID on reconnect, so
                    // it carries the topic and sequence a resume needs — not a bare ULID.
                    .id(format!("{}:{}", event.topic, event.seq))
                    .event(event.event_type.clone())
                    .data(serde_json::to_string(&event.data).unwrap_or_else(|_| "{}".to_owned())),
            // Told, never silently starved: the client resynchronises from a snapshot.
            Delivery::Lagged { skipped } => SseEvent::default()
                .event("sys.resync")
                .data(serde_json::json!({ "skipped": skipped }).to_string()),
            // This process lost track of what it heard, so how many were missed is unknown.
            Delivery::Gap => SseEvent::default()
                .event("sys.resync")
                .data(serde_json::json!({ "skipped": null }).to_string()),
        })
    });

    Sse::new(hello.chain(events)).keep_alive(
        KeepAlive::new()
            .interval(std::time::Duration::from_secs(15))
            .text("keep-alive"),
    )
}

/// Gathers, collapses and forwards one stream's deliveries until its client leaves, then drops the
/// topics nobody holds any more. Why a task, and why `biased` toward departure: see [`stream`].
///
/// # Live, or not live with a resync owed
///
/// A stream is one or the other. It is **not live** when this process cannot vouch for it (its
/// relay has not heard since its listener was lost, or ever), when a gap reached it, or when it is
/// a reconnect (it missed what happened while it was away). Then it is told so at once —
/// `sys.stale`, which a page shows as "paused" without reloading — and is sent nothing else until
/// its `sys.resync`, which goes out once the process can vouch, after this stream's own delay in
/// `[0, RESYNC_SPREAD)`. Nothing it is not sent meanwhile is lost to it: it re-reads on the resync.
///
/// Not a resync at once: while the process cannot vouch, the page would reload into the same state
/// and be told again; and a gap or a deploy reaches every stream of a process in the same instant.
async fn pump(
    merged: std::pin::Pin<Box<dyn Stream<Item = Delivery> + Send>>,
    tx: tokio::sync::mpsc::Sender<Out>,
    hub: Hub,
    spread: Duration,
    reconnected: bool,
) {
    let mut listening = hub.listening();
    let owed = |vouched: bool| vouched.then(|| tokio::time::Instant::now() + resync_delay(spread));
    {
        let policy = CoalescePolicy::ever_now_defaults();
        let mut chunks = std::pin::pin!(merged.chunks_timeout(FLUSH_MAX, FLUSH_WINDOW));
        let vouched = *listening.borrow_and_update();
        let mut not_live = !vouched || reconnected;
        // When the owed resync goes out: set while not live and vouched for, cleared otherwise.
        let mut resync_at = if not_live { owed(vouched) } else { None };
        let mut open = !not_live || tx.send(Out::NotLive).await.is_ok();
        'pump: while open {
            let batch = tokio::select! {
                biased;
                () = tx.closed() => break 'pump,
                changed = listening.changed() => {
                    if changed.is_err() {
                        break 'pump; // the hub is gone, so the process is ending
                    }
                    let vouched = *listening.borrow_and_update();
                    if not_live {
                        // Lost again while this stream waited its turn: nothing to reload into yet.
                        resync_at = if vouched { resync_at.or_else(|| owed(true)) } else { None };
                    }
                    continue 'pump;
                },
                () = tokio::time::sleep_until(
                    resync_at.unwrap_or_else(tokio::time::Instant::now),
                ), if resync_at.is_some() => {
                    resync_at = None;
                    not_live = false;
                    open = tx.send(Out::Delivery(Delivery::Gap)).await.is_ok();
                    continue 'pump;
                },
                next = chunks.next() => match next {
                    Some(batch) => batch,
                    None => break 'pump,
                },
            };
            // Held while not live: the page says so, and re-reads on the resync.
            if not_live {
                continue;
            }
            for delivery in coalesce(batch, &policy) {
                // A gap arrives once per subscribed topic, in the same instant; the first makes
                // the stream not live, and the rest of the batch is held with everything after it.
                if matches!(delivery, Delivery::Gap) {
                    not_live = true;
                    resync_at = owed(*listening.borrow_and_update());
                    open = tx.send(Out::NotLive).await.is_ok();
                    continue 'pump;
                }
                if tx.send(Out::Delivery(delivery)).await.is_err() {
                    break 'pump; // client gone mid-batch
                }
            }
        }
    }
    hub.prune();
}

#[cfg(test)]
mod tests {
    use super::StreamQuery;

    fn query(topics: &str) -> StreamQuery {
        StreamQuery {
            topics: topics.to_owned(),
        }
    }

    #[test]
    fn topics_are_split_trimmed_and_deduplicated() {
        assert_eq!(
            query("board:today, profile:maria ,board:today").topics(),
            vec!["board:today", "profile:maria"]
        );
    }

    #[test]
    fn a_resync_delay_stays_inside_its_spread() {
        let spread = std::time::Duration::from_millis(50);
        let delays: Vec<_> = (0..200).map(|_| super::resync_delay(spread)).collect();
        assert!(delays.iter().all(|delay| *delay < spread), "{delays:?}");
        // The control: they are spread, not one instant for every stream.
        assert!(delays.iter().any(|delay| *delay != delays[0]), "{delays:?}");
        assert_eq!(
            super::resync_delay(std::time::Duration::ZERO),
            std::time::Duration::ZERO
        );
    }

    #[test]
    fn an_empty_request_subscribes_to_nothing() {
        assert!(query("").topics().is_empty());
        assert!(query("  , ,").topics().is_empty());
    }

    /// The list comes from the client, so it must be bounded: one request must not be able to open
    /// thousands of subscriptions.
    #[test]
    fn the_topic_list_is_capped() {
        let many = (0..500)
            .map(|i| format!("t{i}"))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(query(&many).topics().len(), 32);
    }
}
