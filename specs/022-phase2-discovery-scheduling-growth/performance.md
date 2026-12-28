# Feature 022 Performance and Capacity Gates

Numeric latency/freshness/retention limits are approval gates, not invented here. Every result reports observed values and the approved threshold/config digest.

## Corpora

| Corpus | Exact named relations and minimum count each | Purpose |
|---|---|---|
| Search-100k | `search_document`, `source_public_subject`, `source_event`: 100,000 each across human/agent, independent place/language/unscoped coordinates, tags, populated/empty combinations, deletions and ties | MVP-scale regression and surface parity |
| Search-1m | the same three relations: 1,000,000 each with realistic token/tag/selectivity skew | backend evidence, query plans, rebuild/catch-up |
| Seed-100k | `seed_subject`, `seed_capability`, `seed_notice_attempt`, `seed_activation_receipt`, `seed_suppression`, `seed_rights_audit_link`: 100,000 each with source/key versions, duplicate logical notices, provider ambiguity, purpose/rank/account substitution, suppressions, claim/activation races, place/language coordinates and organic collisions | privacy/security/accounting/index/concurrency proof |
| Calendar-100k | `calendar_connection`, `calendar_poll_lease`, `calendar_busy_interval`: 100,000 each with multi-calendar skew, DST folds/gaps and crash races | FreeBusy polling fan-out/quota/backoff/fencing proof |
| Overall-100k | `overall_best_tag_snapshot`, `eligible_tag_rank_source`: 100,000 each across disjoint board coordinates/D88 generations | deterministic minimum-rank snapshot proof |
| Referral-100k | `referral_attribution`, `referral_credit_link`: 100,000 each with rings, links, reversals and duplicate delivery | unique credit/accounting proof |

Each corpus manifest lists every named high-cardinality relation separately with count, digest and power-law/hot-partition distribution; combined counts cannot satisfy a missing relation. Every generated row carries a synthetic-run marker and the test proves production entry points reject it.

## Seed gates

- Measure indexed private lookup, active/prior-key suppression membership, logical-notice dedupe, provider-confirmed receipt application, capability consume, exact receipt tuple/idempotency replay, one-seed activation and Feature-012 rights export/audit correlation at six relations of 100,000 rows each.
- Run duplicate, reordered, timeout, ambiguous and lost-response notice attempts; one logical notice/capability set survives, no promotional workflow is selected, and only a confirmed receipt starts the DB-time retention clock.
- Race claim/delete/object for the same token generation, same purpose across two sessions, different purposes, suppression rotation, organic signup/handle claim and two activations using the same F006 receipt. Exactly one permitted transition wins and no account-wide update exists.
- Generate independent place-only, language-only, combined and fully unscoped D96 coordinates, including equal text such as `place=de` and `lang=de`; prove query plans remain bounded, empty combinations stay out of sitemap/discovery and populated D98 query-string URLs are canonical and live.
- Browser runs use 100k-backed rows for clean-GET scanner probes, no-JS explicit POST, neutral unknown/expired/wrong-purpose/wrong-recipient/replay responses, cross-account isolation, rights export/delete/object and activation projection. Raw capabilities, recipient material, unkeyed digests and private receipt IDs must be absent from logs, traces, metrics, analytics and public artifacts.

## Search gates

- Capture database version/config, corpus seed/digest, warm/cold state, concurrency and exact query/filter distribution.
- Record `EXPLAIN (ANALYZE, BUFFERS, WAL, FORMAT JSON)` for representative/long-tail/adversarial queries; fail owner-defined sequential-scan, row-estimate, timeout or resource thresholds.
- Traverse every page with opaque cursor and prove no duplicate/gap under concurrent canonical commits.
- Measure canonical-commit-to-all-surfaces freshness and deletion/quarantine/retired-handle lag.
- Rebuild from high-water while writes continue, catch up, switch atomically, compare full logical digest, then roll back generation.
- Render the hottest SSR search/tag/profile pages from the same corpus, run Core Web Vitals and crawl canonical/meta/structured-data/robots/llms plus sitemap index/chunks across >100,000 URLs.
- Postgres indexed search is baseline. A different backend needs measured threshold evidence and OG022-01 approval.

## Calendar gates

Measure poll queue depth/age, provider calls per connection, quota errors, retry amplification, lease ownership/fence loss, poll-to-overlay freshness and interval-query plans. Inject duplicate/out-of-order FreeBusy responses, lease expiry, worker crash/restart, revoke, timeout and quota exhaustion. Demonstrate bounded randomized polling without a synchronized herd. A planted Events list/watch/sync-token/webhook call must turn the provider lane red.

## Ranking gates

Compute full and incremental D74 Overall generations; record rows/second, affected-subject fan-out, snapshot-switch time and cursor stability. Property tests at scale cover lowest eligible position, immutable tag/subject ties, disjoint coordinates, corrections, and D88 retired-release/reissue zero inheritance.

## Referral and rail gates

The referral corpus executes concurrent duplicate settlement/refund/chargeback delivery and proves the unique trigger/index plan yields one logical credit and reversible state. Protected rail tests record operation timing and receipt reconciliation, but performance never relaxes money correctness or permits cross-rail retry.

## Browser gates

Capture desktop/mobile LCP, INP and CLS distributions for search/list/profile scheduling/referral surfaces rendered from the D24 corpus, plus accessibility scan and request counts. Assert D65 server-rendered reserved assistant shell, lazy runtime, no lost pre-runtime keystroke and board/search content as LCP. Budgets require OG022-08 values; no hard-coded CI-machine timing masquerades as a product SLO.

## Fault, restart, soak and self-host

Run an approval-gated-duration soak with projection commits, polling, referral corrections and read fan-out while restarting API, worker and Postgres clients. Prove leases/fences/idempotency recover, queues remain bounded and no canonical fact is duplicated. A clean self-host compose uses app + Postgres with external search, Google credentials, second rail, referral program and analytics all absent: bounded Postgres search/manual schedule/ruled sorts/Phase-1 rail remain honest and usable.

## Evidence integrity

Each lane binds SHA, package and per-feature contract/version/digest, approval/config/schema digests, environment, tool/database/provider versions, per-relation corpus count/digest/distribution, exact command, start/end, exit status and artifact digests. Each subsystem records `blocked|absent|enabled` independently with fail-closed evidence. An undersized relation, skipped lane, missing plan, stale SHA, missing dependency, false enabled state or simulated protected provider produces failure.
