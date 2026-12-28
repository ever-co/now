# Feature 024 Verification Quickstart

## Preconditions

1. Record exact product SHA and F002/F003/F004/F007/F010/F011/F012/F015/F016/F018/F019/F020 contract digests.
2. Load approval gates; leave loader/live/iframe/extended assets/Index disabled if undecided.
3. Pin browser runtime/template/methodology/security-policy digests.
4. Use isolated synthetic 100k/1m corpora; Docker/runtime checks wait for any announced restart to finish.

## Required commands

```text
test:contracts:feature024
test:routes:frame-policy
test:embed:no-js-host
test:embed:realtime-100k
test:assets:100k
test:index:100k
test:index:1m
test:privacy:feature024
pnpm test:d89-absence
pnpm check:d89-absence
pnpm test:feature024:evidence
test:e2e:feature024
test:a11y:feature024
verify:feature024
```

## Golden path

1. Paste buy/card/ticker semantic snippets into a neutral third-party page; verify no-JS navigation/content first.
2. Load pinned runtime/SRI, create 100 components, observe one shared viewport stream and canonical snapshot reconciliation.
3. Navigate to top-level checkout and prove a forged postMessage/return cannot create confirmation; only F020 server exchange can.
4. Frame only the explicit profile card on representative builders and prove every other route/checkout is blocked.
5. Generate settled/rank/rate/OG/QR/shields assets from canonical receipts, mutate correction/tombstone and verify every cache variant.
6. Build a 1m-fact Index edition at high-water, catch up, suppress low-count cells, atomically publish and append a corrected edition.
7. Introduce metered/redemption mutations and prove the D89 gate turns red while total refunds/accounting/rate limits stay valid.

The executable D89 lane is `pnpm verify:feature024:d89`. It scans production source and persistence
schema plus OpenAPI, MCP, SDK and runtime inventories. The committed `known-bad` fixture must fail in
all six inventories; only `docs/history/`, dated roadmap
audits and Feature 024 decision prose may retain scoped historical/North-Star references.

On a clean checkout, `pnpm verify:feature024:d89-evidence` collects the D89 artifact and a partial
run manifest under ignored `test-results/feature024/`, then verifies its SHA, manifest provenance,
payload/file digests, non-simulated pass state and known-bad control. CI runs and uploads this lane
independently. `pnpm verify:feature024:evidence` is the full aggregate command and is expected to
remain red until the other ten real lanes exist; a partial manifest can never satisfy it.

## Evidence

Strict evidence binds exact SHA/digests/decisions, 11+ lanes, host-before/after, real-browser framing, 100k/1m corpora and known-bad outcomes. Eight roadmap states are reported separately; P2-SURF-002 is complete only as `struck_by_D89` with absence evidence. `d89BlockSale` must bind the exact receipt artifact, record the captured winning bid and charged amount as equal integers, use `captured_winning_bid_once`, and record `unusedTimeRefundMinor: 0`; the verifier also requires the existing losing-bid and post-slot-refusal total-refund controls to pass.

Validate the same-SHA evidence record with
`node tools/check-feature024-d89.mjs --evidence <feature024-evidence.json> --json`; a missing,
unequal or partial-refund record exits non-zero. The JSON report includes a sorted path/content
digest for every inventory so the D89 lane artifact is reproducible.

The aggregate verifier additionally rejects a missing/skipped lane, dirty/stale SHA, changed
expected count or lane set, unknown/duplicate entry, path escape, mismatched artifact bytes,
different manifest provenance, simulated result, failed payload or a D89 control that did not make
all six inventories red.
