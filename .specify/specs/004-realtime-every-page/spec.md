# Feature Specification: The realtime layer, on every page

**Status**: Draft — awaiting approval (constitution principle VI)

**Input**: Ruling **D64** (every page is live — a hard requirement), stated as constitution
principle IV; ruling **D65** (the assistant's shell renders eagerly, its runtime initialises
lazily); the realtime research; spec 001, which builds the client half.

## Baseline: broadcast is replica-safe

Cross-process fan-out is part of the release design, not a future scaling trigger: Ever Now's
target deployment runs multiple API replicas, one per fleet node, and each replica owns a
process-local hub. A single global `dispatched_at` marker would turn the outbox poller into a
competing-consumer queue; whichever process marks a row could be the only process whose hub saw
it. Sticky sessions do not broadcast a fact to the replica holding a stream and do not survive
rolling replacement.

**Replica-safe broadcast is therefore part of Spec 004**, not an optional scale-out feature. The
spec keeps three different meanings apart:

- the committed outbox fact, which may contain private recipient and audit data;
- the canonical anonymous projection, which must classify both payload fields **and the topic**;
- delivery to every live replica, with explicit resynchronisation whenever continuous delivery
  cannot be proved.

Current code and tests are evidence inputs, not blanket completion. The existing hub, coalescer,
single-process dispatcher and SSE framing are useful substrate. They do not prove multi-replica
delivery, safe public envelopes, idle cleanup, reconnect correctness, global pressure bounds,
graceful rolling drain or the required measured fan-out.

### Decisions which block implementation

1. **Command transport contradiction (recommended resolution stated, not assumed).** Constitution
   principle IV lines 128–131 names bidding and acting dashboards as WebSocket clients, while lines
   147–150 in the same principle require money actions to use ordinary idempotent HTTPS. The
   recommended correction is to remove bidding/ordinary dashboard actions from the WebSocket
   example: bid commands stay HTTPS and only committed consequences reach SSE; the assistant/chat
   may use WS when their owning feature exists. That correction must be explicitly approved
   (or define a conflicting command protocol) before FR-2/FR-7 and implementation can freeze.
2. **Meaning of “every page.”** It must be confirmed whether D64 means every route with mutable
   current-state data, or literally injects a live global value into historical daily boards,
   login, legal and documentation routes. Historical boards are intentionally frozen today;
   Spec 004 does not invent docs/legal counters or an anonymous stream for private dashboard data.
   [route-coverage.md](route-coverage.md) is the approval inventory.
3. **Launch bounds/evidence.** Connection/subscriber/topic limits, trusted-client behavior,
   latency/resource/reconnect/soak thresholds and evidence retention remain the explicit checklist
   gates CHK029–CHK031.
4. **UTC archive cutover budget.** Exact `day_close` provenance requires a database cutover barrier
   shared by every writer that can change a rendered board field. Its pre-boundary acquisition
   lead, maximum write-block interval and alert budget need approval; failure to acquire
   before midnight downgrades the capture to `late_recovery_capture` rather than weakening truth.
5. **Launched locales and empty-route behavior.** The finite launch locale set (including the empty
   compatibility default), future locale activation process, unregistered-locale response, and the
   recommended static behavior for a completely unregistered seller handle remain approval items in
   the route matrix. They are explicit gates, not implementation-selected product defaults.

---

## Why this is greenfield, stated up front

> **There is no precedent for this layer in Ever's own earlier code.**
>
> So this rule applies here in full: **the layers with no precedent deserve the
> most scrutiny in review, precisely because there is nothing proven to lean on.** It covers
> Postgres, the ledger and payments, and the fan-out D64 makes mandatory on every page.

---

## What this is

The server half of "every page is live". Spec 001 builds the client half — a ~2 KB patcher that
subscribes and writes into server-rendered DOM without a framework. This spec covers what feeds it.

**The chain is one-directional, and that is the point:**

```text
action → Postgres transaction (domain change + outbox row) → COMMIT
                              ↓
 fail-open outbox broadcaster transaction → id-only NOTIFY + compatibility checkpoint
                              ↓
              every live API replica fetches the canonical committed row
                              ↓
 sealed public policy → bounded per-topic pre-fanout coalescer → local hub → SSE / WS
                              ↓
                gap/reconnect/drain → explicit resync from canonical snapshots
```

**Nothing publishes into the hub except the dispatcher.** That is what makes *"an event on the wire
already happened"* a structural property rather than a convention somebody has to remember.

---

## User Scenarios & Testing *(mandatory)*

### User Story 0 — Every connected replica sees the same committed fact (Priority: P0)

A visitor may land on any API pod. The page must not become stale because a different pod won the
outbox poll race.

**Why this priority**: this is a correctness precondition for every other live-page story in the
real multi-replica deployment.

**Independent Test**: start two API instances with independent hubs against one fresh PostgreSQL
database, connect one anonymous socket to each, commit one public fact, and prove both sockets see
the same `(topic, type, opaque cursor position)` once after commit while internal evidence correlates both deliveries to
the same committed event id. The event id remains internal; the anonymous SSE `id` is a resume
cursor. Kill one replica's database listener, commit a
second fact, restore it, and prove its client receives an explicit resync instruction before it may
present itself as current.

**Acceptance Scenarios**:

1. **Given** two replicas and one committed public fact, **When** both hold a subscriber for its
   topic, **Then** both subscribers receive the fact without relying on polling timing or affinity.
2. **Given** a transaction that rolls back, **When** every replica remains connected, **Then** no
   replica publishes the rolled-back intention.
3. **Given** a replica misses a database notification or restarts, **When** its delivery continuity
   cannot be proved, **Then** it emits `sys.resync` and the client reloads a canonical snapshot;
   silence is not accepted as continuity.
4. **Given** a duplicate wake-up or listener reconnect, **When** the same internal
   `(topic, source_seq)` is observed twice, **Then** the server emits/applies it at most once even
   though randomized AEAD cursor strings for one position need not compare equal.

---

### User Story 1 — A board updates while someone reads it (Priority: P1)

**Acceptance Scenarios**:

1. **Given** a loaded board and a committed rank change, **Then** the row's value updates in place
   with **no reload** and **CLS stays 0**.
2. **Given** the same, **Then** the event reached the client **only after** its Postgres transaction
   committed — asserted by driving a rolled-back transaction and proving nothing was delivered.
   ✅ *Already covered by `db::tests::outbox::a_rolled_back_transaction_publishes_nothing` and the
   real-PostgreSQL `outbox_to_subscriber::a_rolled_back_bid_never_reaches_a_subscriber` control.*
3. **Given** the approved [route coverage matrix](route-coverage.md), **Then** every mutable
   public route has a live event plus atomic snapshot contract, every private/static/historical route
   has its approved classification, and an unclassified new route makes the generated gate red.
