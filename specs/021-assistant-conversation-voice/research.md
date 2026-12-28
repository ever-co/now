# Research: Embedded Assistant, Conversations and Voice Boundary

Product decisions outrank research. Current repository facts and official provider/standards sources are separated from proposals.

## Confirmed repository state

- `crates/plugins/assistant/src/lib.rs`, `crates/contracts/model-gateway/src/lib.rs`, `crates/plugins/model-openrouter/src/lib.rs` and `packages/shell/shell/src/index.ts` are scaffolds at the specification base SHA.
- `crates/api/src/sse.rs` and `docs/architecture/realtime.md` reserve the shared hub's bidirectional WebSocket lane for the assistant under D64/D65; no assistant WS route exists yet.
- The public and dashboard pages do not yet render an assistant shell or chat/voice behavior.
- Feature 007 owns deployed `__Host-ever_now_session`, loopback `ever_now_session`, `x-ever-now-session` forwarding and raw credential/CSRF precedence. It defines no guest-session authority for F021, and under D105 none is wanted.
- Feature 010 defines exact `PaymentOperation` kind, `provider_outcome`, `application_state` and correlation but no reciprocal assistant money-intent/handoff port.
- Feature 011 owns the manifest integer `contract_version`, `manifest_digest`, side-effect class, frozen principal/delegation context, one dispatcher and exact `ActionRun`/`ActionProblem`/Feature 012 challenge composition.
- Feature 016 publishes the required discovery projection contract. Feature 018 has only an unpublished working package, so `DEP021-018-01` keeps its projection-backed answers unavailable. Feature 019 has no published package, so `DEP021-019-01` keeps its notification/escalation integration absent.
- Feature 020 defines the committed public action registry package. F021 consumes its committed schema digest and fails closed if later bytes diverge.
- The product research on the embedded assistant and shell is a design proposal. Its provider/model/rate/TTL numbers are not rulings.

## Binding product decisions

### D65 as narrowed by D105 — eager shell for signed-in readers, lazy runtime

*Narrowed (D105).* The shell and real textarea are in initial server HTML on every route a signed-in account loads, with final geometry; a signed-out route has no assistant markup and a 0px column, a rule `develop` enforces in `apps/web/e2e/shell.spec.ts` (`dc7edd7`). Runtime begins on first interaction; idle may prefetch but not execute and must skip saver/slow connections. No keystroke may be lost, CLS remains zero, and evidence asserts board content is LCP.

### D74 — mobile, accessibility and crawlers

Mobile uses a docked assistant bar expanding on tap. WCAG 2.2 AA is gated. AI crawlers retain full page/API/MCP access; an LLM cost throttle may degrade the panel but cannot thin public content.

### D87 as amended by D109 — uploads on four surfaces

A browser recording sent to a server STT endpoint is an upload. D109 allows uploads on four surfaces, two of them in the assistant chat: voice messages (zero-retention transcription, audio not kept) and file attachments (the model reads them; engineering sets types and limits). FR087 makes such a decision a new feature and protocol revision, so voice is Feature 028 and the v1 absence gates stay, anchored on FR087. Attachments travel by Feature 027 upload id. Treating “ephemeral” as “not an upload” would be an invented exception; D109 is the ruling that allows the upload.

### D85 — moderation provider does not select the assistant provider

D85 fixes GPT-5.6 Luna via OpenRouter for moderation and explicitly says the assistant model provider is a separate open input. Therefore D85 is relevant negative authority: it cannot close OG021-01 or justify a live assistant OpenRouter call. A protected real OpenRouter lane becomes required only if a later assistant-specific decision closes OG021-01; otherwise release evidence must prove zero provider dispatch.

### D104 — the models are chosen; hosts and order are not

D104 is the assistant-specific decision OG021-01 asks for, but only half of it. It names `deepseek/deepseek-v4.1-flash` as the chat model and `openai/gpt-5.6-luna` — D85's moderation model — as the one fallback, answering only on FR080's terms. It does not set hosts or provider order, and its item 4 says the gate cannot be approved without them. So the gate stays fail-closed at deterministic search and the provider lane stays in `disabled` mode. Its binding constraints become FR101–FR105: pinned ids and served-host records; reasoning tokens as output with an empty completion treated as a failure; no price copied from the ruling; separation from moderation's rate pool, not only its budget; a live proof that tool-carrying turns never reach a tool-less endpoint; a disclosure that covers every reachable host; and a re-runnable check that calls both models. Host and price figures that are not in a filed ruling are cited from the OpenRouter assistant and speech-to-text measurement as to be measured, not repeated here.

## Provider routing and privacy findings

OpenRouter supports ordered provider preferences, fallbacks and routing controls. Its current official provider-routing documentation exposes `data_collection: "deny"` and a `zdr` control, but these controls are request policy and do not make all providers identical. Ever Now must version the exact routing/privacy policy and record the actual provider/model that served. Sources:

