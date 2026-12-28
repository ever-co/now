# Data model: replica-safe realtime

These are logical contracts. Existing physical tables stay unless an implementation task names an
additive migration. The anonymous live lane never becomes the canonical store.

## 1. CommittedEvent (existing outbox fact)

| Field | Rule |
|---|---|
| `id` | Opaque immutable event id. Wake-ups carry only this value. |
| `topic` | Full internal topic. It may be private; public policy must classify it before wire use. |
| `seq` | Monotonic per topic, assigned atomically by the outbox writer. |
| `event_type` | Declared emitted-event identifier. |
| `schema_version` | Stored positive event schema version; additive column defaults historical/old-writer rows to v1. |
| `data` | Canonical full JSON payload, possibly containing recipient/audit identity. |
| `created_at` | Commit-associated event time used for evidence, never a resume ordering substitute. |
| legacy dispatch fields | Preserved and gated during migration; not evidence every replica delivered. |

**Invariants**:

- Domain change, money/ledger effects and outbox append commit together or not at all.
- `(topic, seq)` is unique.
- A wake-up never carries `data`, topic, email, session, account id or money-provider secret.
- Fetch-by-id returns the exact committed row or a recoverable continuity error.

## 2. EmittedEventContract

Declared by the owning plugin/producer and validated before its effect is committed.

| Field | Rule |
|---|---|
| `event_type` | Stable unique identifier. |
| `owner` | Plugin/core producer id. |
| `schema_version` | Positive version; absent historical registrations/rows are explicitly v1. |
| `visibility` | `public`, `private`, or deliberately `no_public_signal`. |
| `topic_kind` | Named grammar such as `seller_handle`, `board`, or `private_account`; not free prose. |
| `payload_schema` | Schema for the committed full payload. |
| `public_schema` | Exact anonymous payload schema for this version, owned by the plugin manifest. |
| `coalescing` | `Fact` or `Latest { state_key_projector }`; default is Fact/no collapse. |
| `snapshot_class` | Canonical snapshot/read model used after resync, or `none` for private facts. |

**Invariants**:

- The host refuses an event type absent from the producer's manifest before applying any effect.
- A public event contract cannot use a private topic kind.
- A `Latest` state key is deterministic from already-public fields, length-bounded, schema-versioned
  and never caller-provided or identity-bearing.
- Contract registration does not itself make committed fields public.

## 3. PublicEventPolicy

Canonical non-widenable runtime registry composed once by the host from owning-plugin declarations.
The realtime layer owns generic validation, projection enforcement and serialization; it does not
hard-code auction/rank product policy or accept per-dispatch registrations.

| Field | Rule |
|---|---|
| `event_type` / `schema_version` | Must match one declared `EmittedEventContract`. |
| `topic_parser` | Produces a typed public topic or rejects the event. |
| `projector` | Produces an exact public payload shape; no general production field builder. |
| `coalescing` | Must agree with the contract and produce the canonical public state key. |
| `snapshot_class` | Must resolve to the public canonical read model. |
| `policy_version` | Evidence/metric version; not caller-selectable. |

Outcomes are `Public(PublicEvent)`, `Private`, or `Unclassified`. Only `Public` enters a public hub.
`Private` is deliberate silence. `Unclassified` increments bounded diagnostics and remains
recoverable; it is never stamped as successful public delivery.

The launch registry covers the public grammars actually emitted and subscribed today:
`seller/{handle}`, `boards/{locale}/{human|agent}`, and
`board/{tag}/{locale}/{human|agent}`. Current routes use an empty locale segment
(`boards//human`, `board/rust//agent`); the parser must accept that exact compatibility form until
a separately tested producer-and-client migration changes both sides. It must not generalize that
compatibility into arbitrary topic acceptance.

## 4. PublicEvent

