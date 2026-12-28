# Feature 023 Contracts

| Contract | Boundary |
|---|---|
| `principal-classification.schema.json` | canonical identity -> all kind/disclosure consumers |
| `agent-cap-policy.schema.json` | operator governance -> command/cap evaluator |
| `attestation-receipt.schema.json` | delivery verifier -> autonomous lineage/settlement reference |
| `bot-verification.schema.json` | pinned edge/origin verifier -> evidence-only badge projector |
| `locale-board.schema.json` | exact locale/rank projection -> public read surfaces |
| `feature023-evidence.schema.json` | verification lanes -> per-roadmap-row release gate |
| `openapi.yaml` | public and caller/staff-scoped REST transport; no autonomous money or token-redemption route |

Schemas are Draft 2020-12 strict and each has a positive/negative fixture. OpenAPI 3.1.1 must lint with zero warnings and all external references resolved.

Contract laws: kind/market/operator are server-derived; fleet scopes are operator/agent isolated; Web Bot Auth evidence grants no Ever Now authority; locale credit stays exact-coordinate; and no sellable token/credit/redemption contract is permitted.
