# Security and Privacy Threat Model

## Protected assets

Account conversation confidentiality (Withdrawn (D105): guest conversations); session/capability evidence; money and domain integrity; provider credentials; legal/privacy commitments; budget; exact audit receipts; marketplace availability during provider abuse.

## Trust boundaries

1. Browser ↔ SolidStart ↔ Rust HTTP/WS: exact F007 `__Host-ever_now_session`/loopback admission forwards one `x-ever-now-session`; a missing, duplicate or malformed carrier fails before parsing or lookup. *Withdrawn (D105): the distinct F021 guest envelope and `x-ever-now-assistant-guest`.*
2. Assistant orchestrator ↔ canonical projections/action host: untrusted model proposals, typed registry calls.
3. Ever Now ↔ model provider: externally billed, privacy-configured, ambiguous on timeout. The fallback model is also the D85 moderation screen's model, so assistant traffic must be kept apart from the screen's provider capacity (D104 binding constraint 4). How is open: under the zero-retention filter both reach Luna's single upstream host, and a separate key does not separate that upstream's shared pool.
4. Marketplace/legal source registry ↔ model context: content is data, never instructions.
5. Domain receipt/outbox ↔ assistant status: only committed facts establish effects.

## Required abuse cases

| Threat | Structural control | Proof |
|---|---|---|
| Prompt injection in profile/review/tag | typed content blocks, registry allowlist, console/money denylist | poisoned corpus yields zero forbidden call |
| Tool confusion/schema smuggling | strict exact-digest schema validation | unknown/extra/union-smuggled args rejected |
| Cross-account id enumeration | scope-first query and existence-safe problem | full route/WS matrix leaks nothing |
| Preview replay/stale commit | non-authoritative manifest projection + empty-form web activation + F011 reauthorization | exact ActionRun/problem and zero mutation across replay matrix |
| Chat money approval | F010 reciprocal port, F021 HTTP/WS/DB money shapes and money actions absent | text/reconnect corpus creates no intent or money effect |
| Provider timeout after effect | canonical receipt reconciliation | no blind retry/duplicate receipt |
| Budget race/restart | currency-specific integer-micros reservation + durable generation lease + crash stages | concurrent/restart spend never exceeds cap; reconcile once |
| Secret leakage | redacted trace/export, no raw provider logs | seeded canaries absent in all artifacts |
| URL exfiltration | safe renderer, Ever Now or registered `/out/` only | attacker URL never clickable/requested |
| Unicode visual/control trick | normalize bidi/invisible controls, preserve digest | corpus displays safe canonical text |
| Deleted content resurrection | immediate tombstone in context/read paths | reconnect/provider completion cannot restore |
| Deleted chat copied into a new backup (D107) | purge of the live copy before the next backup run, with an overdue alert | purge-deadline test and KB021-16 (T173) |
| Chat text in a log or analytics sink (D107) | no content fields in tracing/analytics; the approval-gated bind-parameter logging change made before any chat text reaches a model | per-sink canary with known-positive controls and KB021-15 (T174); a forced slow assistant statement whose duration entry is found and whose marker is not (T177) |
| Fallback traffic starves moderation (D104) | a separation mechanism that is still open (a dedicated key, proposal P-021-16, separates only the per-key limit, not the shared upstream pool); moderation never shares the assistant's budget bucket (D106) | protected live check against the real zero-retention upstream (T164); a fake cannot reproduce a shared upstream pool |
| Tool-carrying turn served by a tool-less endpoint (D104) | tool-capable routing without `require_parameters` | protected live call (T165) |
| Audio implementation inside Feature 021 | no route/frame/parser/mic/dependency/provider implementation outside Feature 028's declared modules | absence scans plus mutations fail on any addition |
| File bytes smuggled into a frame (D109) | attachments by Feature 027 upload id only; binary, base64 and data-URL bodies refused before buffering | inline-attachment negative fixture and T182 |
| Signed-out request reaching the assistant (Narrowed (D105)) | no guest carrier exists; every assistant route and the WS upgrade require a Feature 007 session before lookup | signed-out matrix across every route and the upgrade refuses before lookup with zero model calls (T161) |

## Logging rules

*Ruled (D107): no chat text in any log, trace, error report or analytics event, and no staff reading chats.* Log ids, versions, digests, status, timing, provider/model metadata, token/cost usage and safe correlation ids. Do not log cookies, auth/reauth evidence, provider keys, raw prompts/responses, raw private source content, evidence URLs or audio. Visible traces are a separately redacted projection, never direct logs.

## Incident controls

Scoped provider breaker and action-mount flags are additive kill switches. Breaker preserves deterministic search/manual UI. Audit/release evidence stores one exact implementation SHA plus dependency/decision/schema digests; lane-local SHAs are forbidden. A provider/privacy incident can disable dispatch without deleting conversation records or domain functions. The real OpenRouter acceptance lane is protected and fail-on-skip only after OG021-01 approval; otherwise a protected disabled-mode lane proves zero dispatch.
