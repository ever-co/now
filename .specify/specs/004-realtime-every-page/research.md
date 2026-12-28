# Research: replica-safe realtime on every page

This record distinguishes adopted architecture from alternatives. It does not claim the code is
implemented or measured.

## R1 — Broadcast committed event identities through a fail-open outbox publisher

**Decision**: use PostgreSQL `LISTEN`/`NOTIFY` as a **wake-up**, with the outbox row as canonical,
but never call `NOTIFY` inside the domain/money transaction. An additive, retryable broadcast
publisher claims already-committed outbox rows, validates the immutable host-composed public policy,
then calls `pg_notify` with only the opaque event id and advances its broadcast/legacy compatibility
checkpoint in that separate transaction. Every API replica keeps its own listener, fetches the row
by id, applies the same sealed registry, and feeds its local pre-fanout coalescer/hub.

**Why**:

- PostgreSQL is already mandatory in hosted and self-hosted deployments.
- `NOTIFY` is broadcast to every active listener rather than claimed by one consumer.
- Sending only an id stays below payload limits and keeps private data out of broker diagnostics.
- A rolled-back domain transaction creates no outbox row for the publisher to claim.
- Notification-queue saturation fails/retries only the publisher transaction; it cannot roll back a
  purchase, bid, ledger entry or claim which already committed.
- It preserves the durable outbox for replay, notifications and audit.

**Important limit**: `LISTEN`/`NOTIFY` is not a durable queue. A disconnected listener misses
notifications. Listener continuity must therefore be monitored and any gap must force `sys.resync`
plus a canonical snapshot/replay handshake. A listener left inside a transaction can also prevent
notification cleanup, so `pg_notification_queue_usage()` and listener transaction age require
secret-safe metrics/alerts and a queue-full known-bad control. A full PostgreSQL notification queue
can make a transaction which calls `NOTIFY` fail at commit; keeping that call in the separate
publisher is the fail-open boundary. The outbox backlog is retried with bounds/backoff and changes
realtime readiness, never domain commit success. NOTIFY is a latency mechanism, never the source of
truth.

**Rejected alternatives**:

- **Current global `dispatched_at` poller**: competing-consumer semantics publish to whichever
  process wins, not every process.
- **Database trigger or `OutboxWriter` NOTIFY**: both execute in the domain transaction, so
  notification-queue pressure can reject money/domain commits and violates the stream's
  non-dependency rule.
- **Sticky SSE sessions**: affinity cannot deliver a fact to the chosen pod and fails during rolls.
- **Singleton dispatcher**: its in-memory hub is not the other API replicas' hub; a network fan-out
  is still required and the singleton becomes a failure point.
- **Mandatory Redis/NATS/Kafka**: adds a service to the one-command self-host path before existing
  PostgreSQL broadcast is proven insufficient.
- **One durable cursor row per pod name**: autoscaling/rolling identities churn, cleanup becomes a
  correctness problem, and it still needs gap behavior. It may be revisited only with measurement.

## R2 — Close initial and reconnect gaps with per-topic continuity

**Decision**: a live connection carries a last-seen **opaque AEAD-encrypted cursor** per topic, not
one scalar numeric cursor. It encodes server-only source order without revealing raw sequence gaps.
The handler subscribes to the local hub first, replays each topic from the durable outbox, then
merges the buffered live lane while deduplicating stable cursor identity. If the cursor vector is missing,
malformed, older than retained history, over its replay bound, or the listener epoch is uncertain,
the server sends `sys.resync`; the client fetches canonical snapshots and labels state stale until
that succeeds.

**Why**:

- Up to 32 topics share one SSE connection. Browser `Last-Event-ID` represents only the last frame,
  not 32 independent sequences.
- Current private escrow facts share a raw seller topic with public facts. Exposing raw per-topic
  sequence would reveal private-activity gaps and make numeric adjacency a false loss signal. Opaque
  cursors plus server-declared continuity avoid both errors; new producer contracts must place
  private events on typed private topics.
- Subscribing before replay prevents a commit between replay and live attachment from disappearing.
- Replay/live overlap is expected and safe when the server deduplicates by internal per-topic source
  position before minting wire cursors.
- Snapshot resync is the honest fallback for notification loss or truncated history.

**Rejected alternatives**:

- **Emit ids but never read them**: this is decoration, not resume.
- **Clear stale state on `EventSource.onopen`**: transport connectivity is not state continuity.
- **Replay from a single global ULID**: creation order is not guaranteed commit order across
  concurrent transactions, and a global cursor cannot express per-topic state.
