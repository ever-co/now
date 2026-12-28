# Feature 023 Performance and Capacity Gates

Threshold values require OG023-08; evidence records observed distributions and approved config digest rather than inventing CI-machine budgets.

## Corpora

| Corpus | Minimum | Shape |
|---|---:|---|
| principals | 100,000 | human/agent/operator/autonomous modes, corrections/suspensions, cross-kind attempts |
| fleet actions | 10,000,000 | many agents/operator, cap currencies/buckets, approvals, retries/ambiguity |
| autonomous slots | 100,000 | attestation valid/replayed/expired/wrong principal, kill-switch races |
| bot identities | 100,000 | directory/key rotations/revocations/cache expiry plus adversarial signatures/fetches |
| locale boards | 100,000 and 1,000,000 | skewed language/region/adjacent/unscoped/tag/day coordinates and sparse cells |

Synthetic rows are marked and rejected by production entry points.

## Gates

- Capture indexed query plans for operator fleet/cap/audit lookups and locale boards; stable cursor traversal has no duplicate/gap under concurrent writes.
- Cap concurrency saturates multiple agents/processes and proves atomic limit enforcement, bounded lock ordering and one command receipt.
- Bot verification reports parse/crypto/directory-cache/replay latency, fetch amplification, cache hit/revocation freshness, breaker behavior and resource caps.
- Directory adversarial tests include redirect loops, oversized cards/JWKS, key floods, slow responses, DNS rebinding and cache poisoning.
- Locale evidence records query selectivity/skew, exact-coordinate credit, sparse-board fallback and correction/tombstone freshness at 100k and 1m.
- Autonomous kill-switch/attestation evidence reports start-to-stop, already-started reconciliation and retry amplification without weakening correctness.
- Browser desktop/mobile evidence records web vitals, request count and accessibility for disclosure, fleet console, badge and locale routes.

## Evidence integrity

Every lane records exact SHA, package/dependency/protocol/config/decision digests, environment versions, corpus count/digest, command, timestamps, exit, plans/artifact digests and simulation status. Undersized, stale, skipped or simulated protected edge/provider evidence fails.