- [OpenRouter provider routing](https://openrouter.ai/docs/guides/routing/provider-selection)
- [OpenRouter data collection](https://openrouter.ai/docs/guides/privacy/data-collection)
- [OpenRouter provider logging](https://openrouter.ai/docs/guides/privacy/provider-logging)
- [OpenRouter zero data retention](https://openrouter.ai/docs/guides/features/zdr)
- [OpenRouter router metadata](https://openrouter.ai/docs/guides/features/router-metadata)

Decision: expose data collection/ZDR/provider logging as explicit owner-controlled routing policy, never assume provider defaults. Store the requested and served model/provider plus policy version for audit. Default product telemetry stores metadata/digests rather than content.

## Tool-calling authority finding

OpenRouter's tool-calling flow lets a model return structured tool calls; the application decides whether and how to execute them. This supports the core boundary: a proposal is untrusted input to the Ever Now host, not authority. Ever Now validates against Feature 020 schemas and Feature 011 capability state at execution time. Source: [OpenRouter tool calling](https://openrouter.ai/docs/guides/features/tool-calling).

Decision: the gateway returns typed proposals. Only the assistant host has a registry consumer; only the canonical action layer can produce a preview/receipt. The provider never receives execution credentials.

## Accessibility finding

WCAG 2.2 is a W3C Recommendation. D74 selects AA, so keyboard resize, focus order, landmarks, status announcements, target size, focus obscuring and accessible authentication behavior are release requirements rather than advisory UX. Sources: [WCAG 2.2 Recommendation](https://www.w3.org/TR/WCAG22/) and [WCAG 2.2 new success criteria](https://www.w3.org/WAI/standards-guidelines/wcag/new-in-22/).

Decision: route-manifest axe tests (signed-in and signed-out loads, D105) plus keyboard/screen-reader-specific browser assertions. A zero-violation automated scan alone is insufficient for pre-hydration input adoption, focus preservation and live-stream announcements.

## Transport decision

Confirmed internal architecture assigns server-only updates to SSE and bidirectional assistant traffic to WebSocket on the existing hub. Earlier research proposed transient SSE per reply; D64 and current architecture docs supersede it.

Decision: HTTP manages list/export/delete, preview reads and empty-form web confirmation. One same-origin WebSocket, admitted by exactly one forwarded F007 session (Withdrawn (D105): or a distinct F021 guest envelope), handles text sends, acknowledgements, tool/preview status and token deltas. It has no confirm/money/audio frame. Durable per-conversation sequences support reconnect; delivery is never a domain receipt.

## Retrieval decision

Volatile marketplace facts must come from live canonical projections/actions. Repository-controlled product/legal documents need a publication registry containing version, effective date, digest, URL and revocation state. Answers retain the exact snapshot used.

Decision: each material factual paragraph references citations. Inferences are labeled. Missing, stale, revoked or conflicting authority yields “cannot confirm.” Degrade mode runs deterministic search and sourced canned explanations without the provider.

## Conversation and retention decision

*Withdrawn (D105): the research proposal's seven-day guest conversation and automatic guest-to-account merge, dropped with the whole guest design.*

D107 rules OG021-03 for conversations and messages: kept until deleted or the account closes, hidden at once and purged from backups within the rotation, zero retention and no training at providers, usage data only, no chat text in logs or analytics, no staff reading. It leaves the preference mirror, the rotation length, usage-row deletion and escalation unruled. Its own "History still cannot ship" section is binding here: OG021-03's artifact names a Feature 012 policy digest, and Feature 012 is Draft with no conversation deletion contract. Re-anchoring the gate on D107 is proposal P-021-01, not a ruling.

Decision: *Withdrawn (D105): current-visit guest continuity through a distinct F021-owned `__Host-ever_now_assistant_guest`/loopback carrier forwarded as `x-ever-now-assistant-guest`.* D105 makes the assistant sign-in only and drops guest chat rather than deferring it, so no guest carrier, conversation, tool set, bucket or merge exists. Authenticated history/export/delete ship only against Feature 007/012 reciprocal contracts and approved retention.

## Non-money write decision

Model prose cannot be the confirmation record. Reversible non-money writes use a deterministic non-authoritative server projection keyed by Feature 011 action id, integer contract version, manifest digest and `side_effect_class=non_money_write`, plus normalized input/target/policy digests, diff and expiry. An empty-form same-origin web activation invokes Feature 011; WebSocket confirmation is forbidden.

Decision: provider retries cannot regenerate/commit a preview after ambiguity. Resolve by preview/ActionRun lookup. Tool traces connect proposal → validation → preview → web activation → exact ActionRun reference.

## D108 — what the assistant may change

D108 answers OG021-07 for a closed list (FR114) and leaves the avatar change's and the schedule tool's risk classes unruled, so both are registered but not mounted and stay outside the action digest. Its binding constraints come from the code: both saves replace the whole record, so a preview must carry every unchanged field; the fee a buyer pays comes from the canonical quote with when it applies; the assistant never carries `kind`; access details are redacted outside the holder's preview; relay messages and reviews are final; Confirm is not publication, so a D85 hold is reported; and link verification only starts the provider's flow, which cannot complete on `develop` today. Feature 011's dispatcher is unbuilt, so a thin in-process action layer for exactly this list is proposal P-021-09, recorded in Feature 011's plan as a proposal too.

## Money decision

The assistant cannot execute money actions, and the pinned Feature 010 contract does not define a frozen assistant intent. Creating a local intent/lifecycle would shadow money truth.

Decision: keep money handoff HTTP/WS/DB contracts absent under `DEP021-010-01`. A later reciprocal port must compose exact Feature 010 `PaymentOperation` and Feature 011 `ActionRun`; typed text, model calls, reconnect or replay can never activate payment/withdrawal.

## Voice/STT/TTS decision

OpenRouter documentation may describe STT, but provider capability is not launch authority: voice rests on D109 and on Feature 028's own gates, never on a provider page.

Decision: Feature 021 ships no voice artifact, and keeps negative route/import/dependency/bundle/browser/mutation evidence for its v1 surface. Voice is Feature 028 (`specs/028-assistant-voice-messages/spec.md`), which needs the rulings on consent, supported locales and the speech-to-text model before anything mounts; the model candidate and its zero-retention check are to be measured (the OpenRouter assistant and speech-to-text measurement), not ruled. TTS stays behind OG021-06.

## D106 — the site-wide ceiling

D106 answers OG021-02: $50 per UTC day site-wide for assistant calls only, per-account spend limits left to builders, USD only, and a ceiling only a new ruling can raise. It caps what the provider actually bills, not what was estimated, so estimates price the most expensive reachable zero-retention host and count reasoning as output. The moderation screen shares a model with the assistant's fallback but never a bucket. The gate still waits on its budget config digest. Message-rate limits, a standing lower ceiling, speech-to-text counting and a ceiling alert are open.

## Cost and reliability decision

Provider calls create externally billed side effects even when the client disconnects. Budget enforcement therefore needs reservation-before-dispatch and exactly-once close/reconcile, not a post-hoc counter. Tool effects create another ambiguity boundary.

Decision: currency-specific integer-micros reservations, no floats/cross-currency aggregation, durable generation leases and explicit `send_started`/provider-accepted/streaming/terminal/usage-reconciled crash stages; client cancellation; ordered approved fallback only before possible effects; receipt reconciliation after ambiguity; scoped breaker; deterministic fallback. Absolute rates/caps/timeouts remain owner config.

## Standards baseline

- Problem responses consumed through Feature 020 use RFC 9457 semantics.
- JSON Schemas use Draft 2020-12 and reject undeclared properties.
- HTTP lifecycle contract uses OpenAPI 3.1.1.
- Public action parity consumes Feature 020's MCP registry/current protocol rather than duplicating its version.

## Rejected alternatives

| Alternative | Why rejected |
|---|---|
| Client-only localStorage conversations | breaks cross-device, budgets, deletion and single truth |
| Server-personalized shell on cacheable routes | fragments cache and risks layout shift |
| Runtime initialization on idle | contradicts D65; invisible Lighthouse cost is still cost |
| Prompt-only safety | model can be confused; structural allowlists/authority are required |
| Model-supplied fee arithmetic | conflicts with canonical Feature 010 money truth |
| Chat “yes” as confirmation | not a durable explicit UI ceremony and unsafe under injection/STT errors |
| Feature 021 frozen money-intent lifecycle | Feature 010 publishes no reciprocal port; would shadow operation/provider/application truth |
| WebSocket preview confirmation | bypasses the fixed Feature 007 web admission and Feature 011 dispatcher surface |
| Feature 007 guest-session reuse | no such authority contract exists; would invent identity ownership; D105 now drops guest chat altogether |
| Automatic guest merge | unapproved identity/privacy choice; nothing to merge under D105 |
| Any assistant teaser or "sign in to chat" panel on signed-out routes | D105 binding constraint 2: needs a new ruling |
| “Ephemeral audio is not upload” | contradicts D87's plain language; D109 is what allows the upload, not a reinterpretation |
| Voice as a flag inside Feature 021 | FR087 and D109 binding constraint 4 require a new feature and protocol revision |
| Attachment bytes inside WebSocket frames | binary frames stay forbidden; upload ids keep scanning and purge in Feature 027 |
| Blind fallback/retry after a tool round | can duplicate effects after ambiguous response |
| Provider analytics as source of truth | violates own-DB truth and budget correctness |

## Open decisions

The nine approval gates in `spec.md` are intentionally unresolved. Implementation must not fill them from provider defaults, research recommendations or convenience values.
