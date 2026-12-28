# The realtime layer

**🔴 Every page is live (D64 — a hard requirement).** There are no static pages: a frozen counter
on a product whose premise is a live auction is not a fast page, it is a wrong one. And — the half
that is now load-bearing — **the stream is never a dependency**: every page renders fully without
it, a live value that cannot refresh degrades to an honest *"as of {time}"* and never to a stale
number presented as current, and **money actions never ride the stream** — bids, captures and
refunds are ordinary idempotent HTTPS requests whose truth arrives in a status code.

This layer is **greenfield**, with no earlier code to build on (spec 004, "Why this is greenfield"),
so it gets the most review scrutiny.

## The chain — one-directional, and that is the point

```text
action → Postgres transaction (domain change + outbox row) → COMMIT
                               ↓
   a dispatcher (in any API pod) marks committed rows, and the same statement
   NOTIFYs their ids on `ever_now_outbox_dispatched`
                               ↓
   every pod's relay hears the ids, fetches the rows, publishes into its own hub
                               ↓
        hub fans out per topic, bounded → coalescer → SSE  (WebSocket: later, same hub)
```

**Nothing publishes into the hub except the relay**
([`crates/realtime/src/relay.rs`](../../crates/realtime/src/relay.rs)). That is what makes *"an
event on the wire already happened"* a structural property rather than a convention: an event
reaches a client only after it is committed and marked, because the announcement commits with the
marking ([`crates/db/src/outbox.rs`](../../crates/db/src/outbox.rs), `mark_dispatched`).

### Every pod, every event (spec 004 US0)

Every API pod (prod 3, stage 2) runs a dispatcher and owns a process-local hub, and a row is marked
by exactly one dispatcher. If the marking pod were also the only one to publish the row, a
visitor whose stream sat on another pod would miss it while the page went on saying "live". So:

- **The dispatcher publishes nothing.** It reads undelivered rows and marks them; the marking
  statement announces exactly the ids it changed, in chunks of at most 200 (5.4 KB, under Postgres'
  8,000-byte payload limit), ids only — no event data, no person. A row both dispatchers read is
  announced once, by the statement that marked it (the lock order is below).
- **Every pod's relay** ([`PgAnnouncements`](../../crates/db/src/announcements.rs)) listens on a
  session connection of its own (`application_name` `ever-now-relay`), fetches the announced rows
  by id on a second one (`ever-now-relay-fetch`, which also sends the heartbeats) — never through
  the request pool, so a busy API cannot hold it up — and publishes them through the public
  projection, in announcement order, each topic's events in sequence order. It remembers the last
  4,096 ids it published and publishes none twice.
- **A gap is told, never absorbed — and not lightly.** When a pod cannot vouch for having heard
  everything — its listener's connection dropped, it heard nothing at all for 20 s (every pod sends
  an empty heartbeat every 5 s, so a connected but deaf listener is caught), an announcement could
  not be read, or its rows could not be fetched within 30 s of retries — every stream on that pod
  is told (below). A failed fetch is retried with backoff first (the rows are durable), and no
  attempt runs past the 30 s. Silence counts only time spent waiting on the listener: what arrives
  while the relay is busy between calls waits on the socket, so a busy relay is not mistaken for a
  deaf listener. A listener that never hears after reopening backs off from 1 s, doubling, to a
  minute, so a deaf one reports at a slowing rate rather than every 20 s; one that hears is healthy
  again at once. Opening is bounded at 10 s (a `PgBouncer` can queue a `LISTEN` for its 120 s
  `query_wait_timeout`), and the relay opens it in the background, so the HTTP server binds
  whatever the pooler does.
- **When a pod vouches for its streams** (`Announcements::listening`): its listener is open, *has
  heard something since it opened* (a heartbeat or rows), and its last fetch did not give up. Open
  alone is not enough: a `LISTEN` through a transaction-mode pooler opens and never hears. And a
  pod that hears what was marked but cannot read it (its fetch connection is broken) would
  otherwise reload every page on it at each announcement; it vouches again when a fetch succeeds,
  or when a heartbeat's probe of the outbox does. The relay keeps the state on the hub
  (`Hub::listening`): false from the relay's construction until the first heartbeat, then
  following the feed.
