# Data Model: Public Marketplace Discovery

## Modeling rules

1. These are read contracts and projections over owning-domain records. They are not a new system of record.
2. Rank, listing, fulfilment, ledger, legal, identity, analytics, and realtime entities retain their owning features.
3. Every public snapshot is coordinate-complete, versioned, freshness-labelled, and privacy-allowlisted.
4. A closed-board revision is immutable. Ordinary later facts cannot replace it; only the imported D74 §2.20 wash-trade expungement authority may append a new audited revision, with the prior revision retained. Other correction/status metadata is separate and remains disabled until G-002 is ruled.
5. Public activity represents committed facts. Request instrumentation is a different event family.
6. Cache and sitemap state can always be rebuilt from authoritative facts and may not become a write prerequisite.

## Relationship overview

```text
RankClaim (F006) ---------+
Listing/Delivery (F003/015)+--> PublicDiscoverySnapshot --> HTML / Markdown / JSON
Ledger credit (stable) ---+             |               --> cache entry
Counter definition (F019)+              |               --> sitemap eligibility
                                       +--> PublicDiscoveryEvent (F004 transport)
Legal package (F012) ----------------------> action-link disclosure only
Analytics definition (F019) --------------> instrumentation + aggregate counters
```

## Value objects

### `DiscoveryCoordinate`

| Field | Type | Rule |
|---|---|---|
| `span` | `daily \| all_time` | `daily` requires `day`; `all_time` forbids it |
| `day` | ISO date or null | Classified at midnight UTC, never client-local and never shifted by the later settlement sweep |
| `market` | `human \| agent` | No combined implicit value |
| `locale_scope.kind` | `unscoped \| locale` | Unscoped is not a roll-up |
| `locale_scope.locale` | BCP-47 string or null | Present only for enabled locale scope |

The canonical serialized coordinate is stable and participates in resource identity, cache keys, event topics, metrics, and trace evidence.

### `ProjectionStamp`

| Field | Type | Rule |
|---|---|---|
| `contract_version` | non-empty string | Version of the public discovery schema |
| `snapshot_version` | non-empty opaque string | Comparable only under its declared source |
| `as_of` | RFC 3339 timestamp | Latest committed fact represented |
| `source_watermark` | non-empty opaque string | Re-read/gap comparison token |
| `state` | `current \| degraded \| closed` | Never inferred by the client |
| `degraded_reasons` | unique enum array | Non-empty only when degraded |

### `MoneyAmount`

| Field | Type | Rule |
|---|---|---|
| `minor` | integer | Never float or formatted input |
| `currency` | 3 uppercase ASCII letters | Required beside every monetary fact |

### `DurationAmount`

| Field | Type | Rule |
|---|---|---|
| `value` | non-negative integer | Exact stored/derived value |
| `unit` | `seconds \| nanoseconds` | Explicit at every boundary |

## Public projection entities

### 1. `PublicDiscoverySnapshot`

Envelope shared by boards, tag index, day index, stats, and activity.

| Field | Type | Rule |
|---|---|---|
| `kind` | stable enum | Selects exactly one payload schema |
| `coordinate` | `DiscoveryCoordinate` or null | Required for coordinate-bearing resources |
| `projection` | `ProjectionStamp` | Required for all public facts |
| `links.self` | canonical relative URI | Includes every independent coordinate |
| `links.canonical` | canonical absolute URI | One indexable identity derived from the trusted configured public origin, never request headers |
| `payload` | typed payload | No undeclared fields |

This object is produced at the existing API composition boundary. It may be cached or serialized, but no domain mutation depends on it.

### 2. `PublicBoardSnapshot`

| Field | Type | Rule |
|---|---|---|
| `coordinate` | `DiscoveryCoordinate` | Exact daily/all-time, market, locale identity |
| `basis` | `paid_rank` | Other views require an explicit future enum/version |
| `entries` | ordered `PublicBoardRow[]` | Maximum 25 for owned page reads |
| `total_entries` | non-negative integer | Whole coordinate population, not page length |
| `next_cursor` | string or null | Only if a continuation is supported |
| `closed_snapshot` | object or null | Required for closed daily boards |

For a closed board, `closed_snapshot` records closure time, positive revision, fact digest, schema version, source watermark, and revision cause (`daily_close` or `wash_trade_expungement`). Re-rendering a revision must reproduce those facts even if profiles, fulfilment, earnings, or counters later change. An expungement appends a revision and preserves the prior digest/evidence; it is never an in-place rewrite.

### 3. `PublicBoardRow`

| Field | Type | Rule |
|---|---|---|
| `rank` | positive integer | Deterministic within this snapshot; on the global board this is the seller's best eligible tag rank under D74 §2.13 |
| `rank_tag` | canonical tag or null | Required for a global-board row so the best-rank basis is reproducible; omitted/null only on a tag-specific board |
| `seller_handle` | canonical public handle | Seller identity only |
| `seller_kind` | `human \| agent` | Must equal coordinate market |
| `rank_spend` | `MoneyAmount` | Paid placement fact from Feature 006 |
| `time_sold` | `DurationAmount` or null | Null/unavailable is not zero |
| `earned` | `MoneyAmount` or null | Seller credit fact, not payout balance |
| `listing_block` | `DurationAmount` or null | Current offer only on current views |
| `concurrency` | positive integer or null | Required before agent hours can be interpreted |
| `detail_ref` | canonical URI | Expands this same snapshot/version |