4. **Given** a listing, won slot, completed delivery or paid-rank claim changes a public aggregate,
   **Then** the same domain transaction records a `stats.changed` snapshot invalidation; `/stats`
   and the `/about` counter strip refetch one atomic canonical snapshot and patch its exact values.
5. **Given** a claim changes the top-N set/count or a seller's listing, sold-time or earned-money
   fields change, **Then** exact `rank.claimed` board cursors or one bounded durable
   `board.snapshot_changed` cursor on `boards/derived` causes loaded pages to atomically refetch their
   complete board. An unknown row, entry/eviction or field the event cannot prove never leaves the
   stream marked current.
6. **Given** no marketplace mutation around 00:00 UTC, **When** a current-day board, stats/about
   counter strip, daily index or open `/daily/{today}` crosses its server-declared day boundary,
   **Then** it becomes stale before the old scope expires, refetches exactly once per client, binds
   cursors to the new UTC day, and turns the formerly open dated route into immutable history.
7. **Given** any seller listing/market mutation changes mode, floor, escrow, block, slot, auction,
   close or leading/minimum-bid state, **Then** the same transaction records one exact seller-topic
   `market.snapshot_changed`; both canonical and `/t/` alias pages resnapshot and no “refresh to see”
   notice may leave the old market marked current. Opening an auction also emits its declared
   `auction.opened` fact or the registry gate fails.

### User Story 2 — The stream is down (Priority: P1)

**Why P1**: under D64 this is the half that carries the weight. A page that cannot refresh must say
so rather than lie quietly.

**Acceptance Scenarios**:

1. **Given** the stream is blocked — corporate proxy, JS off, an old browser — **Then** every page
   still renders and reads correctly.
2. **Given** a live value that cannot be refreshed, **Then** it degrades to an explicit
   **"as of {time}"** and **never** to a stale number presented as current. **Control**: render the
   last value with no label → red.
3. **Given** any money action, **Then** it travels as an ordinary idempotent HTTPS request and
   **never** over the stream.

### User Story 3 — A hot auction does not cost what it looks like it costs (Priority: P1)

A tag is trending. Hundreds of viewers hold a connection; bids arrive several a second.

**Acceptance Scenarios**:

1. **Given** several `rank.claimed` public state projections on one board, **Then** subscribers
   receive the latest value **for each seller**, not one value for the whole event type. The full
   committed claim facts remain durable. *Not built: current unit gauges use synthetic event names.*
2. 🔴 **Given** a burst of non-collapsible committed facts such as `time.slot_won`, **Then** every
   one is delivered. Collapsing it is not an optimisation, it is fabricating history. *Current unit
   tests prove a generic fact rule only, not all production emitter classifications.*
3. **Given** an event type the coalescer has not classified, **Then** the coalescer does not
   deduplicate it. This does **not** override the public projection's deny-by-default type/topic
   policy; an unknown public event still emits no anonymous envelope.
4. **Given** a collapsed value among records, **Then** the retained latest gauge keeps its latest
   chronological position. For input sequences `[gauge:1, record:2, gauge:3, record:4]`, output is
   `[record:2, gauge:3, record:4]`, never `[gauge:3, record:2, record:4]`; SSE cursors do not move
   backwards and state does not appear before the fact that caused it.
5. **Given** a subscriber that fell behind, **Then** it is **told it lagged and by how much**, and
   the lag notice is never collapsed or reordered across later state. *Lag signaling exists; the
   control-boundary ordering proof is not built.*

### User Story 4 — One slow client harms nobody (Priority: P1)

**Acceptance Scenarios**:

1. **Given** a subscriber that stops draining, **Then** the backlog is **not** charged to unbounded
   server memory. Bounded channels and the workspace `unbounded_channel` lint are reusable substrate,
   not proof of the complete wire lifecycle.
2. **Given** that stalled subscriber, **Then** an actively draining subscriber on the same topic
   receives every required fact or an explicit resync. *Not built: the current hub test permits the
   nominally healthy receiver to lag because it is not drained during the burst.*

---

### User Story 5 — An anonymous stream never becomes an identity oracle (Priority: P0)

The public stream accepts no credential. A projection which clears `data` but preserves an
identity-bearing topic is still a disclosure.

**Independent Test**: commit a full event carrying known account ULIDs and a private-shaped topic,
then prove the committed row remains complete for authorized consumers while no anonymous socket
receives the private topic, account identifier, slot join key or buyer conduct. A corresponding
known-public event must still render all required market fields.

**Acceptance Scenarios**:

1. **Given** a classified public event, **When** it crosses into the public hub, **Then** only the
   canonical policy's allowed payload paths and allowed public topic grammar survive.
2. **Given** an unknown event type, unknown topic shape or private topic, **When** dispatch runs,
   **Then** no envelope reaches the anonymous hub, the omission is observable and recoverable, and
   the row is not falsely recorded as publicly delivered.
3. **Given** a future publisher in another crate, **When** it tries to mint an event using a custom
   identity-widening projection, **Then** production compilation or the registry gate refuses it;
   test-only customization cannot be enabled by a dependent crate.
4. **Given** an escrow/release fact, **Then** its public projection exposes no slot id, buyer,
   reason or conduct, without requiring premature release or an unauthenticated slot lookup to keep
   the privacy test green.

---

### User Story 6 — Disconnects and rolling releases release resources predictably (Priority: P1)

**Independent Test**: open quiet streams on unique topics, close the clients without publishing a
wake-up event, and prove within a bounded interval that pump tasks, subscriber receivers, topic-map
entries and connection permits return to baseline. Then roll one replica while another serves and
prove jittered reconnect/resync without a synchronized storm.

**Acceptance Scenarios**:

1. **Given** an idle client disconnects, **When** no topic event occurs, **Then** response closure
   terminates its pump and prunes its abandoned topics without waiting for a future send failure.
2. **Given** global or trusted-client connection pressure reaches its configured bound, **When** a
   new stream arrives, **Then** it is refused with a stable retry contract before allocating topic
   subscriptions.
3. **Given** a replica begins graceful drain, **Then** it stops accepting new streams, sends a
   jittered reconnect/resync control to existing clients, and releases them over the configured
   window while readiness is false.
4. **Given** invalid or spoofed forwarded-address metadata, **Then** it cannot evade or concentrate
   pressure limits; proxy trust is explicit configuration.

### Edge Cases

- A fact commits between the server-rendered snapshot and the stream subscription.
- A multi-topic connection has different last-seen sequences for each topic; one global
  `Last-Event-ID` must not silently stand in for a cursor vector.
- Private and public facts interleave on a historical raw seller topic; the anonymous cursor must
  not expose numeric gaps or infer public loss from raw sequence adjacency.
- A listener receives the same wake-up twice, receives wake-ups out of order, or reconnects after
  the database discarded notifications.
- The public policy recognizes an event type but its topic does not match the type's public grammar.
- A topic contains control characters, path traversal syntax, an overlong segment or a stable
  account/email identifier.