- **A stream is live, or labelled and owed a resync.** A stream is told it is not live —
  `sys.stale` (`{"reason":"not_listening"}`), which boards, counter strips and the market page show
  as "Live updates paused" and do **not** reload on — when it opens while its pod cannot vouch,
  when a gap reaches it, and when it is a reconnect. A reconnect is recognised by the
  `Last-Event-ID` the browser sends back; every stream's hello frame carries an id (`hello`), so
  every page has one. A reconnect missed what happened while it was away, and nothing replays it yet
  (spec 004 FR-15). After `sys.stale` the stream is sent nothing until its `sys.resync`, which goes
  out once the pod can vouch, after the stream's own random delay in 0–10 s
  (`sse::RESYNC_SPREAD`). Frames flow again after it. So a gap labels the page at once and the
  re-read waits its turn, and a pod that cannot vouch never makes a page reload into the same
  state. The spread exists because every board and strip answers `sys.resync` by reloading, and a
  gap or a deploy reaches every stream of a pod at once. A stream gets one per gap, not one per
  subscribed topic. The counter strip (`/about`, `/stats`) never reloads: every figure it shows is
  a key of `/v1/stats`, so it answers `sys.resync` by re-reading that, which refreshes all of it —
  a reconnect costs those pages one API read, not a server render. It keeps its label while a
  re-read a reconnect scheduled lands after `sys.stale`. The boards' `live.js` reloads at once on the (spread) frame: it is at 2,296 of its
  2,304-byte budget, and the hidden-tab wait needs 28 more. The `sys.stale` listener cost it 5
  bytes. Spec 004's v1 protocol (Draft) would carry the same state in `sys.hello`'s `continuity`.
- The listener needs a **session-mode** connection. The API reaches Postgres through
  `pg-pooler-session` (PgBouncer, `poolMode: session`) on dev, stage and prod (`DATABASE_URL` is
  set from `DATABASE_URL_SESSION` in `apps/ever-now-<env>/deploy-api.json`), and the relay opens
  its own two connections with the pool's options. Through a transaction-mode pooler the `LISTEN`
  would be dropped silently; the heartbeat reports that as a deaf listener.
- **During a rolling deploy from a build without the relay**, the old pods mark rows without
  announcing them, so streams on the new pods miss those events, with no gap, until the last old
  pod is gone (minutes, `maxSurge: 1`); streams on the old pods miss what new pods mark, as they
  always did. Once every pod runs the relay, nothing is missed.
