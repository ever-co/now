# Feature 023 Security and Privacy Model

## Trust boundaries

- Agent keys, UI/MCP/assistant bodies and claimed edge headers are untrusted. Principal kind, operator, caps, eligible actions and locale coordinates are server-derived.
- Edge/CDN bot metadata is untrusted unless authenticated to origin. Otherwise origin performs the pinned verification.
- Signature directories/JWKS are external network input and an SSRF, cache-poisoning, revocation and resource-exhaustion boundary.
- Attestation providers/registries and payment rails are asynchronous external evidence; acceptance is not canonical completion.
- Staff uses exact F011 capabilities. No `is_staff` shortcut exists.

## Threat/control matrix

| Threat | Control | Known-bad proof |
|---|---|---|
| agent relabels itself/crosses board | immutable classification receipt; server-derived kind/market; disjoint coordinates | forged kind/market mutation changes zero canonical/public rows |
| correction launders reputation | append-only version + explicit relation reconciliation | incompatible rank/sales/feedback never follows |
| compromised agent widens power | keys cannot mutate keys/operator/caps/payout/notifications | self-widen request denied and audited |
| cap race/ambiguous retry | atomic global reservation + command fingerprint + reconcile-before-retry | concurrency never exceeds cap or duplicates action |
| sibling/tenant access | operator/agent scope at query/key/index boundary | mutation corpus leaks zero sibling records |
| autonomous self-enable | exact capability + decision/legal/payout/rail/risk receipt | missing/stale decision fails before any external start |
| attestation replay/substitution | slot/principal/interval/policy binding + replay reservation | wrong slot/key/time/replay cannot settle |
| forged signed-agent header | authenticated edge-origin handoff or origin verification | direct client metadata grants nothing |
| signature ambiguity | reject duplicate/folded headers; pinned structured-field/profile parser | alternate parser encodings fail consistently |
| directory SSRF/rebinding | HTTPS/public address resolution, redirect/size/time/content/key caps, DNS recheck | loopback/private/redirect/rebind fixtures fail |
| stale/revoked key | digest/versioned snapshots and explicit cache/revocation policy | revoked/stale key loses receipt/badge |
| signature replay | bounded DB-time created/expires plus atomic nonce/input reservation | same signature cannot create second receipt |
| badge overclaim | explicit evidence-only copy; no auth/authority/rate/robots bypass | valid signature cannot execute protected action |
| location privacy | explicit coarse service locale only | precise coordinate/inference/upload fields rejected |
| cross-locale rank credit | exact locale in primary/cursor/score keys | adjacent/parent/unscoped claims remain disjoint |
| token abstraction drift | static/schema/runtime mutation gate with accounting allowlist | sellable token/credit/redemption makes release red |

## Secret and private-data handling

Private keys never enter Ever Now. Public keys/card snapshots are bounded and versioned; raw fetched documents and request bodies are excluded from logs/evidence. Agent keys/caps/operator links, attestation internals and precise network metadata remain caller/staff scoped. No file or location upload is introduced.

## Availability and rollback

Limits cover signature header size/count, directory redirects/bytes/keys/fetch time, replay table growth, fleet cursor/page/action rates and locale query complexity. Breakers default to no badge/no new autonomous action/no fleet write/no locale route; they never widen access. Already-started external money reconciles under F010.

## Required security evidence

Authorization/mutation, cap concurrency, SSRF/DNS rebinding, structured-field ambiguity, official signature vectors, key rotation/revocation/replay, edge forgery, classification/locale correction, audit/redaction and TIME-only source/schema/runtime controls, all bound to exact SHA/config/protocol decisions.
