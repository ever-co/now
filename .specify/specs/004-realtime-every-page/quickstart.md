# Quickstart: review and implement Spec 004 safely

This is a reviewer/developer workflow. It does not prove implementation exists.

## 0. Select the feature explicitly

The Spec Kit resolver uses explicit feature state. From the repository root:

```powershell
$env:SPECIFY_FEATURE = "004-realtime-every-page"
$env:SPECIFY_FEATURE_DIRECTORY = ".specify/specs/004-realtime-every-page"
& "$env:ProgramFiles\Git\bin\bash.exe" .specify/scripts/bash/check-prerequisites.sh --json --require-tasks
```

```bash
export SPECIFY_FEATURE=004-realtime-every-page
export SPECIFY_FEATURE_DIRECTORY=.specify/specs/004-realtime-every-page
.specify/scripts/bash/check-prerequisites.sh --json --require-tasks
```

Do not infer the feature from the branch name. `.specify/feature.json` is local state and
must not be committed.

## 1. Review gates before code

1. Read [spec.md](spec.md) and [research.md](research.md).
2. Review the current REQUEST CHANGES baseline: multi-replica competing-consumer delivery,
   fail-closed transactional NOTIFY, unconsumed/raw resume ids, snapshot split-read races, public
   custom projection/topic leakage, subscriber-only/backward coalescing, idle retention, publisher
   liveness, pending-issue silent-current state, legacy backlog rollback, partial route fields,
   UTC rollover, mutable “frozen” archives, non-exclusive close capture, open-ended archive locales,
   zero-to-first route states, unpaginated history and global handshake/replay pressure.
3. Resolve the open route/transport/compatibility/capacity/pressure/evidence-retention,
   launched-locale hard-bound/malformed-history, unregistered-handle, writer-capability rollout and
   archive cutover-budget questions.
4. Review [contracts/openapi.yaml](contracts/openapi.yaml) and [data-model.md](data-model.md).

```powershell
npx --yes @redocly/cli@2.49.0 lint .specify/specs/004-realtime-every-page/contracts/openapi.yaml
git diff --check
```

## 2. After approval, preserve deterministic RED evidence

Do not create tests or implementation before approval; until then only existing evidence may be captured.
After approval and before each implementation slice, keep a named failing control for each boundary:

- two process-local hubs plus the global marker: only one socket sees the row;
- process crash after global mark: reconnect sees no replay;
- queue-full transactional NOTIFY rejects a domain/money commit;
- killed publisher leaves listeners healthy while the broadcast backlog ages;
- one public-delivery issue stays pending while listener/publisher health remains green;
- READ COMMITTED snapshot data/position SELECTs observe different states;
- private/public raw seller-topic interleaving exposes numeric sequence gaps;
- coalescing `[g1,r2,g3,r4]`: old code emits `[g3,r2,r4]`;
- two sellers on one board collapse to one seller, or coalescing only after per-viewer fan-out;
- arbitrary production projection allowlists `buyer`;
- unknown event on `account/{synthetic-ulid}` publishes a bare envelope;
- quiet socket closes but pump/topic counts do not return to baseline;
- connection flood creates more map entries than the configured global limit;
- rolling kill closes all streams together and creates a reconnect spike.
- an unknown seller enters top N but the patcher ignores the row while claiming current;
- a high-tag-count seller makes in-transaction reverse expansion unbounded;
- a seller mode/listing change has no market invalidation and only says “refresh to see it”;
- no-write UTC midnight leaves yesterday's today/stats/daily-open values current;
- a past archive changes after a later sale/listing/ledger mutation;
- missing archive manifest is misreported as a legitimate zero-row board;
- close capture crashes before/after commit or recovers late but is still labelled exact day-close;
- an archive-worker-only mutex allows a post-midnight writer into an alleged exact close;
- an old binary writes without the shared lock/locale check during rollout while exact close stays enabled;
- compatibility publishes a “late” archive before an old pre-boundary transaction commits;
- a new writer derives yesterday before waiting on the cutover and inserts it after midnight;
- a valid but unlaunched locale becomes a money/outbox effect or a false missing archive;
- malformed retained locale TEXT vanishes from activation history or is silently normalized;
- mapped legacy spend appears in archives but not all-time/tag reads, or exclusion has no visible quality label;
- a mapping correction overwrites the only `(day,market,locale)` archive or two stale corrections both win;
- a post-scan issue mutates an immutable mapping version or is treated as anything but unresolved;
- a correction rereads current tables because the original capture lacks source-fact lineage;
- an empty historical 404 omits its selected archive revision, mapping, provenance or data quality;
- readiness says only “missing” and cannot distinguish compatibility, catalog/scope backlog or pending locale issues;
- an already-loaded unclaimed tag/profile-only seller never sees its first claim/listing;
- `/daily` stops at 90 dates or duplicates/skips while a new day appears during pagination;
- legacy rollback republishes the broadcast-era backlog;
- API-first or 200 missing-protocol rollout lets the shipped old client clear stale on transport open.

Tests must control the decisive boundary with barriers/hooks/readiness probes. Caller wall-clock
overlap and lucky sleeps are not race proof.

## 3. Implement in dependency order

1. Plugin-owned event declarations and immutable host-sealed public type/topic/schema/state-key policy.
2. Exact v1 frames, AEAD scope-bound cursor keyring, web-first/API-second protocol and atomic snapshot contracts.
3. Separately retryable committed-row broadcaster, listener on every replica, publisher/backlog
   readiness and rollback checkpoints — never NOTIFY in `OutboxWriter`.
4. Chronological entity-aware topic batching **before** subscriber fan-out.
5. Per-topic subscribe-before-replay server dedup plus one-statement/REPEATABLE READ snapshot resync.
6. Connection lease, quiet closure/pruning, admission/trusted-proxy/handshake/replay bounds and drain.
7. Bounded stats/board/market invalidations covering every rendered mutable field; measure singleton refetch amplification.
8. Server-scoped UTC expiry, database writer-capability generation/triggers, post-lock UTC scope,
   compatibility backlog-only behavior, bounded locale/day catalogs with invalid-legacy issues,
   one effective-locale projection plus visible quality, and shared-writer/exclusive-worker
   immutable archive capture/recovery/provenance.
9. Approved class-specific browser route/stale/static/private behavior, including empty-to-first
   transitions, OG/counting redirects and complete daily pagination.
10. Two-process failure matrix, mixed rollout/rollback, release-artifact load/storm/roll/soak and CI aggregate.

Do not start with a new broker, sticky sessions or a singleton relay. Do not make a security test
depend on premature escrow release or anonymous slot access.

## 4. Focused verification commands (after each implementation slice)

Exact commands are task-owned and may evolve, but the minimum shape is:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test -p ever-now-realtime
cargo test -p ever-now-integration-tests --test realtime_two_replica
cargo test -p ever-now-api --test sse_lifecycle
pnpm --filter @ever-now/web exec vitest run src/live
pnpm --filter @ever-now/web exec playwright test e2e/realtime-replica.spec.ts
```

Database tests use a fresh additive database/schema and never delete a shared database. Browser
tests rebuild API, worker and web artifacts from the exact source SHA; attach mode is not release
proof.

## 5. Completion evidence

The handoff names exact source SHA/artifact digest, clean-tree state, migration/config hashes,
replica topology, database/corpus, tests and known-bad controls, raw fan-out artifacts, current CI
run, data impact and rollback. A single-process green test or Lighthouse score is not replica-safe
realtime evidence.