| Field | Rule |
|---|---|
| `event_id` | Same committed event id, internal for fetch/dedup/evidence and not serialized anonymously. |
| `topic` | Typed public topic produced by the policy. |
| `source_seq` | Same raw per-topic sequence, internal only; never serialized anonymously. |
| `event_type` | Same declared type. |
| `schema_version` | Version selected by the negotiated protocol registry. |
| `source_ts` | Internal outbox transaction timestamp; not claimed as exact commit time and not serialized on anonymous v1 wire. |
| `data` | Exact projected public payload. |
| `state_key` | Internal canonical coalescing key when `Latest`; omitted from the anonymous wire. |
| `cursor` | AEAD-encrypted wire position minted with topic+protocol as associated data. |
| `policy_version` | Internal evidence metadata; may be omitted from the wire. |

**Invariants**:

- No exported arbitrary constructor exists.
- Only the canonical production policy can mint it.
- Topic and payload are both classified.
- Serialization failure emits no partial frame and is observable without raw payload logging.

The committed `event_id` and raw `source_seq` are internal. The SSE wire `id` is a separately named
AEAD-encrypted cursor; the fields MUST NOT share one type or serialization. The cursor format carries
a non-secret key id plus nonce/ciphertext/tag. Its plaintext contains source position, protocol and
expiry only; topic and protocol are authenticated associated data. Randomized tokens for the same
position may differ, so server-side source-position deduplication happens before serialization.
The browser's visible stream-down “as of” value is the snapshot `generated_at` until live frames
apply, then the local receipt time of the last successfully applied frame. It is explicitly a
last-current observation time, not the outbox transaction timestamp or an asserted commit instant.

## 5. BroadcastPublisherState

Durable public-broadcast operational state, separate from domain transaction success.

| Field | Rule |
|---|---|
| `mode_generation` | Monotonic durable cutover generation for broadcast/legacy adoption. |
| `broadcast_checkpoint` | Last successfully classified/notification-committed source position. |
| `legacy_checkpoint` | Compatibility checkpoint advanced during broadcast; never a replica receipt. |
| `lease_owner` / `lease_until` | Ephemeral bounded publisher claim; takeover-safe, not a singleton SPOF. |
| `backlog_count` / `oldest_age` | Derived from committed rows not yet successfully broadcast or durably classified for recovery. |
| `pending_issue_count` / `oldest_issue_age` | Unresolved public-delivery issues; any positive count degrades realtime continuity. |
| `last_success_at` / `last_error_class` | Secret-safe liveness evidence. |
| `status` | `starting`, `continuous`, `backlogged`, `cutting_over`, `stopped`. |

Every outbox row has additive broadcast processing status/checkpoint evidence. Publisher processes
can compete safely, but a row is notified/checkpointed once per generation or becomes a durable
`PublicDeliveryIssue`. `realtime_ready` becomes false when publisher heartbeat stops or backlog
count/oldest age exceeds approved bounds, **or whenever any issue remains pending**, even if all
listeners remain connected. Killing every publisher while quiet listeners stay healthy and creating
one pending issue while publisher/listeners remain healthy are mandatory known-bad readiness controls.

## 6. ReplicaListenerState

Process-local state, not business data.

| Field | Rule |
|---|---|
| `replica_id` | Ephemeral non-secret instance identity for metrics only. |
| `epoch` | Changes whenever listener continuity is lost/re-established. |
| `status` | `starting`, `continuous`, `gap`, `draining`, `stopped`. |
| `connected_at` | Listener connection time. |
| `last_notification_at` | Health evidence, not proof no event was missed. |
| `gap_reason` | Bounded enum; sanitized. |

Any transition to `gap` invalidates continuity for current streams and triggers `sys.resync`.
Readiness is false while initial listener setup is incomplete or the replica is draining.

## 7. TopicCursorVector

Client/server continuity value with at most the admitted topic count.

| Field | Rule |
|---|---|
| `topic` | Validated public topic exactly matching one subscription. |
| `cursor` | Opaque AEAD token last applied; the client stores but never parses/compares it. |
| `snapshot_version` | Optional read-model version used when replay is unavailable. |