- A subscriber disconnects during a flush window, while blocked on a bounded send, or during drain.
- All clients reconnect at the same ingress after a pod or database-listener outage.
- A hot topic and thousands of cold arbitrary topics compete for memory and database work.
- Serialization of one public event fails; other events and observability must continue without
  emitting a malformed partial frame.
- A relevant board writer begins immediately before, during or after the UTC archive cutover; the
  capture either proves an exact barrier or carries weaker provenance.
- A valid BCP47-shaped locale was never launched, or a locale is launched between two UTC closes.
- An unclaimed tag receives its first human or agent claim, and a profile-only seller publishes its
  first listing while the empty state is already loaded.
- A new day appears while a client paginates older `/daily` pages; exclusive cursors neither skip
  nor duplicate a historical date.

---

## Requirements

### Functional

- **FR-1** Every route MUST appear in the approved generated route coverage manifest. Every
  `mutable_public` route is live; historical, private, transactional, static and non-page routes
  MUST use their explicit [route-coverage.md](route-coverage.md) classification rather than an
  invented counter or an anonymous identity-bearing topic. An unclassified route fails the gate.
- **FR-2** **Transport follows direction, not preference.** **SSE** carries committed server-pushed
  consequences — boards, counters, ranks and profile stats. The recommended interpretation of the
  constitution keeps bid and ordinary dashboard commands on idempotent HTTPS and reserves **WS**
  for the assistant/chat or a later genuinely bidirectional non-money consumer. This interpretation
  remains a decision and MUST NOT be implemented as a final command-transport ruling first.

  > ⚠️ **Open conflict.** Constitution principle IV lists **bidding** under
  > the WS lane, but FR-3 and the same principle's closing paragraph say **a bid is a money
  > action, money actions never ride the stream, and they use ordinary idempotent HTTPS**. The
  > recommended resolution is HTTPS for the bid and SSE for its committed consequence — the new
  > price/leader state — but this draft does not silently turn that recommendation into a ruling.
  > Putting a bid on a socket would give it a delivery model with no idempotency key and no status
  > code, which is precisely what the outbox design exists to avoid. **"Acting dashboards" are not
  > a WS occupant for the same reason**: a dashboard that acts is issuing requests, not sending
  > stream messages.
  >
  > **Recommended resolution:** the WS lane has one currently named MVP occupant: the assistant
  > (D65), with chat sharing it if chat is in scope. That is worth stating plainly, because a lane
  > without an implemented occupant should not be built speculatively. Approval must first
  > resolve the contradictory “bidding” example in principle IV.
- **FR-3** The committed **outbox is the only source of domain facts** for public live delivery.
  No route, plugin, replay helper or admin lane may publish an uncommitted domain intention into a
  public hub. Realtime notification/queue pressure MUST NOT roll back or reject the already-durable
  domain/money transaction.
- **FR-4** Fan-out is **per public topic, replica-wide and bounded**. Every live replica must observe
  each committed public fact or explicitly invalidate continuity with `sys.resync`. A lagging
  subscriber is told, not silently starved.
- **FR-5** **Public-lane coalescing is opt-in per event type and canonical state key**, defaulting to
  collapse-nothing. A `Latest` policy supplies a sealed event-specific `state_key`; collapsing by
  only `(topic, type)` is forbidden. `rank.claimed` public state is keyed by seller on the board,
  and `auction.bid_leading` by auction/seller; `time.slot_won`, open/lapse transitions and unknown
  types remain facts unless their owning plugin deliberately versions the contract. Full committed
  facts are never deleted. Retained frames stay in ascending per-topic sequence and a latest state
  frame occupies its last occurrence's position; control frames split/reset collapse windows.
- **FR-6** **Values patch in place; row order does not move under a pointer.** Reordering animates,
  and while a pointer is over a list it defers behind *"new order available"*. Client-side, spec 001.
- **FR-7** Spec 004 MUST NOT build or claim the assistant's **WS** lane before the assistant/action
  feature supplies its real bidirectional consumer. When that owning feature implements D65, its
  shell is server-rendered on every route, its runtime attaches on interaction, and it reuses only
  committed-fact transport primitives from this feature; that dependency does not block release of
  the replica-safe anonymous SSE lane.
- **FR-8** The production public projection MUST be non-widenable per dispatch call. Product-specific
  event/topic/schema/state-key decisions remain in owning plugin manifests (constitution principle
  I); the generic host/realtime security primitive validates them once, composes one immutable
  registry at startup and is the only minter of `PublicEvent`. A caller-configurable runtime builder
  or per-event custom projection is insufficient.
- **FR-9** Public classification MUST bind an event type to both allowed payload paths and allowed
  topic grammar. The registry MUST cover the currently emitted/subscribed `seller/{handle}`,
  `boards/{locale}/{human|agent}` and `board/{tag}/{locale}/{human|agent}` forms, including today's
  empty locale segment, plus the singleton aggregate invalidation topic `stats/global`, without
  accepting arbitrary topics. An unknown/private type or topic publishes no anonymous envelope.
- **FR-10** Rejected/unclassified public events MUST produce a bounded metric and structured,
  secret-safe diagnostic plus an idempotent durable `PublicDeliveryIssue` keyed by committed event
  id and policy version. It MUST NOT mark anonymous delivery successful. After policy repair, a
  bounded operator action reprojects that exact outbox row, or invalidates only the safe declared
  snapshot classes and requires canonical resync; fixing code MUST NOT depend on recreating the
  original ephemeral notification. Pending/resolved status, attempts and audit actor are retained
  without raw topic or payload. Every unresolved issue MUST keep `realtime_ready=false`, refuse new
  anonymous streams, and invalidate active clients before any of them can claim current. If the
  rejected event has no safely declared snapshot class, all anonymous streams resync and remain
  unavailable until audited resolution; ordinary HTTPS stays app-ready.
- **FR-11** The full committed event MUST remain available to authorized consumers such as
  notifications; public redaction MUST occur after commit and before every public hub.
- **FR-12** All API replicas MUST receive a commit-visible wake-up and fetch the canonical row by
  opaque event identity. A retryable publisher MUST scan already-committed outbox rows and emit the
  wake-up in a separate PostgreSQL transaction so old/new application writers behave identically
  and notification-queue saturation cannot abort domain work. Wake-up payloads MUST NOT carry event
  data or personal identifiers.
- **FR-13** Database-listener loss, notification ambiguity and replica restart MUST be detected.
  On any continuity gap, affected clients MUST receive `sys.resync` before the server claims current
  state again.
- **FR-14** Duplicate and out-of-order wake-ups MUST be harmless. Client/application deduplication
  uses stable opaque per-topic cursors and preserves server source order per topic. Numeric
  adjacency is not a client gap detector; listener epoch, publisher state, replay retention and
  snapshot watermark establish continuity.