- A replaced listener is dropped and `sqlx` sends `UNLISTEN *` from a task of its own. On a
  half-open socket that write waits for the kernel to give up retransmitting (about 15 minutes at
  Linux's default `tcp_retries2`), then the task and its socket go; the backoff above bounds how
  many can wait at once.

The alternative considered — each pod tailing the outbox by id with its own cursor — was rejected:
a ULID is assigned when the row is written, not when it commits, so a transaction that commits
after a later-numbered one would be skipped by every cursor already past it, silently.

`PassReport` (dispatcher) and `RelayReport` (relay) are returned from every pass and every
announcement so tests assert progress rather than infer it.

Every API pod runs a dispatcher over the one outbox, so two passes often mark overlapping batches.
`OutboxWriter::mark_dispatched` locks its rows **in id order** (`ORDER BY id FOR UPDATE`) before
updating them: a plain `UPDATE … WHERE id = ANY($1)` locks in its plan's order, which flips between
index and heap order with the batch size, and two passes on opposite plans deadlocked
(`crates/db/tests/outbox.rs`, `two_markers_on_opposite_scan_orders_do_not_deadlock`).

## Bounded fan-out and honest lag ([`hub.rs`](../../crates/realtime/src/hub.rs))

One process-local hub holds a **bounded** broadcast channel per topic (`CHANNEL_CAPACITY = 256`).
Why bounded, emphatically: a slow client — a laptop that slept — stops draining while events keep
coming, and with an unbounded channel that backlog is charged to the *server's* memory; one
stalled subscriber on a hot auction can take down the node for everyone.
`tokio::sync::mpsc::unbounded_channel` is banned workspace-wide by lint
([`clippy.toml`](../../clippy.toml)), with a known-bad control proving the ban fires.

Bounded means a slow subscriber eventually misses events — and the design makes the miss
**honest**: `Delivery::Lagged { skipped }` tells the subscriber it fell behind and how far, so it
resynchronises from a snapshot instead of silently rendering a stale board. A client that knows it
is behind is fine; a client that believes stale data is current is the failure this avoids.

## Coalescing — 250 ms, proved on the wire

Under D64, fan-out cost scales with **viewers**, not sellers; a naive broadcast on a hot tag is
`O(viewers × bids)`, and nobody reads 40 ticks a second — sending them is pure cost.

The policy ([`coalesce.rs`](../../crates/realtime/src/coalesce.rs)) draws the line that keeps this
from becoming a data-loss bug:

- A **state/gauge** event carries a current value (a rank, a price, a counter). Ten in a row are
  nine stale readings and one truth — keeping the last is lossless.
- A **record** event carries a thing that happened (a bid was placed). Ten are ten facts;
  collapsing them fabricates history. **Records are never collapsed.**
- The type system cannot tell these apart, so `CoalescePolicy` must — and **the default is to
  collapse nothing**. A new event kind passes through intact until someone deliberately marks it
  collapsible; the opposite default would make every future event type a silent-data-loss
  candidate. The guard test `coalesce::records_of_facts_are_never_collapsed` is one of the repo's
  reference control-verified tests.

The SSE endpoint ([`crates/api/src/sse.rs`](../../crates/api/src/sse.rs)) flushes on
`FLUSH_WINDOW = 250 ms` — latency spent deliberately: below roughly a quarter-second nobody
perceives individual changes, so the window buys an upper bound on frames/sec/connection at no
perceptual cost. The behaviour is **proved on the wire** — asserted against real served responses
(`crates/api/tests/http.rs`, `crates/integration-tests/tests/outbox_to_subscriber.rs`), not
against the coalescer in isolation.

## The SSE endpoint ([`crates/api/src/sse.rs`](../../crates/api/src/sse.rs))

`/rt/sse` is SSE and not WebSockets, and the reason is not preference: once money actions are
excluded, this endpoint has **no client-to-server traffic left**. SSE survives proxies unchanged,
reconnects on its own, and the browser resends `Last-Event-ID` so resume needs no protocol of our
own. Three load-bearing headers: `Cache-Control: no-store` (a cached event stream never updates),
`X-Accel-Buffering: no` (a buffering reverse proxy holds frames until its buffer fills), and the
content type. Deployment consequences (separate unbuffered Ingress for `/rt/*`, SSE drain on
rollout) are in [devops-and-deploy.md](devops-and-deploy.md).

## WebSockets — deliberately unbuilt

Transport follows **direction**: SSE where the server only pushes (boards, counters, ranks —
most pages); `tokio-tungstenite` WebSockets **on the same hub** where the client also sends. The
first occupant of a WebSocket route is the assistant (D65). **Do not build it before the
assistant needs it** — the dependency is in `Cargo.toml` (parity is mandatory) but no WebSocket
route exists, and that is a decision, not an omission. Bidding rides
*neither*: a bid is a money action over HTTPS; what reaches the stream is its consequence after
commit.

## D64 on the client — live ≠ hydrated

A page is server-rendered complete, then patched from the stream by a small client with no
component tree to re-derive — the server already derived it. The framework runtime makes a page
*re-derivable on the client*, which a read surface does not need: removing it removes a cost, not
a capability (spec 001). Values patch instantly and in place, always; **row order never moves
under a pointer** — reordering defers behind a *"new order available"* affordance, because
reordering rows under a finger mid-tap is a mis-click, and on a paid board a mis-click costs
money. Stale is **labelled** ("as of 14:02"), never dimmed and never presented as current. CLS
stays 0 under live updates. The client half — the ~1 KB patcher — is in
[frontend.md](frontend.md).

## What is still open

- **Fan-out measurement (spec 004 NFR-1)** — D64 makes fan-out a Tier-0-grade dependency that
  must be *measured* against the 100k corpus with a realistic concurrent-viewer count; blocked on
  a target viewer count.
- **WebSockets** — wait for the assistant (above).
- A browser that reconnects (a pod restart, the ingress's hourly read timeout) gets no replay
  (spec 004 FR-15). It is told it is not live and resynchronised instead (above), so nothing it
  missed is shown as current; replaying from `Last-Event-ID` would save the re-read.

## Sources

- [`crates/realtime/src/`](../../crates/realtime/src/lib.rs) — `hub.rs`, `dispatcher.rs`, `relay.rs`, `coalesce.rs`, and the crate doc-header
- [`crates/api/src/sse.rs`](../../crates/api/src/sse.rs); [`crates/integration-tests/tests/outbox_to_subscriber.rs`](../../crates/integration-tests/tests/outbox_to_subscriber.rs); [`crates/integration-tests/tests/cross_pod_fanout.rs`](../../crates/integration-tests/tests/cross_pod_fanout.rs); [`crates/db/tests/announcements.rs`](../../crates/db/tests/announcements.rs)
- [`.specify/specs/004-realtime-every-page/spec.md`](../../.specify/specs/004-realtime-every-page/spec.md) — the server half; [`001-static-routes-ship-no-hydration/spec.md`](../../.specify/specs/001-static-routes-ship-no-hydration/spec.md) — the client half