The vector is untrusted input: duplicate/unknown topics, malformed/expired/unknown-key tokens,
oversized encoding and cursors whose authenticated topic/protocol does not match the request are
rejected. The server decrypts and compares internal source positions; the client updates an opaque
cursor only after applying the event.

Native scalar `Last-Event-ID` cannot represent this vector. If it arrives without an authoritative
URL vector, the server may use it only as evidence that continuity is uncertain and MUST require
snapshot reconciliation; it never upgrades the connection to current.

## 8. SnapshotWatermark

One canonical snapshot response, acquired in one SQL statement or an explicit **read-only REPEATABLE
READ** PostgreSQL transaction. Default READ COMMITTED is insufficient because separate SELECTs can
observe different snapshots.

| Field | Rule |
|---|---|
| `protocol_version` | Selected supported public protocol. |
| `snapshot_class` | Approved route/read-model class. |
| `data` | Canonical snapshot payload for that class. |
| `through` | One validated `{ topic, through_cursor }` for every topic represented by `data`. |
| `generated_at` | UTC presentation/evidence time, not a cursor substitute. |
| `scope_version` | Server-derived read scope authenticated into cursors; current-day classes use the UTC date. |
| `valid_until` | UTC expiry for time-scoped current data; null only for explicitly non-expiring classes. |
| `refresh_after_ms` | Conservative server duration that marks the client stale before `valid_until`. |

**Cutover invariant**: the stream subscriptions and bounded live buffers exist before the snapshot
query starts. The snapshot transaction reads canonical data and raw topic positions together, then
mints `through_cursor` tokens after commit. The client atomically replaces local state with `data`,
closes the old stream and reconstructs it with those opaque cursors; the server discards/replays by
decrypted internal source position. The client never compares sequences. A watermark queried
before/after the data in a different snapshot is invalid. Initial SSR either embeds the same stamp
or begins stale and fetches one before claiming current.

For current-day classes, PostgreSQL/session timezone is fixed to UTC and cursor plaintext includes
`scope_version` in authenticated data. At an old scope, replay returns snapshot-required even when
the raw topic position did not change. The browser schedules `refresh_after_ms` from receipt, marks
the old scope stale before UTC expiry, and rechecks on `visibilitychange`, `focus` and `pageshow` so a
suspended tab cannot wake as current. Duplicate callbacks share one in-flight resnapshot. This same
boundary moves a loaded `/daily/{today}` from open to frozen history and refreshes `/daily`; past-day
snapshots have immutable scope versions and no invented live event.

## 9. ConnectionLease

| Field | Rule |
|---|---|
| `connection_id` | Random process-local diagnostic id, not sent as identity. |
| `peer_class` | Direct peer or trusted-proxy-derived client bucket. |
| `topics` | Validated unique public topics. |
| `global_permit` / `client_permit` | Acquired before subscriptions; returned on every exit. |
| `listener_epoch` | Epoch at handshake; a change forces resync. |
| `protocol_version` | Negotiated supported version for control/event serialization. |
| `handshake_permit` / `replay_budget` | Acquired before database replay/snapshot work. |
| `state` | `handshake`, `live`, `stale`, `draining`, `closed`. |
| `opened_at` / `drain_deadline` | Lifecycle evidence. |

Dropping the lease cancels the pump, drops all subscribers, prunes topics and releases permits.

## 10. PublicDeliveryIssue

Additive durable recovery state keyed by `(event_id, policy_version)`; it is not a second event
source and never copies the raw topic or payload.

| Field | Rule |
|---|---|
| `event_id` | References the canonical committed outbox row. |
| `policy_version` | Registry version which rejected/failed the event. |
| `issue_class` | Bounded enum such as `unclassified_type`, `invalid_topic`, `projection_error`, `serialization_error`. |
| `snapshot_classes` | Safe declared public classes to invalidate; never raw private topics. |
| `status` | `pending`, `reprojected`, `snapshot_invalidated`, or `resolved`. |
| `attempts`, `first_seen_at`, `last_seen_at` | Bounded operational evidence. |
| `resolved_by`, `resolution_id` | Audited operator/system action identifiers; no credential. |