- **One EventSource per topic**: multiplies connections and admission pressure and still needs
  snapshot-to-subscribe ordering.

## R3 — Seal the canonical public policy and classify the envelope

**Decision**: production code exposes no arbitrary per-dispatch public field builder. Each owning
plugin declares its versioned topic grammar, committed/public schema, snapshot class and public
coalescing state key through the lower-tier plugin manifest. The host validates all registrations
and seals one immutable registry at startup; generic realtime code enforces it and maps each emitted
type to one of:

- `Public { topic grammar, exact payload projector, coalescing class, snapshot class }`;
- `Private` (deliberately never enters the anonymous hub);
- `Unclassified` (operator-visible, recoverable failure; no anonymous envelope).

The returned `PublicEvent` has no public constructor. Test-only arbitrary fixtures are crate-local
and cannot be activated through a dependency feature. Event contracts are declared at the emitter
boundary and the host refuses undeclared events, so adding a new event cannot silently bypass the
coverage inventory.

**Why**:

- A private tuple field proves only that a constructor ran. If callers can build an allowlist which
  includes `buyer`, the type is not an identity-free guarantee.
- `topic` is part of the public wire envelope. Empty `{}` data does not make `account/{ulid}` safe.
- Exact typed/projector functions are reviewable and make nested-field leakage harder than a broad
  object allowlist.

**Rejected alternatives**:

- **Denylist identity fields**: every new field reopens the leak.
- **Payload-only allowlist**: leaves topic and event metadata unclassified.
- **Unknown event with empty payload**: still leaks a private topic and falsely records public
  delivery. Unknown means no anonymous event plus recovery evidence.

## R4 — Coalesce once before fan-out, with chronological entity keys

**Decision**: each replica batches a bounded per-topic window **before** broadcasting to subscriber
receivers. For each `Latest` `(topic, type, canonical state_key)`, it retains only the last occurrence
at that last occurrence's position. All `Fact` frames stay. Control/lag/resync boundaries flush and
reset the window. Output remains ascending by server source order; only then does the hub fan the
retained batch to viewers. Per-connection buffering remains bounded but is not credited as the
capacity optimization.

Example: `[gauge:1, record:2, gauge:3, record:4]` becomes
`[record:2, gauge:3, record:4]`.

**Why**: overwriting the first vector slot with sequence 3 produces `[3,2,4]`, moves state before
the fact that caused it, and makes SSE ids move backwards. A reverse scan retaining the first seen
collapsible entity key, followed by reversal, is a simple linear implementation. Doing this only in
each subscriber pump still sends/wakes `O(viewers × input events)` and cannot satisfy the dominant
fan-out risk; upstream topic batching reduces that work to `O(input events + viewers × retained
frames)` while preserving every fact.

## R5 — Make connection ownership explicit

**Decision**: each stream owns a `ConnectionLease` acquired before topic subscriptions. It contains
process-global and trusted-client admission permits, subscriber handles, a pump cancellation path,
listener epoch and drain deadline. The pump selects on response-channel closure even when topics are
quiet, then drops subscribers and prunes abandoned entries.

**Why**: waiting for a later `send` failure leaks quiet pump tasks and subscriber receivers. A
per-request 32-topic cap does not bound unlimited requests or unique-topic map growth.

**Proxy rule**: client-address limits use only the socket peer unless the request arrived from an
explicitly configured trusted proxy CIDR. Forwarded headers from arbitrary peers are ignored.

## R6 — Drain rather than drop

**Decision**: on shutdown/roll, readiness turns false first, new streams receive a stable draining
response, and existing streams receive `sys.drain` with server-selected jitter/retry plus resync
instructions. Connections close across a bounded interval inside the deployment grace period.

**Why**: killing every long-lived stream at once creates a reconnect storm against the surviving
replicas and makes transport reconnect look like state continuity.

## R7 — Measure the topology which will ship

**Decision**: the performance gate uses the immutable release artifact, real PostgreSQL, the
production replica count or an approved representative topology, the D24 corpus, hot and cold
topic distributions, slow clients, listener loss, reconnect storm, rolling drain and a soak. It
retains raw samples and exact SHA/digest/config/topology.

No numeric capacity result is PASS until connection, latency, resource, storm, cleanup and soak
thresholds are approved through Spec 008. Lighthouse over a large database is useful but is not
fan-out capacity evidence.

## R8 — Rolling adoption and rollback preserve delivery meaning