- **FR-15** Initial subscription and reconnect MUST close the snapshot-to-stream race using a
  per-topic cursor vector and atomic snapshot watermark. The server subscribes/buffers first; every
  canonical snapshot returns data plus per-topic opaque AEAD `through_cursor` minted from raw
  positions read in the same consistent transaction. The client applies the snapshot, closes the old
  stream and reconstructs it with those tokens; only the server decrypts/compares source positions.
  A single cursor for a multi-topic connection, or a snapshot without its watermark, is insufficient.
- **FR-16** An idle response-channel closure MUST terminate the pump while topics are quiet, drop
  every subscriber and prune abandoned topic entries without a later domain event.
- **FR-17** Topic strings MUST be length-bounded, syntax-validated and policy-classified before a
  hub entry is created. The per-request topic cap MUST be supplemented by configured process-wide
  connection/subscriber/topic pressure bounds.
- **FR-18** Pressure refusal MUST happen before subscriptions or replay/database work are allocated
  and return a stable retryable problem response. Live connections, concurrent handshakes, replay
  rows/bytes and snapshot-resync work have separate configured bounds. Trusted-proxy handling MUST
  be explicit and spoof-resistant.
- **FR-19** Graceful drain MUST make readiness false, refuse new streams, send a jittered reconnect
  plus resync control, and close existing streams across a configured bounded interval.
- **FR-20** The native/browser client MUST track a cursor or snapshot watermark for every subscribed
  topic and MUST deduplicate replay/live overlap before mutating the DOM. The URL cursor vector is
  authoritative. Native scalar `Last-Event-ID` MUST never establish multi-topic continuity: the
  server treats it as snapshot-required unless an authoritative vector is present, while the client
  closes failed EventSources and reconstructs them with its stored vector.
- **FR-21** Public snapshots remain canonical. `sys.resync` MUST cause a bounded refetch which
  labels values honestly until the snapshot succeeds; it MUST NOT replay a money action.
- **FR-22** The legacy single-consumer dispatcher/marker MUST remain gated and reversible during
  migration, but it MUST be labelled degraded and MUST NOT report replica-safe/current readiness in
  a multi-replica deployment. Legacy mode forces snapshot/resync honesty; its presence MUST NOT
  allow two realtime writers, cross-environment delivery, or a false realtime PASS.
- **FR-23** Realtime telemetry MUST cover replica/listener health, connections, subscribers,
  topics, queue use, lag, coalescing, rejected events/topics/connections, resyncs, drain duration,
  end-to-end latency and process memory without logging raw credentials or private payloads.
- **FR-24** CI MUST exercise at least two real API processes and one real PostgreSQL database; a
  one-hub unit test cannot satisfy replica delivery.
- **FR-25** The anonymous SSE `id` is an opaque AEAD-encrypted per-topic wire cursor, not a raw source
  sequence or the committed event id. The committed id and raw per-topic sequence remain internal
  for outbox order/deduplication/audit and may appear only in secret-safe evidence. Private event
  interleaving MUST NOT create observable numeric gaps or false resync loops. Every replica uses a
  versioned shared keyring; active/prior-key rotation covers the cursor/replay compatibility window,
  and an expired/unknown key forces snapshot resync without disclosing the plaintext or key.
- **FR-26** Rolling adoption MUST prove the separate broadcast publisher/checkpoint before any
  broadcast replica reports realtime-ready, prove an old application writer wakes every new
  listener, and prove legacy-poll rollback plus broadcast re-adoption without schema/data deletion,
  broadcast-era backlog replay or false continuous state. Broadcast processing advances the legacy
  compatibility checkpoint but that marker is never evidence every replica received the fact.
- **FR-27** The handshake MUST declare a protocol version. Public event schemas and control frames
  remain backward compatible for the approved replay/rolling support window; a breaking
  change uses a new negotiated protocol version while old/new replica and retained-row replay tests
  stay green. Missing **event schema** version is v1, but the currently shipped wire is separately
  `legacy_unversioned`/v0. Formal AEAD wire v1 activates **web-first, API-second**: the new client
  requests v1, applies no domain frame or current state before a v1 `sys.hello`, and stays stale when
  it reaches the old server. The new server rejects missing/unsupported protocol before opening SSE,
  so cached old clients receive `error` and cannot clear stale on `open`. The transition retains
  ingress/admission bounds for their uncontrollable native EventSource retries.
- **FR-28** Native EventSource cannot inspect 429/503 status, problem bodies or `Retry-After` headers.
  Accepted streams therefore carry SSE retry/keepalive policy and drain controls; rejected or failed
  streams use a client-owned bounded exponential jitter policy, remain visibly stale and reconstruct
  with the cursor vector. Browser correctness MUST NOT rely on reading inaccessible response data.
- **FR-29** Snapshot responses MUST expose protocol version and atomic per-topic `through_cursor` via
  the contract extension in `contracts/openapi.yaml`; the initial SSR state either embeds the same
  stamp or starts stale and performs snapshot reconciliation before claiming current.
- **FR-30** Every plugin-generated topic and public payload MUST satisfy its exact declared grammar
  and schema **before** the host applies any DB, ledger, money or outbox effect. Current tag/locale
  inputs require explicit slash, dot/path syntax, control-character, length and canonical-locale
  tests; a successful paid claim MUST NOT degrade later into an unclassified silent public event.
- **FR-31** Capacity coalescing MUST happen once per bounded topic window before subscriber fan-out,
  using the canonical entity state key and preserving every fact/control frame in order. A
  per-subscriber wire-only coalescer may remain as defense in depth but cannot satisfy the fan-out
  performance claim because it still performs one hub send/wake per viewer per input event.
- **FR-32** Mutable derived routes MUST use a transactional snapshot-invalidation effect, not
  inferred deltas. The lower-tier effect contract materializes at most one durable coalescible
  invalidation per approved snapshot family inside the domain transaction; rollback emits none and
  plugins gain no sibling dependency. It MUST NOT enumerate an unbounded seller tag set or acquire
  one topic-sequence lock per claim in a money/domain transaction. At minimum:
  - listing create/update, slot creation, delivery completion/release and paid-rank claim emit
    `stats.changed` on `stats/global`, because they can change current `/v1/stats` fields;
  - paid-rank membership/amount/count changes retain `rank.claimed` on each exact board topic;
  - seller listing/sold/earned/slot changes emit one `board.snapshot_changed` on the singleton
    `boards/derived` topic, which every current-board snapshot/subscription includes alongside its
    exact board topic.
  - every listing/market mode, floor, escrow, block, slot, auction/open/lapse/close and leading/
    minimum-bid mutation emits at most one `market.snapshot_changed` on its exact `seller/{handle}`
    topic; the existing declared `auction.opened` transition gains a real producer.
  Invalidation payloads contain only their approved snapshot class, never a guessed counter, rank,
  membership, sold or earned delta. Clients refetch canonical data plus its atomic topic watermark.
  `rank.claimed` may patch only fields and loaded membership its exact frame proves; unknown seller,
  top-N entry/eviction, total-count or other derived-field changes require snapshot reconciliation.
  Missing any declared mutator or required exact/singleton topic fails the registry/route gate. The
  broader singleton refetch load MUST pass the hot-board/cold-board performance characterization;
  an optimization may later use retryable post-commit impact expansion, but never a silent cap or
  unbounded in-transaction reverse lookup.