Creation is idempotent and occurs whenever public projection cannot safely complete; anonymous
delivery is not marked successful. After a policy/schema repair, a bounded action fetches the exact
outbox row and either reprojects it through the current compatible policy or emits a safe
snapshot-class invalidation to active clients. Restart or loss of the original NOTIFY does not lose
the issue. Repeated failure stays pending with bounded backoff/attempt visibility rather than a busy
loop. The transition into `pending` atomically increments secret-safe readiness state before the
publisher may advance past the row. It sets `realtime_ready=false`, makes `/rt/sse` refuse new
streams and broadcasts `sys.resync` to existing leases. A safely declared set of snapshot classes
may target the control; an unclassified event without such a set invalidates every anonymous lease.
Readiness recovers only after audited `reprojected`/`snapshot_invalidated` resolution and a clean
publisher/listener continuity check.

## 11. SnapshotInvalidation

A lower-tier, plugin-independent effect written inside the owning domain transaction.

| Field | Rule |
|---|---|
| `snapshot_class` | Approved immutable registry key: `public_stats`, `current_boards`, or `seller_market`. |
| `topic` | Registry-derived bounded singleton or exact public seller topic: `stats/global`, `boards/derived`, or `seller/{handle}`. |
| `event_type` | Registry-derived: `stats.changed`, `board.snapshot_changed`, or `market.snapshot_changed`. |
| `state_key` | Registry-owned singleton coalescing key per snapshot family. |
| `payload` | Exact non-sensitive snapshot-class invalidation; no guessed counter/rank/membership delta. |

The auction/rank owners emit this effect for every mutation that can alter the current stats query:
listing create/update, slot creation, transition to delivered/released, and rank claim. They also
emit the seller-board impact for rank membership/amount/count and listing/slot/sold/earned changes.
Rank membership/amount/count already produces `rank.claimed` on the exact global/tag topics. For the
composed listing/slot/sold/earned fields, the host writes one `board.snapshot_changed` row on
`boards/derived`; it never enumerates the seller's possibly unbounded claims or locks one topic
sequence per tag inside the domain/money transaction. The host deduplicates identical
`(event_type, topic, snapshot_class)` invalidations within one action and writes nothing on rollback.
Each listing/market mutator also writes at most one `market.snapshot_changed` on its already-known,
validated `seller/{handle}` topic, so floor, escrow, block, slot, mode, auction/open/lapse/close and
leading/minimum-bid state are reconciled without route-specific guessed patches. Auction creation
also produces the separately declared exact `auction.opened` fact; absence is a manifest control.

The `/v1/stats` snapshot reads all eight counters, currency and the internal `stats/global` source
position in one SQL statement or read-only REPEATABLE READ transaction. Each board snapshot likewise
reads its complete top-N data, total count, exact board-topic position **and `boards/derived` source
position** consistently. Clients subscribe to both topics and use both cursors to merge
invalidation/refetch races. A `rank.claimed` frame cannot by itself prove
top-N membership/eviction, unseen rows, total counts or the composed sold/earned/listing fields; those
paths must reconcile from a snapshot instead of silently ignoring the row.

The singleton intentionally trades targeted invalidation for a bounded write/money path. Load tests
must report its cross-board refetch amplification with hot and cold boards plus a seller having many
current claims. If it exceeds the approved budget, a later design may add durable retryable
post-commit impact expansion whose pending backlog degrades realtime readiness; silently truncating
targets or doing the reverse lookup inside the domain transaction is forbidden.

## 12. ArchiveWriterCapability

A singleton durable rollout generation makes the cutover barrier enforceable across mixed versions.