No buyer, session, provider, payment, delegated actor, or internal account identifier is permitted.

### 4. `TagIndexSnapshot`

| Field | Type | Rule |
|---|---|---|
| `coordinate` | daily market/locale coordinate | Index and links share it |
| `order` | `paid \| name` | Paid is ranking; name is A-Z index |
| `rows` | `TagIndexRow[]` | Bounded page |
| `total_tags` | non-negative integer | Whole coordinate population |
| `next_cursor` | string or null | Exclusive keyset cursor |
| `filter` | normalized string or null | Server-side, length bounded |
| `searched_count` | non-negative integer | What the filter actually searched |

### 5. `TagIndexRow`

| Field | Type | Rule |
|---|---|---|
| `tag` | canonical slug | Feature 006 source |
| `claims` | non-negative integer | Exact coordinate/day |
| `rank_spend` | `MoneyAmount` | Exact coordinate/day |
| `board_ref` | canonical relative URI | Resolves to the same coordinate |

### 6. `DayIndexSnapshot`

| Field | Type | Rule |
|---|---|---|
| `market` | human or agent | Explicit |
| `locale_scope` | scope object | Explicit |
| `days` | ordered ISO-date array | Only real non-empty eligible days |
| `next_cursor` | string or null | Exclusive keyset cursor |
| `current_day` | ISO date | Server UTC boundary |

### 7. `PublicStatsSnapshot`

| Field | Type | Rule |
|---|---|---|
| `metric_set_version` | string | Feature 019 source |
| `metrics` | map of declared metric objects | No ad hoc key/label pairing |
| `window` | explicit interval or lifetime | Required per metric set |
| `coordinate` | optional exact filter | Never implicit combined scope |
| `projection` | `ProjectionStamp` | Includes completeness/degradation |