- **FR-33** Time-scoped current state MUST expire without requiring a mutation. Every current-day
  board/stats/daily-index/open-dated snapshot carries a server-derived UTC `scope_version`,
  `valid_until` and conservative `refresh_after_ms`; current-day cursor plaintext authenticates that
  scope as well as topic/protocol. The client uses the server duration, not local timezone, marks
  state stale before expiry, and performs one bounded atomic resnapshot. Visibility/focus/pageshow
  rechecks expiry after suspension. Old-day cursors force snapshot-required on the new day. Database
  session timezone is UTC; DST and host/browser clock skew cannot select the day. Past dated boards
  remain immutable, while a loaded `/daily/{today}` transitions from open to frozen history (or the
  approved `/today` redirect behavior) and `/daily` refreshes its day list. Deterministic tests
  cross the boundary with no post-midnight write and with duplicate timers/replicas.
- **FR-34** A past daily board MUST NOT join day-scoped ranks to current lifetime enrichment. An
  additive immutable catalog keyed by `(day, revision)`, manifests keyed by
  `(catalog_id, market, locale)`, and ranked child rows capture every
  rendered paid/sold/earned/listing field atomically with count/digest/provenance. A versioned
  database `ArchiveWriterCapability` is introduced in compatibility mode. New writers begin every
  relevant transaction through one database function which first takes the shared side of a stable
  cutover advisory lock, validates the active capability generation, and only then returns the
  database UTC timestamp/day used by rank and scope writes. `BEFORE` triggers on every rendered-field
  source table reject a missing/wrong transaction-local capability once enforcement activates, so
  an old binary cannot bypass the barrier. Compatibility mode allows old writers but forbids locale
  activation **and any completed archive capture**, including a misleading “late” snapshot that an
  old pre-boundary transaction could mutate afterward. It records backlog/missed-boundary evidence.
  One database activation transaction acquires the exclusive
  cutover key and DML-conflicting locks on every relevant source table, waits pre-existing modifiers
  out, flips the generation to enforcing while new DML remains blocked, and commits. Deployment
  inventory remains required operational evidence, but safety does not trust it alone: a missed old
  instance is rejected by the triggers afterward. An old-writer attempt therefore rolls back with a
  stable retryable upgrade error before any effects.

  The archive worker must acquire the exclusive session
  side **before** 00:00 UTC, hold it across the boundary and one atomic capture transaction, and
  release it immediately afterward. Only that proven cutover is `day_close`; lock acquisition after
  the boundary, missed scheduling or startup recovery is `late_recovery_capture`, and
  pre-feature capture is `activation_capture`, each with actual timestamp and visible weaker copy.
  A writer which waited across midnight MUST use the UTC day returned **after** shared-lock
  acquisition, never a pre-lock application timestamp. A crash releases the session lock. Failure
  to obtain the barrier before the boundary MUST NOT
  block writers indefinitely or be relabelled exact; it alerts and follows the late path.
  Completed-empty is distinct from missing/incomplete/inconsistent. Past handlers resolve the
  audited day head and read only its valid selected catalog/manifests; missing/count/digest failure
  returns unavailable/stale and alerts. Crash before/after
  commit, retry, zero-row, later-current-data mutation, additive rollback and evidence-preserving
  downgrade are mandatory controls.
- **FR-35** Locale scope MUST be finite and versioned. A `LaunchedLocaleRegistry` contains the empty
  compatibility default plus approved canonical locales; every new claim, board read, topic
  and archive scope validates both syntax and registry membership before any DB/ledger/money/outbox
  effect. Each closed day records the exact registry version/digest and requires a completed
  manifest for both markets times every locale in that captured set, including valid empty boards.
  A syntactically valid but unregistered locale returns `unsupported_locale` and is never confused
  with a missing archive. Registry size is capped by an approved configured/database-enforced
  maximum. Activation must run capture-cost evidence for the proposed count and refuse when the
  exact-cutover writer-block budget would be exceeded.

  During additive mixed-writer compatibility, a database trigger still observes each locale-bearing
  old write. A value outside the active registry is retained but atomically creates a pending issue,
  makes affected v1 locale snapshots unavailable and keeps launch readiness degraded. Only enforcing
  generation may reject it before effects and report the locale contract launch-ready; compatibility
  must not silently promise FR-35 while old writers bypass it.

  Activation may seed actually observed **canonical** legacy locales as visibly sourced
  `legacy_observed`. Existing malformed/unbounded TEXT values remain in their source rows and create
  durable `LegacyLocaleIssue` evidence with source identity, day, safe digest/length, reason and
  pending/mapped/explicitly-excluded disposition. They are never silently normalized, discarded or
  registered. Pending issues keep affected archive scope unavailable; an additive audited mapping
  to one launched canonical locale or an approved visible exclusion is required before that
  historical catalog can become complete. Future locale additions are explicit versioned activation
  and affect only subsequent day catalogs unless an audited additive backfill is approved.
  One canonical `EffectiveLocaleProjection` is mandatory for today, all-time, tag and archive reads
  and digests: canonical values map to themselves, audited mappings use `mapped_locale`, explicit
  exclusions are omitted but counted, and pending issues make the affected snapshot unavailable.
  Every v1 snapshot exposes non-sensitive `data_quality` with mapped/excluded counts; an excluded
  result is visibly labelled and cannot look like ordinary exact/activation data. A mapping version
  becomes immutable once a catalog references it. Correction creates a new immutable
  `LocaleMappingVersion`/decision set and `(day,revision)` archive catalog/manifests, then
  compare-and-sets an audited `ArchiveScopeHead`; old revisions remain reconstructable and a stale
  correction cannot overwrite the selected head. Historical snapshots expose selected revision and
  `legacy_mapping_correction` provenance.
  A newly detected issue which is outside the selected immutable mapping version's scan bound has
  the same unresolved semantics as an explicit pending decision; the selected version is never
  mutated to add it. A later version must decide it before affected reads/readiness recover.
  Revision 1 atomically preserves immutable per-source archive lineage sufficient to replay rank
  contributions and every rendered seller enrichment. A correction derives exclusively from that
  frozen lineage and the superseding mapping version, never from mutable current source tables;
  mapped/excluded facts remain reconstructable even when they did not render in the selected rows.