| Field | Rule |
|---|---|
| `generation` | Monotonic database generation expected by all relevant writer roles. |
| `state` | `compatibility` or `enforcing`; compatibility can accept old writers but can never produce exact close or activate locales. |
| `activated_at`, `activated_by`, `artifact_digest` | Audited enforcement evidence after every old writer/transaction drains. |
| `max_transaction_age_ms` | Drain/activation safety bound included in release evidence. |

New binaries call one database function at the start of each relevant transaction. The function
acquires the shared transaction advisory cutover key, validates `generation`, sets a transaction-
local capability marker, and returns the database UTC timestamp/day. Rank/day scope is derived only
from that returned value. `BEFORE INSERT/UPDATE/DELETE` triggers on every rank, listing, slot and
ledger source used by rendered archives check the marker while `state=enforcing`; locale-bearing
rank triggers also validate active canonical registry membership. In compatibility they allow the
old write but atomically upsert a pending issue for any invalid/unregistered value, so affected v1
reads refuse immediately; in enforcing they reject it. A missing/wrong marker raises
a stable retryable `writer_upgrade_required` error, and an invalid/unregistered locale raises its
exact contract code, rolling back the whole action.
Thus an old binary cannot write through an exclusive cutover or carry a pre-lock day across midnight.

During rollout, `compatibility` is deliberately non-archiving: old writers may continue, archive
readiness reports capability-degraded, no new locale version activates, and no complete exact, late
or activation archive is published. The worker records missed-boundary/backlog evidence because an
old transaction could otherwise commit an already archived day after capture. Enforcement changes through one database activation transaction which takes the
exclusive cutover key plus `LOCK TABLE … IN SHARE MODE` on every relevant source table in one fixed
documented order, waits for earlier
modifying transactions to finish, flips the generation while new DML remains blocked, and commits.
Deployment inventory/readiness must still show every API/worker supports the generation, but table-
lock drain and later triggers are the safety mechanism if inventory is wrong. Mixed-version tests
exercise old writes before and after enforcement, new writes held across midnight, rollback, and
generation mismatch. Downgrade returns to compatibility without deleting evidence; it cannot create
new complete archives until enforcement is proven again. After enforcement, the worker may capture
missed compatibility-era days as `late_recovery_capture`; old binaries are then trigger-refused and
new writers derive scope after the shared lock, so the frozen late image remains stable.

## 13. LaunchedLocaleRegistry and ArchiveScopeCatalog

The set of locale scopes is finite. Syntax validity alone never creates a locale, topic or archive
obligation.

**LaunchedLocaleRegistry**, immutable rows grouped by a monotonically increasing version:

| Field | Rule |
|---|---|
| `version`, `digest`, `activated_at` | Exact additive registry identity and activation evidence. |
| `locale` | Canonical BCP47-shaped value; the empty string is the mandatory compatibility default. |
| `source` | `configured` or `legacy_observed`; it never claims an arbitrary valid locale was launched. |
| `active_from_day` | First UTC day whose current scopes and close catalog require this locale. |
| `max_launched_locales` | Database-enforced approved upper bound copied into activation evidence. |

All claim/read/topic inputs first pass canonical syntax validation and then membership in the active
registry version. Failure is `unsupported_locale` before any ledger, money, rank, outbox or topic
effect. Activation can seed only values actually observed in retained source rows as
`legacy_observed`; future locales require an explicit versioned activation. A proposed version is
rejected when it exceeds `max_launched_locales` or release-artifact capture evidence plus safety
margin exceeds the approved writer-block budget. Historical catalogs do not silently expand when a
new locale launches.

**LegacyLocaleIssue**, immutable and unique by source table/row/locale digest:

| Field | Rule |
|---|---|
| `source_table`, `source_row_id`, `day` | Stable reference to the retained row; source data is never deleted or rewritten silently. |
| `raw_digest`, `raw_length`, `reason` | Secret-safe/control-safe evidence for malformed, overlong, noncanonical or unregistered TEXT. |
| `detected_at` | Immutable observation time; disposition does not overwrite this row. |

