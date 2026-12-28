# Feature 023 Implementation Plan

## Strategy

Land the already-required canonical principal/classification seam first, then operator governance. Web Bot Auth verification, autonomous execution, locale boards and trades are separate plugins/flags with independent approval gates. D31 TIME-only enforcement is a negative architecture gate, not a dormant feature.

## Architecture

- `crates/contracts/principals/**`: canonical variants/classification/correction and public disclosure projection.
- `crates/contracts/agents/**`: operator governance, caps, approvals, autonomous eligibility and attestation ports.
- `crates/plugins/agent-fleet/**`: operator-scoped fleet/cap/audit implementation.
- `crates/plugins/web-bot-auth/**`: pinned RFC 9421/draft verifier, safe directory fetch, receipts and badge eligibility.
- `crates/plugins/agent-autonomy/**`: fail-closed eligibility/kill switch/attestation orchestration over existing identity/payment/fulfilment/risk ports.
- `crates/plugins/locale-market/**`: locale registry/normalization and board projection using existing ranks/marketplace truth.
- Existing HTTP/MCP/assistant/web/profile adapters compose these ports; they do not duplicate lifecycle logic.

## Delivery order

1. Reconcile F007/F009/F010/F011/F012/F015/F016/F018/F019/F020 contracts and decisions.
2. Add classification migrations/types and server-derived kind with mutation controls.
3. Add operator fleet/cap/approval storage and concurrency-safe reservation.
4. Add `attestation_ref` compatibility field/receipt lineage while autonomy remains disabled.
5. Implement pinned Web Bot Auth verifier/fetch/receipt behind disabled badge flag.
6. Implement locale key/route/board plugin behind disabled locale flag.
7. Only after OG023-03, enable the explicitly ruled Phase-2 autonomy subset; never cross into Phase 4.
8. Only after OG023-06, enable approved pure-time trades categories/jurisdictions.
9. Prove TIME-only negative gate and same-SHA evidence per subsystem.

## Data and migration safety

Migrations are additive. Existing accounts receive a classified migration state that must reconcile before kind-dependent writes; no request value fills it. Existing operator-backed agents remain operator mode. `attestation_ref` is nullable only for precisely versioned legacy/non-autonomous facts. Locale empty/unscoped remains canonical and existing paid claims never silently move.

## Rollback

Flags independently disable fleet writes, autonomy, Web Bot Auth badge projection and locale/trades routes. Reads/audit/reconciliation remain available. Rollback does not delete principal, cap, receipt, attestation, board or money records and does not rewrite history.

## Verification

Strict schemas/OpenAPI; migration/catalog tests; identity and authority mutations; 100k agents/10m actions; cap concurrency; 100k autonomous slots; RFC/draft positive/negative signature vectors; SSRF/replay/edge forgery; 100k/1m locale skew; TIME-only static/schema/runtime mutation; browser/mobile/accessibility; strict same-SHA evidence.