**Decision**: add a separate broadcast checkpoint while preserving `dispatched_at` as a legacy
compatibility checkpoint, not proof that every replica received a fact. The new publisher processes
rows from old and new writers because it scans committed outbox state rather than relying on writer
code. After a successful classification/notification transaction it advances both checkpoints;
unclassified rows create durable `PublicDeliveryIssue` state instead.

Rollback to legacy first drains the broadcast publisher. If it cannot drain, a bounded maintenance
cutover briefly blocks outbox inserts, records/counts the remaining rows as snapshot-covered in the
legacy checkpoint, flips the durable mode generation, forces all clients through canonical
snapshot, then releases writers. The legacy poller only sees post-cutover rows. It never republishes
the whole broadcast-era backlog. No row, column or evidence is deleted. Returning to broadcast runs
the old-writer/new-listener and checkpoint adoption matrix again.

**Why**: leaving `dispatched_at` null during broadcast makes a later legacy rollback replay every
broadcast-era row through one hub. Reusing it as a compatibility checkpoint while keeping separate
broadcast/issue evidence preserves rollback without making the old marker a false replica-wide
receipt.

## R9 — Protocol compatibility and browser retry are explicit

**Decision**: `sys.hello` echoes a requested supported protocol version. The shipped wire is named
`legacy_unversioned`/v0; it is not silently relabelled v1. Formal v1 is the AEAD contract. Deploy the
v1-aware **web client first**: it requests `protocol=1`, applies no domain frame or current status
until a formal-v1 hello, times out/closes legacy transport under its bounded policy, and stays visibly
stale against an old server. Then deploy the API: it rejects missing/unsupported protocol before SSE
headers are opened. This is necessary because the shipped old client clears stale on transport
`open`; a 200 degraded stream would therefore be falsely live. Cached old clients receive native
EventSource `error` from the new server and cannot clear stale, while ingress/admission limits bound
their otherwise uncontrollable retry traffic. Public payload/control schemas stay backward compatible
for the approved rolling plus replay-retention window.
Breaking changes increment the protocol; the sealed registry can project retained committed rows to
each supported public version. Historical rows without event schema metadata are v1.

Native EventSource scalar `Last-Event-ID` is never authoritative for a multi-topic stream. The
client owns bounded exponential jitter and reconstructs a failed source using the URL cursor vector;
it does not depend on response status, problem bodies or `Retry-After`, which EventSource does not
expose to JavaScript.

## R10 — Derived route state uses bounded snapshot invalidations

**Decision**: do not make clients infer aggregate/rank/market state from partial deltas. A lower-tier
`SnapshotInvalidation` effect writes at most one typed row per snapshot family in the domain
transaction: `stats/global`, singleton `boards/derived`, and the exact seller topic. Every board
subscribes to its exact board topic plus `boards/derived`; seller pages use their exact topic.
`rank.claimed` patches only state its exact frame proves, while unknown membership/top-N/count and
composed sold/earned/listing changes resnapshot. Market mutations resnapshot and auction creation
also supplies the currently missing declared `auction.opened` producer.

**Why**: resolving every seller tag inside a money transaction is unbounded and can make the action
fail. A single board-derived invalidation preserves bounded writes/locks and reconnect durability;
its broader client refetch amplification is measurable. If it fails the approved budget, only a
durable retryable post-commit impact expansion with readiness/backlog semantics may replace it.
Silently truncating target tags is not an optimization because it lies to omitted clients.

## R11 — UTC scope expiry and historical truth are separate mechanisms

**Decision**: current-day snapshots carry server-derived `scope_version`, `valid_until` and a
conservative `refresh_after_ms`; the scope is authenticated into cursors. The client becomes stale
before expiry and single-flight refetches, rechecking after suspension. `/daily`, current/open dated
boards, today boards and daily stats therefore roll over with no domain mutation and without client
timezone/DST selection. All-time scope does not expire, but still follows rank/derived invalidations.

Past boards stop combining old rank rows with current lifetime enrichment. One atomic
`INSERT … SELECT` transaction creates an immutable scope manifest plus rows. The manifest makes a
completed empty board distinguishable from capture failure and validates row count/digest. Only a
proven close-window capture is `day_close`; delayed recovery is `late_recovery_capture`, and legacy
history is `activation_capture` unless stronger audited history exists. Weaker provenance is visible.
Missing/inconsistent archives make archive readiness and that route fail stale/unavailable rather
than showing mutable data under “frozen” copy.

## R12 — Exact day close needs a writer barrier, not an archive-worker mutex