**LocaleMappingVersion** is immutable, monotonic and content-digested. It optionally names the prior
version it supersedes. **LegacyLocaleDecision**, unique by `(mapping_version, issue_id)`, carries
`pending`, `mapped`, or `explicitly_excluded`, optional launched `mapped_locale`, actor, reason and
decision time. A complete version contains one decision for every issue in its declared scan bound;
pending blocks affected snapshots. An issue absent from the selected version because it was detected
after that version's scan bound is semantically `pending` without mutating that version; reads and
readiness refuse until a later immutable version supplies its decision. The active mapping-version
pointer changes through an audited compare-and-set, while every prior version/decision remains
reconstructable.

Activation scans all retained locale-bearing rows. Canonical observed values may enter the registry;
malformed values remain untouched and create issues. Mapping is additive and reproducible in archive
digests. Explicit exclusion records the omitted source-count/digest in the day catalog and yields
visible weaker provenance; it never masquerades as a naturally empty locale. No pending issue may be
skipped by an activation/backfill transaction.

**EffectiveLocaleProjection** is one database view/function used by every today, all-time, tag and
archive query and digest:

| Source state | Effective result |
|---|---|
| Canonical launched raw locale | The same canonical locale. |
| `LegacyLocaleIssue.mapped` | Its launched `mapped_locale`; contributes to current/all-time/tag and capture under that scope. |
| `explicitly_excluded` | Omitted from values but increments the public excluded count and forces weaker quality. |
| `pending` or no decision in selected version | No affected snapshot may report success; return `legacy_locale_unresolved`. |

The active mapping version drives mutable/current/all-time reads; each archive catalog freezes the
version/digest it used. Once a complete catalog references a mapping version it is immutable.
Correction creates an additive superseding mapping version and archive revision; it is never an
in-place rewrite.

Every successful v1 snapshot includes `DataQuality { status, mapped_legacy_count,
excluded_legacy_count }`. Status is `exact` for both counts zero, `legacy_mapped` for mappings with
no exclusion, and `legacy_excluded` whenever exclusion count is positive. Pending issues return no
snapshot. Counts are computed from the same effective-locale statement/transaction as values and
watermarks; clients visibly label `legacy_excluded` and must not reduce it to ordinary activation
provenance.

**BoardArchiveLineage**, immutable and unique by the source day/cutover capture, freezes the source
facts from which every revision for that day is derived. **BoardArchiveSourceFact**, unique by
`(lineage_id, source_table, source_row_id)`, stores the stable source identity, seller, market,
currency and paid/rank contribution; exactly one locale identity (`canonical_locale` or
`legacy_issue_id`); and the captured seller enrichment required by the rendered row
(`seconds_sold`, `earned_minor`, `block_nanos`, listing state and enrichment digest). When several
source facts for one seller map to one canonical locale, replay sums only their paid/rank
contributions, requires identical seller-enrichment digests and applies that enrichment once before
deterministic reranking. Excluded and mapped facts remain in lineage even if they do not render.
Lineage carries its own complete row count/digest and is written in the same barrier-protected atomic
transaction as revision 1. It is never rebuilt from current rank/listing/slot/ledger tables.

**ArchiveScopeHead**, unique by `day`, selects one immutable completed catalog through
`current_catalog_id` plus monotonic `generation`. Selection changes by compare-and-set only after a
whole replacement revision validates; an append-only head-change audit retains old/new ids, actor,
reason and timestamp.

**ArchiveScopeCatalog**, unique by `(day, revision)`:

| Field | Rule |
|---|---|
| `day` | The just-closed UTC day. |
| `revision`, `supersedes_catalog_id` | Monotonic additive correction chain; revision 1 has no predecessor. |
| `lineage_id` | Immutable source-fact lineage shared by every revision for this day. |
| `locale_registry_version`, `locale_registry_digest` | Frozen finite locale set applicable to this day. |
| `locale_mapping_version`, `locale_mapping_digest` | Frozen effective-locale decisions used by every row and digest. |
| `expected_scope_count` | Exactly `2 × launched_locale_count`, for human and agent markets. |
| `mapped_legacy_count`, `excluded_legacy_count`, `legacy_issue_digest` | Public counts plus exact issue evidence; pending forbids complete. |
| `provenance` | `day_close`, `late_recovery_capture`, `activation_capture`, or `legacy_mapping_correction`; correction is never relabelled as an original capture. |
| `captured_at`, `status` | Complete only with every corresponding valid manifest in the atomic cutover. |

Archive readiness compares complete manifests with the catalog, not with today's mutable registry.
A completed-empty manifest proves an in-registry scope had no rows. An unregistered locale is outside
the catalog and returns `unsupported_locale`; it is neither empty nor an archive failure.

## 14. BoardArchiveManifest and BoardArchiveRow

An additive immutable scope header plus its ranked rows, captured under one UTC-day advisory lock;
the existing claims/domain tables remain untouched. A header is mandatory even when the board is
empty, so “zero rows” cannot be confused with a missed capture.

**BoardArchiveManifest**, unique by `(catalog_id, market, locale)`:

| Field | Rule |
|---|---|
| `catalog_id`, `market`, `locale` | Immutable archive revision scope identity; day/revision come from its catalog. |
| `status` | `complete` only after the rows and header commit atomically; no visible partial state. |
| `provenance` | Inherits `day_close`, `late_recovery_capture`, `activation_capture`, or `legacy_mapping_correction` from its catalog; never inferred/backdated as one another. |
| `captured_at`, `source_scope_version` | Actual UTC evidence and source scope. |
| `row_count`, `source_digest` | Deterministic integrity evidence over the exact ordered rendered rows, including valid zero. |

**BoardArchiveRow**, keyed by `(manifest_id, rank)` and referencing one manifest:

| Field | Rule |
|---|---|
| `rank` | Unique ordered position inside its manifest. |
| `seller`, `paid_minor`, `currency` | Exact rank row at capture. |
| `seconds_sold`, `earned_minor`, `block_nanos` | Enrichment captured in the same consistent snapshot, never re-read from current lifetime state later. |

Every new rank, listing, slot and ledger writer which can change a rendered board field enters
through `ArchiveWriterCapability` before deriving scope time or performing its decisive read/write.
Database triggers make that protocol mandatory in enforcing mode and refuse old writers. Before
00:00 UTC, the existing worker role attempts the exclusive **session** form of that same key within
the approved acquisition lead. Acquiring it drains pre-existing writers and prevents new
relevant writers from committing across the boundary. The worker holds it across 00:00 and one
atomic bounded `INSERT … SELECT` transaction that commits the day's `ArchiveScopeCatalog`, every
human/agent × launched-locale manifest, all rendered rows, and initial `ArchiveScopeHead`. It then
releases immediately. A later locale-decision correction builds a complete next revision against a
superseding immutable mapping version **only by replaying the selected catalog's frozen lineage**,
validates count/digests, then atomically compare-and-sets the head. Its provenance is
`legacy_mapping_correction`; the previous catalog/manifests/rows/lineage stay intact, and later
current source mutations cannot affect any correction.

Only an enforcing-generation worker which acquired the exclusive key before the database clock
reached 00:00 and held it
through the successful atomic capture may stamp `day_close`. A writer beginning while it is held
waits only within the approved bounded cutover budget. If the lock was not obtained before the
boundary, the worker does not seize it indefinitely or call a later image exact: it alerts, lets
writers proceed and, only while writer capability remains enforcing, performs
`late_recovery_capture` with the actual timestamp. In compatibility it records backlog and publishes
no complete catalog/manifest until safe enforcement activation. Session crash
releases the advisory key; transaction crash leaves no complete catalog/manifest. Crash after commit
is idempotently detected by catalog/row digests. A delayed/startup recovery reads a later state and
MUST use `late_recovery_capture` after enforcement; compatibility mode does not capture. Retries
compare the intended revision/digests and never rewrite a completed archive; a correction uses a new
revision and a stale head generation fails compare-and-set. Deterministic controls hold writers on both sides of the key before, at and after
the boundary and prove exact membership, no indefinite writer starvation, crash release and honest
downgrade.