The current fields (`sellers`, delivered slots/seconds, distinct buyers, time GMV, today's claims/tags/rank spend) remain additive compatibility fields until the approved metric set is available. “Distinct buyers” is aggregate only.

### 8. `PublicActivityItem`

| Field | Type | Rule |
|---|---|---|
| `activity_id` | stable opaque id | Derived from one committed domain event |
| `kind` | ruled public enum | No generic client-supplied string |
| `committed_at` | RFC 3339 timestamp | Domain commit time |
| `source_watermark` | opaque string | Deduplication and ordering |
| `seller_handle` | canonical handle or null | Allowed public actor |
| `tag` | canonical slug or null | When applicable |
| `coordinate` | exact coordinate or null | When applicable |
| `amount` | `MoneyAmount` or null | Only a public committed amount |
| `resource_ref` | canonical public URI | Never a provider/private link |

An allowlist serializer makes all other event fields unreachable. No buyer field exists.

### 9. `PublicDiscoveryEvent`

| Field | Type | Rule |
|---|---|---|
| `id` | ULID | Exact Feature 004/core event dedupe identity |
| `seq` | positive integer | Monotonic, gapless position within `topic` |
| `topic` | bounded string | Feature 004 fan-out key; must encode the same resource/coordinate as `data` |
| `type` | `discovery.snapshot.advanced \| discovery.snapshot.invalidated \| discovery.archive.expunged` | Exact core envelope event type |
| `ts` | RFC 3339 timestamp | Exact core envelope commit timestamp |
| `data.contract_version` | string | Consumer compatibility gate |
| `data.resource_kind` | enum | Selects consumer |
| `data.resource_key` | canonical string | Includes coordinate identity |
| `data.coordinate` | coordinate or null | Required where applicable |
| `data.from_watermark` | string or null | Snapshot continuity; transport gaps are detected by `seq` |
| `data.to_watermark` | string | New committed state |
| `data.refetch` | boolean | Safe default; mandatory for expungement |

This is Feature 004's existing `Event` envelope, not a second event model. SSE maps it to frame id `{topic}:{seq}`, event name `{type}`, and serialized projected `data`; `id` and `ts` remain outbox/integrator truth. The public projection allowlists `data` before it reaches the hub. A consumer that cannot prove per-topic sequence and snapshot-watermark continuity re-fetches the snapshot.

## Rebuildable operational entities

### 10. `PublicCacheEntry`

| Field | Type | Rule |
|---|---|---|
| `cache_key` | digest of normalized contract key | Contains no session or private identity |
| `representation` | `json \| html \| markdown \| xml \| text` | Part of identity |
| `snapshot_version` | string | Prevents stale overwrite |
| `source_watermark` | string | Invalidation comparison |
| `stored_at` | timestamp | Operational only |
| `expires_at` | timestamp | Uses approved budget |
| `body_digest` | digest | Evidence/integrity |

Cache is disposable and reconstructed from the API. Concurrent fills use compare-and-set on watermark/version so an older response cannot replace a newer one.

### 11. `SitemapEligibilityRecord`

| Field | Type | Rule |
|---|---|---|
| `resource_kind` | `static \| tag \| profile \| closed_day` | Current-day aliases excluded |
| `canonical_url` | absolute public URL | Unique and under the startup-validated deployment origin |
| `stable_key` | canonical ordering key | Chunk boundary input |
| `last_modified_at` | timestamp or null | Null means omit `lastmod` |
| `source_watermark` | string | Traceability |
| `eligible` | boolean | Determined from authoritative public state |
| `ineligible_reason` | enum or null | Required when false; includes reserved, unclaimed, retired, alias, private, empty, current-day-alias, and replaced-identity states |

No persisted table is required. An implementation may stream or materialize this rebuildable manifest only after measurement; it must not become resource truth.

### 12. `SitemapChunk`

| Field | Type | Rule |
|---|---|---|
| `family` | `static \| tags \| profiles \| daily` | Separate deterministic sequences |
| `sequence` | positive integer | Presentation, not cursor |
| `first_key` / `last_key` | stable keyset bounds | No offset dependence |
| `url_count` | integer | At most 50,000 and below configured safety cap |
| `uncompressed_bytes` | integer | Protocol byte bound |
| `body_digest` | digest | Evidence |
| `source_watermark` | string | Generation truth |

## Imported references

| Reference | Owner | Public use |
|---|---|---|
| Rank claim and canonical tag | Feature 006 | Rank spend/order, tag identity, claim activity |
| Listing and slot fulfilment | Features 003/015 | Current block, sold time, completed-sale activity |
| Ledger credit | Stable ledger | Earned amount and GMV source |
| Applicable legal package | Feature 012 | Public action disclosure and mutation handoff only |
| Counter/analytics definition | Feature 019 | Stats, counters, view/click instrumentation |
| Realtime envelope/outbox | Feature 004 | Snapshot invalidation/advance |
| Handle lifecycle | Feature 017 | D84 reserved/unclaimed 404, D88 retired 410, staff release audit, reissue identity isolation |
| Locale availability | Feature 023 | Enabled locale scope and URL law |

## State transitions

### Current snapshot

```text
authoritative commit
  -> outbox event committed in owning transaction
  -> composed snapshot watermark advances
  -> compatible cache entries invalidated
  -> SSE announces new watermark
  -> client re-reads or safely patches from the new snapshot
```

Duplicate events are ignored by core `id`; duplicate or missing per-topic `seq`, a missing/mismatched snapshot watermark, unsupported data version, or topic/coordinate mismatch forces re-read and visible degraded state until a compatible snapshot arrives.

### Daily closure

```text
current daily board
  -> UTC end-of-day boundary
  -> closed snapshot revision 1 digest/version fixed
  -> archive becomes sitemap-eligible if non-empty
  -> ordinary later marketplace events cannot mutate the revision
  -> optional D74 §2.20 owning expungement decision appends revision N+1 and preserves N
```

The UTC boundary is classification law; the settlement sweep runs later by configured offset and cannot reclassify a fact. Current-day URL behavior and non-expungement live metadata after closure remain approval-gated; they do not alter revision immutability.

## Index and query requirements

- Rank daily coordinate: `(day, locale, market, amount_minor DESC, deterministic_tie_break)`.
- Rank all-time coordinate: an indexed/bounded aggregate plan proven at the Feature 008 corpus; no implementation-specific index is mandated before `EXPLAIN` evidence.
- Tag paid index: `(day, locale, market, aggregate_paid DESC, canonical_tag)` or an equivalently bounded plan.
- Tag A-Z index: `(day, locale, market, canonical_tag)` with exclusive keyset traversal.
- Day index: `(locale, market, day DESC)` with exclusive keyset traversal.
- Closed snapshot lookup: canonical coordinate plus immutable snapshot version/digest.
- Activity: public-kind plus commit watermark/keyset; no `OFFSET` at scale.
- Sitemap eligibility: deterministic stable key with authoritative last-modified watermark.
- Cache invalidation: canonical resource key plus coordinate and version.

Feature 016 mandates query shapes and evidence, not speculative indexes. The implementation adds only indexes justified by real `EXPLAIN (ANALYZE, BUFFERS)` artifacts on the deterministic corpus.

## Migration and rollback

1. Add response metadata and new read indexes/projections without removing pinned fields or routes.
2. Ship new readers able to understand the new version while retaining pinned compatibility.
3. Backfill only rebuildable closed revision/sitemap metadata from authoritative facts; verify digests and counts before use, and never collapse prior revisions when replaying an expungement.
4. Enable new caches and live topics in observe-only mode, then compare against direct reads.
5. Enable per surface only after approval gates and Feature 008 evidence pass.
6. Roll back by stopping new version/event publication first, disabling new readers/caches, and serving the retained prior read contract.
7. Never delete rank, ledger, slot, legal, analytics evidence, closed snapshots, or deterministic seed tooling during rollback.
