# Contract Inventory

| File | Role | Launch posture |
|---|---|---|
| `openapi.yaml` | HTTP lifecycle/preview/WS-upgrade and exact F007/F011/F012 composition | no money-handoff, audio or attachment-upload routes; messages reference Feature 027 upload ids |
| `protocol.md` | ordering, authority, replay and privacy semantics | WebSocket v1; text only |
| `assistant-protocol.schema.json` | strict frame wire schema | rejects audio, inline attachment bytes and arbitrary action frames |
| `conversation.schema.json` | public lifecycle projection | omits internal scope id |
| `action-preview.schema.json` | non-authoritative F011 manifest projection | exact integer version/digest and `non_money_write` only |
| `retrieval-snapshot.schema.json` | immutable grounding and citation snapshot | grounded answers reject stale/revoked sources |
| `conversation-export.schema.json` | export/redaction lifecycle | strict pending/ready/failed/expired union |
| `gateway-accounting.schema.json` | durable integer-micros reservation/reconciliation | currency/scale/lease/crash-safe stages |
| `feature021-evidence.schema.json` | exact-SHA release evidence | sixteen terminal lanes; 100k corpora; nine gate ids (*Withdrawn (D105): OG021-04, recorded withdrawn*); filed D104–D109 decision pins; exact dependency locks |
| `validate-contracts.cjs` | the package gate (T010) | strict schemas, named fixtures with pinned reasons, id closure, D105 greps, filed-ruling citations, OpenAPI references; `--self-test` proves each check can fail |

All seven schemas are Draft 2020-12 and strict. Every `*.valid*.json` fixture must validate and every `*.invalid*.json` fixture must fail at the location and keyword `validate-contracts.cjs` pins for it; a fixture that pins one rule also carries a repair that must make it pass, so it cannot fail for a different reason. The protocol pairs prove text-only client input and secret-free server output. OpenAPI is 3.1.1, references package schemas, and embeds machine-compared F011 `ActionRun`/`ActionProblem` plus F012 legal-challenge compatibility projections because an Overlay subtree is not a reusable component document.

No contract creates an audio upload permission, parser, mic control or STT dispatch: voice is Feature 028 (D109), including the compile-time interface placeholder. Chat attachments appear only as Feature 027 upload ids; the limit of 4 per message is proposal P-021-15. No contract creates a Feature 010 money intent or terminal state; `DEP021-010-01` is release-blocking until the owning reciprocal port exists.
