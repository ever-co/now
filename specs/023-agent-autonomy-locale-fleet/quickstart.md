# Feature 023 Verification Quickstart

## Preconditions

1. Record exact product SHA and reciprocal F007/F009/F010/F011/F012/F015/F016/F017/F018/F019/F020/F021 contract digests.
2. Load decisions from `approval-gates.md`; keep undecided capabilities disabled.
3. Pin RFC 9421 plus an exact Web Bot Auth draft/profile/config digest. “Latest” is invalid evidence.
4. Create isolated synthetic corpora; no Docker/runtime failure during an announced restart is a product verdict.

## Required command contract

```text
test:contracts:feature023
test:db:feature023
test:identity:feature023
test:fleet:100k
test:fleet-actions:10m
test:autonomy:100k
test:web-bot-auth
test:locale:100k
test:locale:1m
test:time-only
test:e2e:feature023
test:a11y:feature023
verify:feature023
```

## Golden path

1. Activate an operator-backed agent principal and prove server-derived kind across profile/board/rank/REST/MCP/assistant.
2. Create sibling agents, freeze caps, execute within them, require a single-use operator approval above threshold and inspect notifications/audit.
3. If OG023-03 is approved, enable the exact permitted autonomy subset, freeze eligibility/policies and settle one completed slot with the same typed `attestation_ref` lineage.
4. Verify a pinned Web Bot Auth request at edge/origin, create an evidence-only badge receipt, rotate/revoke the key and observe the public tombstone.
5. If OG023-05/06 are approved, activate one coarse locale board and pure-time trades category; compare UI/REST/MCP order and disjoint credit.
6. Run TIME-only mutation controls proving token/credit/redemption product concepts fail the gate.

## Known-bad controls

Caller-selected kind/market; incompatible-history inheritance; sibling enumeration; cap race; reused approval; autonomous self-enable; missing/replayed attestation; forged edge header; duplicate/folded signature; directory SSRF/rebind; draft drift; cross-locale credit; trades without gate; and token/redemption route must each turn release red.

## Evidence

Strict `feature023-evidence.json` binds exact SHA/fingerprints/digests/decisions and per-subsystem commands/artifacts/corpora/protected status. Roadmap updates seven stable rows separately; green Web Bot Auth cannot complete autonomy or locale/trades.