**Decision**: add a durable database capability generation. New writers enter through a database
function that first takes the shared advisory key, validates the generation and only then returns
database UTC scope time. `BEFORE` triggers on every rendered-field source reject transactions without
that marker in enforcing mode. During mixed-version compatibility, old writers may run but exact
capture and locale activation are disabled. Enforcement activation holds the exclusive cutover key
and DML-conflicting locks on every source table while earlier modifiers drain and the generation
flips; inventory is evidence, not the only safety gate. Thereafter an old writer rolls back before effects. The archive worker
acquires the exclusive session key before midnight, holds it across the boundary and atomic catalog/
manifest/row capture, then releases. Only enforcing generation plus that schedule can claim
`day_close`. Failure to acquire before midnight is an alerted `late_recovery_capture`; a bounded wait
never turns into writer starvation.

**Why**: an archive-only lock merely prevents two archive workers. A listing, slot, rank or ledger
write can still commit at 00:00:00 before `INSERT … SELECT` and contaminate an alleged close image.
The function/trigger/generation plus table-lock activation protocol supplies a database-enforced serial cut even during rolls:
old writers cannot silently bypass enforcement, new relevant writers wait before deriving the UTC
day, and a session crash releases the lock. A request held from 23:59:59 uses the post-acquisition
new day rather than inserting yesterday after its archive committed.

**Rejected alternatives**:

- **Timestamp inside a close window**: timing says when capture ran, not which concurrent commits it
  included.
- **Long-lived archive transaction without writer participation**: MVCC snapshot timing is still not
  a proven business cutoff, and late acquisition can already include post-midnight state.
- **Indefinite exclusive wait**: harms money/domain availability; missed exactness must downgrade
  provenance instead.
- **Application-only shared lock**: an old binary neither takes it nor validates locales, so a roll
  can falsely stamp exact history.
- **Trigger-only lock after day derivation**: it serializes the insert but can carry yesterday's day
  across midnight; the entry function must lock before returning scope time.

## R13 — Finite locale catalogs make archive completeness decidable

**Decision**: a versioned `LaunchedLocaleRegistry` contains the empty default and explicitly
activated canonical locales under a database-enforced configured maximum. Each close atomically
freezes that version/digest into a day catalog whose expected manifests are exactly two markets
times its locale set. Syntactically valid but unregistered locale input fails before effects as
`unsupported_locale`. Activation is refused unless exact-artifact capture evidence at the proposed
count plus safety margin fits the writer-block budget.

Canonical retained values may be `legacy_observed`. Malformed retained TEXT stays in place and gets
a durable `LegacyLocaleIssue`; pending issues keep affected archive history unavailable. Only an
audited additive mapping to a launched locale or approved visible exclusion resolves it. No
invalid value is silently normalized, dropped or counted as a naturally empty scope.

One versioned `EffectiveLocaleProjection` is shared by today, all-time, tag and archive reads and
digests. Mapped rows contribute to their canonical locale everywhere; excluded rows are omitted but
counted; pending affected scopes return unavailable. Every v1 snapshot carries `DataQuality`, so
mapped/excluded counts reconcile with values and an exclusion cannot hide behind ordinary close or
activation provenance. A referenced mapping version is immutable; an issue detected beyond its scan
bound is unresolved until a later version decides it. Revision 1 freezes per-source locale/rank facts
and seller enrichment in immutable lineage. Correction replays only that lineage with a superseding
decision version into a complete `(day,revision)` catalog/manifests, then compare-and-sets an audited
per-day head; old revisions remain reconstructable, later mutable data is irrelevant and a stale
correction loses safely.

**Why**: BCP47 syntax describes an open-ended language. A worker cannot materialize completed-empty
manifests for infinitely many unused strings, so without a finite registry “not launched” and “missed
archive” are indistinguishable. Historical catalogs must not change when a locale launches later.

## R14 — Empty routes subscribe; one-shot resources do not

**Decision**: valid unclaimed tag pages snapshot zero and subscribe to predictable human/agent board
topics plus `boards/derived`. Registered/profile-only sellers snapshot `mode=unlisted` and subscribe
to their seller topic. The recommended completely unregistered handle remains static until a later
navigation after registration, pending approval. Generated OG PNGs and counted `/out/{id}`
redirects receive exact request/cache/side-effect tests but no SSE DOM. `/daily` exposes exclusive
cursor pagination; its first page is time-scoped while older anchored pages are immutable.

**Why**: attaching only after a row exists makes the zero-to-first transition permanently stale.
Conversely, treating every claimable handle, image or redirect as a live topic creates arbitrary
resource pressure and invents a long-lived consumer where a one-shot request is the real contract.