`/v1/boards/{past}` first resolves that day's `ArchiveScopeHead`, then reads only the selected
catalog, manifests and immutable rows. Superseded revisions remain addressable for audit and rollback
evidence only; the normal route never selects them directly. A missing/inconsistent selected archive
returns unavailable/stale rather than silently composing current lifetime values. Archive readiness exposes missing
catalog/scope count, oldest day and provenance, and a missed-close alert remains open until visible
recovery.
A completed manifest with `row_count=0` is a legitimate empty archive and maps to the approved
empty/404 page behavior. If represented as 404, its closed problem body still carries the selected
historical `SnapshotStamp` with archive revision, mapping version, provenance and data quality;
missing manifest, non-complete status, row-count mismatch or digest mismatch is a 503/stale integrity
failure, never an empty board.

Pre-activation days cannot reliably reconstruct listing/block state at their historical close. The
migration captures their currently reconstructable rows once, stamps them `activation_capture` with
the actual capture time, freezes them, and the browser visibly labels that provenance. It must never
call those enrichment values “as of day close.” Approval may instead require a stronger audited
backfill from retained events before approval; silent historical invention or continued live
enrichment is forbidden.

## 15. ProtocolCompatibility

| Field | Rule |
|---|---|
| `protocol_version` | Positive integer selected in request and echoed by `sys.hello`. |
| `supported_event_versions` | Exact event type/schema-version pairs and projectors. |
| `minimum_supported_release` | Approved compatibility window shared with Spec 008. |
| `replay_retention` | Old rows within retention remain projectable by every supported protocol. |

The shipped pre-spec wire is `legacy_unversioned`/v0, not historical v1. Formal v1 is the
AEAD/topic-binding contract. Adoption is web-first: a new client requests v1 and applies no domain
frame/current status until `sys.hello.protocol_version=1`; against an old server it times out/closes
under bounded policy and remains stale. The new API then rejects a missing/unsupported protocol
before opening SSE, because a 200 degraded stream would make the shipped old client clear stale on
transport `open`. Cached old clients receive native error/stale behavior; ingress/admission bounds
their otherwise uncontrollable retries.

Additive compatible changes retain the formal protocol version. Breaking public/control shape changes use
a new version while the previous version stays supported for the rolling/replay window. Historical
rows with no schema version are v1. An unsupported version fails generically before subscriptions or
replay work; mixed old/new replicas never emit an unnegotiated shape.

Cursor encryption uses a shared cross-replica keyring from the existing secret/config path. The
active key mints; previous keys decrypt for at least the cursor/replay compatibility window; expired
keys force snapshot resync. Key ids, activation/removal times and redacted keyring fingerprint are
release evidence. Missing/invalid/one-replica-different keyrings fail realtime readiness without
printing key material.

## 16. Control frames

### `sys.hello`

`protocol_version`, `topics`, listener `epoch`, continuity result (`replayed`, `snapshot_required`,
`current`) and the server's keepalive/retry policy. It never asserts `current` merely because TCP
opened.

### `sys.resync`

`topics`, bounded reason enum including subscriber lag, skipped count where known, required
per-topic watermark targets and canonical snapshot route/class. The client labels state stale until
every required snapshot succeeds.

### `sys.drain`

`retry_ms`, `jitter_ms`, drain deadline/reason and `resync_required=true`. It contains no internal
pod name or topology secret.

## 17. FanoutEvidence

Immutable artifact bound to source SHA, release digest, config hash, database schema/migration
hashes, corpus manifest, replica count, runner resources, load profile and tool versions. It stores
raw and summarized latency/resource/connection/lag/resync/drain/soak samples. Synthetic identities
only; no credentials, real account ids or raw private payloads.