- **FR-36** Empty mutable route states MUST subscribe before they can become non-empty. A loaded
  unclaimed `/tag/{slug}` obtains canonical zero-row human and agent snapshots and subscribes to
  both predictable exact board topics plus `boards/derived`, then converges on the first claim.
  A registered/profile-only seller with no listing obtains an `unlisted` market snapshot and
  subscribes to `seller/{handle}`, then converges on the first listing. A completely unregistered
  but claimable handle remains the recommended static availability surface with no arbitrary topic
  allocation until navigation after registration; that final state split requires approval.
- **FR-37** Non-page and paginated routes have exact contracts rather than disappearing from “every
  page” evidence. `/og/{name}` and `/og/tag/{name}` are one-shot generated PNG resources with no SSE
  DOM, exact 200/404/content/cache/data-freshness proof and bounded documented staleness. `/out/{id}`
  is a transactional, non-idempotent counted 302 with `no-store`, one increment per accepted HTTP
  request, no automatic retry/prefetch, stored validated destination binding and no anonymous live
  dependency. `/v1/days` returns newest-first pages of at most 100 dates using an exclusive `before`
  cursor and default limit 90: the first page includes the open UTC day and expires at rollover;
  pages selected by `before` contain immutable older dates and do not expire. `next_before` and
  `has_more` provide permanent complete traversal without duplicates or a 90-day history ceiling.

### Non-functional

- **NFR-1** ⚠️ **Fan-out is measured, never assumed** — against the **100k seeded corpus** (D24) at a
  realistic concurrent-viewer count. A live connection per visitor on the crawled, shared SEO surface
  is a different system from one on a dashboard, and a naive broadcast on a hot tag is
  `O(viewers × bids)`. **This measurement does not exist yet and is the largest open risk in this
  spec.**
- **NFR-2** Coalescing is **reported, not inferred** — `CoalesceReport` carries received vs emitted,
  so the budget is a number rather than an impression. ✅ *Built.*
- **NFR-3** The bounded channel depth is a **configured** value, not a literal.
- **NFR-4** The dispatcher's write path must be modelled against the **measured** ledger write
  serialisation (`crates/ledger/tests/throughput.rs`), which is the real ceiling — control scales
  3.95×, the ledger 1.31×.
- **NFR-5** Public delivery latency MUST be measured from database commit to last required replica
  and from replica receipt to wire frame, with p50/p95/p99 and worst case retained as raw evidence.
- **NFR-6** The release gate MUST include hot-topic fan-out, high-cardinality cold topics, slow
  consumers, duplicate/out-of-order wake-ups, database-listener interruption, reconnect storm,
  rolling drain and a soak long enough to reveal task/topic/memory growth.
- **NFR-7** Connection, topic, subscriber, memory, CPU, database-connection and notification-rate
  thresholds MUST be approved before a performance run can pass. Until then measurements are
  characterization only.
- **NFR-8** Self-hosting remains app plus PostgreSQL. Replica-safe correctness MUST NOT require a new
  mandatory broker; adding one requires a separately approved architecture decision and fallback.
- **NFR-9** Cursor confidentiality/integrity uses the normal secret configuration path, not a new
  service. All replicas MUST expose the same redacted active/prior keyring fingerprint; cursor key
  values never enter logs, metrics, evidence or source control.
- **NFR-10** `max_launched_locales` is a database-validated configured bound, not merely a finite
  current count. Registry activation measures worst-case two-market empty/non-empty capture work
  under the exact release artifact and MUST refuse a version whose p99 plus safety margin exceeds
  the approved archive writer-block budget.

---

## Verification plan

Every check has a control that must fail (principle VII).

| Claim | Verified by | Control that must fail |
|---|---|---|
| Committed-only delivery | Roll back a transaction, assert nothing delivered | ✅ built |
| Bounded fan-out | Stall a subscriber, assert lag signalled | Bounded hub substrate exists; full wire proof is unbuilt |
| Isolation | Drain one receiver continuously while another stalls; healthy receiver gets every fact or explicit resync | Current hub test does not drain the healthy receiver and is not proof |
| State keys isolate entities | Interleave two sellers' `rank.claimed` on one board; retain latest for both | Collapse by `(topic,type)` → one seller disappears |
| **Facts never collapse** | Burst of `time.slot_won` → all delivered | Classify it Latest → **red** |
| Unclassified coalescing | A novel event type is not deduplicated, while public policy still denies its envelope | Flip either default → red |
| Causal order preserved | Latest retained gauge stays at its chronological sequence position | Overwrite its first vector slot → `[3,2,4]` and red |
| Lag notice intact | Notice keeps position, never collapsed | Treat it as collapsible → red |
| Stream-down honesty | Kill the stream; assert "as of {time}" | Leave the value unlabelled → red |
| Route matrix enforced | Drive event/snapshot for mutable routes and class-specific no-stream/private/historical proof for others | Omit or silently reclassify one route/state → red |
| **Fan-out budget** | ⏳ **Not yet built** — load test at scale | Remove coalescing → rate exceeds budget |
| Multi-replica broadcast | Two API processes, one DB, two sockets receive one committed fact | Restore global competing-consumer polling → one socket misses |
| Realtime fail-open | Saturate/deny NOTIFY publisher commit; domain+ledger+outbox still commit and backlog later recovers | Call NOTIFY in domain transaction → money action fails |
| Listener-gap honesty | Interrupt one listener, commit, reconnect → `sys.resync` + snapshot | Suppress resync → stale/current mismatch |
| Public payload and topic safety | Full private row retained; anonymous wire has only canonical fields/topic | Allow `buyer` or `account/{id}` → red |
| Unknown event recoverability | Unknown/private classification emits no envelope and stays recoverable | Mark it publicly delivered → red |
| Initial/reconnect gap | Commit between snapshot and subscribe; final DOM equals canonical snapshot | Disable cursor/resync handshake → stale |
| Atomic snapshot watermark | Commit during snapshot read; apply snapshot through-cursor then reconstruct/replay | Fetch data and watermark separately → duplicate/lost state |
| Mixed-version adoption | Old writer + new listeners, old/new replicas, retained v1 row replay | App-only notify or incompatible shape → missing/refused frame |
| Public cursor privacy | Interleave private/public raw seller-topic rows; wire cursors reveal no count/gap and do not loop resync | Expose raw seq or infer adjacency → red |
| Legacy rollback checkpoint | Many broadcast-era commits, rollback, forced snapshot, only post-cutover facts stream | Leave `dispatched_at` null → old fact flood/duplicates |
| Pre-fanout capacity | Compare hub sends/wakeups with hot Latest bursts for N viewers | Move coalescing back into subscriber pumps → `O(viewers × inputs)` and red |
| Browser retry honesty | Refused/failed EventSource stays stale and reconstructs with bounded jitter/vector | Depend on inaccessible Retry-After response → uncontrolled retry |
| Idle cleanup | Close quiet socket; task/subscribers/topics/permits return to baseline | Wait only for next send failure → leak |
| Global pressure | Exceed configured bound; refusal occurs before topic allocation | Remove semaphore/admission check → resource count exceeds bound |
| Graceful drain | Two replicas, drain one, jitter reconnect, no stale/current window | Kill all streams together → reconnect spike/control fails |
| Soak stability | Long-running mixed hot/cold workload has bounded resource slope | Reintroduce abandoned topics/tasks → slope gate fails |

---

## What is built, and what is not

| | |
|---|---|
| ✅ **Reusable substrate in the merged code** | Process-local bounded per-topic hub and lag signal; generic coalescing policy/report unit controls; committed outbox and per-topic sequence; single-process dispatcher tests; SSE framing/headers/250 ms flush-window wire test; the default payload projection from `ef76b95`, which removes the two known buyer identifiers while keeping the committed row whole; and `d673b29` quiet response closure plus topic pruning with a real lifecycle test. The public-policy builder/topic handling remain caller-widenable/unclassified, and the narrow cleanup does not supply global connection/trusted-client admission. `599cd9` repairs a shared notify-test drain; it is not replica-fanout evidence. `bcc1e8e` adds an E2E CI lane, whose exact run still must prove fresh artifact/auth posture and terminal success. |
| ⏳ **Not verified/built** | Replica-wide broadcast and listener-gap recovery; canonical sealed payload+topic policy; chronological latest-occurrence coalescing; full connection-lease/process-wide admission/pressure control; per-topic initial/reconnect continuity; graceful drain/readiness; measured multi-replica fan-out/storm/soak; every-route client coverage; the assistant-owned WS lane. |

**The honest coalescing gap:** the 250 ms SSE flush window exists and reduces bursts, but the current
algorithm overwrites the first gauge slot with the latest event. For
`[gauge#1, fact#2, gauge#3, fact#4]` it deliberately returns `[gauge#3, fact#2, fact#4]`, making the
per-topic sequence move backwards and placing state before the fact that caused it. The current
green unit test pins that incorrect contract. FR-5 requires the chronological
`[fact#2, gauge#3, fact#4]` result plus real-wire capacity evidence; until then neither causal order
nor the fan-out budget is verified.

## Plugin surface and ownership

- `ever-now-realtime` owns the generic sealed enforcement/serialization primitive, per-process hub,
  coalescing engine, replica listener and lifecycle metrics; it does not hard-code auction/rank
  product decisions.
- `ever-now-db` owns the commit-visible wake-up/fetch/replay ports and migration-compatible outbox
  evidence; it does not own public policy.
- `ever-now-api` owns SSE admission, cursor/resync protocol, graceful drain and readiness wiring.
- `apps/web` owns per-topic cursor/snapshot reconciliation and honest stale/as-of presentation.
- Plugins own versioned emitted/public event contracts through a lower-tier declarative manifest.
  The host validates and seals those registrations into one immutable registry; plugins do not
  publish directly into a public hub or depend upward on the realtime crate.

## Key entities

- **CommittedEvent**: immutable outbox fact with id, per-topic sequence, topic, type, timestamp and
  full private-capable payload.
- **PublicEventPolicy**: non-widenable mapping from emitted event type to public topic grammar and
  allowed payload paths, plus deliberate private/no-public-delivery classifications.
- **PublicEvent**: value minted only by the canonical policy, carrying an allowed public envelope.
- **BroadcastPublisherState**: durable fail-open scan/checkpoint/backlog state; its NOTIFY transaction
  is separate from domain/money work and keeps the legacy compatibility checkpoint current.
- **ReplicaListenerState**: process-local listener epoch, continuity state and last observed facts;
  a gap forces resync rather than pretending continuity.
- **TopicCursorVector**: last opaque AEAD cursor/snapshot version per subscribed topic; only the
  server decrypts source position.
- **SnapshotWatermark**: canonical snapshot plus per-topic `through_cursor` minted from source
  positions captured in one SQL statement or read-only REPEATABLE READ transaction.
- **PublicDeliveryIssue**: durable, idempotent recovery state for a committed event that could not be
  safely projected; supports bounded reproject or safe snapshot invalidation after policy repair.
- **SnapshotInvalidation**: lower-tier transaction effect naming an approved public snapshot class
  and bounded singleton topic; the host writes its typed outbox fact without introducing plugin
  sibling dependencies or unbounded money-path work.
- **LaunchedLocaleRegistry**: finite versioned set of canonical public locale scopes; syntax-valid
  values outside it are unsupported and create neither effects nor archive obligations.
- **ArchiveScopeCatalog**: immutable per-day registry version/digest and exact expected human/agent
  manifest set used to prove complete, empty or missing historical scope.
- **ArchiveCutoverBarrier**: stable shared-writer/exclusive-worker advisory key held across UTC
  midnight and atomic capture; its acquisition evidence is required for `day_close` provenance.
- **ArchiveWriterCapability**: durable compatibility/enforcing database generation plus transaction
  entry function/source triggers which make mixed-version cutover participation enforceable.
- **LegacyLocaleIssue**: additive audit record preserving the source identity and safe digest of a
  malformed retained locale until it is mapped or visibly/explicitly excluded by approved policy.
- **LocaleMappingVersion**: immutable content-digested set of per-issue decisions with an audited
  active pointer; it can supersede but never rewrite a referenced version.
- **ArchiveScopeHead**: per-day compare-and-set pointer to one complete immutable `(day,revision)`
  catalog; append-only head-change audit retains every prior selection.
- **EffectiveLocaleProjection**: versioned canonical view used by every mutable and archive read;
  maps audited legacy rows, counts visible exclusions and refuses pending affected scopes.
- **DataQuality**: non-sensitive exact/mapped/excluded status and reconciled counts carried by every
  v1 snapshot independently from close/late/activation provenance.
- **ConnectionLease**: one admitted stream and its process-wide/per-trusted-client permits,
  subscribers, lifecycle state and drain deadline; it contains no session secret.
- **FanoutEvidence**: exact SHA/artifact/config/corpus/topology plus raw connection, latency,
  resource, storm, drain and soak samples.

## Success criteria

- **SC-001**: In the deterministic two-replica test, 100% of committed public facts reach both
  connected sockets exactly once after deduplication; 0% of rolled-back facts reach either.
- **SC-002**: Interrupting one replica's listener always produces an explicit resync before its
  client returns to current state; no test permits silent loss.
- **SC-003**: All known private identifiers and private-shaped topics are absent from anonymous wire
  captures while the committed rows and authorized projections retain required evidence.
- **SC-004**: After 1,000 quiet connections on unique topics are closed in the test profile, pump,
  subscriber, topic and permit counts return to their pre-test baseline within the configured
  cleanup bound without publishing a wake-up fact.
- **SC-005**: A commit in every snapshot/subscribe/replay boundary schedule converges each client to
  the canonical snapshot with no duplicate fact application.
- **SC-006**: A rolling two-replica drain preserves honest page state and keeps reconnect attempts
  within the approved jitter/rate envelope; a synchronized reconnect control fails.
- **SC-007**: The approved hot/cold/slow/storm/soak profile stays within approved p95/p99
  latency, memory, CPU, database and connection thresholds. Before approval, the result is labelled
  characterization, never PASS.
- **SC-008**: Every required route class has a release-built browser proof for live update and
  stream-down `as of` behavior; zero required cases are skipped, retried away or satisfied by an
  old artifact.
- **SC-009**: A rolling test with an old application writer and new listeners loses zero committed
  public wake-ups; old/new protocol replicas and retained v1 rows either deliver the exact supported
  schema or explicitly resync, and legacy rollback/re-adoption never claims false continuity.
- **SC-010**: Every deterministic commit-during-snapshot schedule converges to the canonical state:
  snapshot values and opaque watermarks come from one consistent read, reconstruction replays each
  later internal source position once, and no at/before position is applied again or exposed.
- **SC-011**: Under the queue-full control, 100% of accepted domain/ledger/outbox transactions still
  commit, public backlog/readiness is observable, and after pressure clears every affected client
  receives a supported frame or explicit snapshot resync without a busy retry loop.
- **SC-012**: Interleaved private/public rows on one historical seller topic expose no raw numeric
  gap or private event count on anonymous wire and cause zero adjacency-driven resyncs.
- **SC-013**: Injecting one unresolved public projection/classification issue makes realtime
  readiness false and all active streams stale/resyncing before any client can claim current;
  audited reproject or snapshot invalidation is required before readiness recovers.
- **SC-014**: Each declared public-stats mutator produces one committed `stats.changed` invalidation
  and every rollback produces zero; after bursts and reconnects, `/stats` and `/about` show exactly
  the same eight counters plus USD currency as one canonical atomic `/v1/stats` snapshot.
- **SC-015**: Top-N entry/eviction, total-claim count, listing/slot state, seconds sold and earned
  money changes each converge every affected loaded board to its canonical atomic snapshot; a
  patcher that ignores an unknown row or omits the `boards/derived` cursor fails the gate. With a
  high-tag-count seller, invalidation remains one bounded domain-transaction row/sequence lock and
  the measured downstream refetch fan-out is reported against approved limits.
- **SC-016**: With the database clock crossing 00:00 UTC and no new outbox row, every loaded
  current-day route is stale before the old validity window ends and converges to the new atomic
  scope once; old-day cursor replay cannot claim current, `/daily/{old-day}` freezes, and non-UTC
  host/browser timezone or duplicate boundary callbacks do not change the result.
- **SC-017**: Every seller-market mutator and mode transition writes one bounded exact-topic market
  invalidation (and auction opening writes its exact declared fact), rollback writes zero, and both
  canonical/legacy-alias pages converge every rendered field without a reload-only current state.
- **SC-018**: In deterministic writer-before/during/after-midnight schedules, every archive labelled
  `day_close` contains exactly the last state admitted before the exclusive cutover. A new writer
  blocked from 23:59:59 re-derives the new UTC day after lock acquisition; compatibility-mode or
  missed/post-boundary capture produces zero exact labels, and compatibility produces no completed
  archive of any provenance; after enforcement an old writer is
  rejected with zero effects. Writer progress remains bounded and every downgrade alerts as late.
- **SC-019**: For each captured locale-registry version, archive evidence contains exactly two
  complete manifests per launched locale, including zero-row scopes; every unregistered locale is
  rejected before effects with `unsupported_locale` and never increases missing-archive backlog.
  Every malformed retained locale is preserved in source plus a durable pending/mapped/excluded
  issue. Today/all-time/tag/archive reads use one effective-locale projection, exposed mapped/
  excluded counts reconcile with it, and no affected snapshot reports complete while a decision is
  pending or absent from the selected mapping version. A correction replays immutable captured
  source facts, remains unchanged after current-source mutation, adds a reconstructable mapping/
  catalog revision and permits only one compare-and-set head winner. Proven-empty results expose the
  same selected revision/mapping/provenance/quality evidence as non-empty results.
- **SC-020**: Release-built tests prove first-claim/first-listing convergence from already-loaded
  empty routes, exact OG/counting-redirect behavior, and complete duplicate-free `/daily` traversal
  beyond 90 days while a new UTC day is inserted.

## Assumptions and dependencies

- PostgreSQL remains mandatory and is the canonical event/snapshot source; no new mandatory broker
  is assumed.
- The release deployment target has multiple API replicas and can roll them independently; this
  specification does not claim that an Ever Now release is currently deployed.
- Spec 001 owns DOM patching/runtime-free classification; Spec 008 owns immutable release evidence,
  CI aggregation and approved performance thresholds.
- Private account/support streams, notifications and webhooks may reuse committed facts but require
  their own authorization/delivery specs; this anonymous lane does not authorize them.
- The assistant WS lane remains owned by the assistant/action feature. Spec 004 supplies transport
  primitives only when that consumer exists.

## Out of scope

- **Presence.** Its own definition problem — an approximate count must be honestly labelled as one.
- **Webhook/email delivery semantics.** Downstream consumers of the same committed facts are
  specified elsewhere; their existence does not weaken public projection or replica delivery.
- **Money commands over SSE/WS.** Money actions remain idempotent HTTPS/action-layer requests.

## Open questions

1. **What is the fan-out budget?** NFR-1 needs a number to measure against: *how many concurrent
   viewers on the busiest tag must one node hold?* My recommendation is to derive it from the scale
   targets rather than pick it here — but it must be a number before the load test means anything.
2. **The coalescing window**, once the timer exists. The realtime research proposed 250 ms with FLIP animation.
   Recommendation: keep 250 ms; it is below the threshold where a board reads as laggy and well
   above the rate at which anyone perceives individual changes.
3. **Connection-pressure dimensions.** Approve the launch global-per-replica and trusted-client/IP
   bounds, cleanup deadline, reconnect jitter/rate and trusted-proxy source. Recommendation: derive
   them from the Spec 008 capacity profile and ingress topology, then keep them configurable.
4. **Evidence retention.** Approve how long raw fan-out/soak artifacts and privacy wire captures are
   retained. Captures must contain synthetic identifiers only.
5. **Archive cutover budget.** Approve the pre-midnight acquisition lead, maximum duration writers
   may be blocked, and alert threshold. Recommendation: measure the atomic top-25-by-scope capture
   first, then set a small explicit budget with automatic late-provenance fallback rather than an
   unbounded wait.
6. **Launched locale set.** Approve the finite initial registry (always including the empty default)
   and hard maximum, capture-cost safety margin, whether canonical observed legacy values may be
   seeded as `legacy_observed`, and the audited mapping/exclusion policy for malformed retained
   values. No arbitrary valid locale can be treated as launched implicitly.
7. **Completely unregistered seller route.** Recommendation: keep the handle-availability surface
   static and allocate no seller topic until registration; profile-only/registered unlisted sellers
   are live. Approve this boundary or explicitly require live registration transitions.
