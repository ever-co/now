# Requirements Quality and Release Checklist

Unchecked means unverified. A reviewer must cite the exact artifact or source line before checking an item.

## Scope and decisions

- [ ] CK001 Outcome names user-visible success and fail-closed voice behavior.
- [ ] CK002 Assistant, gateway and domain ownership boundaries are non-overlapping.
- [ ] CK003 D64 WebSocket direction supersedes the older transient-SSE proposal.
- [ ] CK004 D65 eager-shell/lazy-runtime constraints are complete for signed-in readers, and D105's signed-out absence (no markup, no geometry, no stylesheet weight) is complete (Narrowed (D105)).
- [ ] CK005 D74 mobile/WCAG/crawler consequences are complete.
- [ ] CK006 Feature 021's v1 surface has no audio parser, route, mic, upload, STT implementation or dispatch, and voice is Feature 028.
- [ ] CK007 Provider/model/rate/TTL research defaults are not presented as rulings.
- [ ] CK008 Every dependent feature has a reciprocal contract and fail-closed consequence.
- [ ] CK009 Phase-later capabilities are not implied by launch plumbing.
- [ ] CK010 No requirement creates a new standalone service without measurement.

## Shell and performance

- [ ] CK011 *Narrowed (D105).* Every route class, including error/modal/auth/dashboard, is in the shell manifest twice: signed in with the assistant landmark, signed out with none and a 0px track.
- [ ] CK012 *Narrowed (D105).* Initial HTML of a signed-in route has one accessible assistant landmark and real textarea (signed-in routes only).
- [ ] CK013 Textarea value, selection and IME adoption are specified.
- [ ] CK014 Runtime intent triggers are exact and idempotent.
- [ ] CK015 Idle prefetch is non-executing and saver/2g suppressed.
- [ ] CK016 Desktop/tablet/mobile geometry and final-size reservation are testable.
- [ ] CK017 D74 docked mobile bar is distinct from a nav icon/FAB.
- [ ] CK018 Assistant and checkout sheets cannot stack and draft survives.
- [ ] CK019 A cached shell never serves one audience's assistant markup to the other.
- [ ] CK020 Preference storage is functional-only and non-identifying.
- [ ] CK021 No-JS fallback remains useful.
- [ ] CK022 Keyboard resize/collapse/focus/reduced-motion behavior is specified.
- [ ] CK023 Critical and lazy bundle budgets are measured, and the same task proves no voice/audio chunk exists.
- [ ] CK024 CLS requires 0.00 rather than score-only evidence.
- [ ] CK025 LCP evidence asserts the selected element is board content.
- [ ] CK026 100k-corpus measurement is required for performance claims.
- [ ] CK027 Deferred field cost/prefetch is not hidden behind Lighthouse score.

## Conversation identity and lifecycle

- [ ] CK028 Conversation ids are opaque and scope is immutable.
- [ ] CK029 Account scope comes only from exact Feature 007 session admission, and a request without it is refused before lookup. *Withdrawn (D105): the distinct hashed F021 guest envelope.*
- [ ] CK030 Every read/write/stream/export/delete query scopes before existence disclosure.
- [ ] CK031 *Withdrawn (D105): guest current-visit continuity; there is no guest continuity to bound.*
- [ ] CK032 *Withdrawn (D105): guest history/search/cross-visit/merge gates; the design is dropped, not gated.* Account history search stays a separate gate (CK115).
- [ ] CK033 Message append order is durable and per-conversation monotonic.
- [ ] CK034 Client idempotency handles same-body replay and different-body conflict.
- [ ] CK035 WebSocket ack/resume cannot duplicate effects.
- [ ] CK036 New-chat archives without cross-conversation memory.
- [ ] CK037 Authenticated history cursor is stable and offset-free.
- [ ] CK038 100k-message pagination has an indexed bounded-plan acceptance.
- [ ] CK039 Strict export schema includes citations, redacted traces, canonical receipt refs and Feature 012 retention state.
- [ ] CK040 Export excludes credentials, raw prompts and private authority evidence.
- [ ] CK041 Delete hides immediately before async policy cleanup.
- [ ] CK042 Delete/provider cleanup ends in a strict non-content receipt/lifecycle state and never re-exposes tombstoned content.
- [ ] CK043 No numerical retention SLA ships without Feature 012/approved policy. *Amended (D107): D107 approves no TTL (kept until deleted), and the rotation length stays unset.*

## Retrieval and rendering

- [ ] CK044 Volatile marketplace answers query canonical projections.
- [ ] CK045 Fee answers call canonical money quotes and never local arithmetic.
- [ ] CK046 Legal answers carry exact document id/version/effective date/URL.
- [ ] CK047 Source snapshot has digest, version, as-of, visibility and revocation.
- [ ] CK048 Material factual paragraphs render citation ids.
- [ ] CK049 Confirmed fact, inference and recommendation are distinguishable.
- [ ] CK050 Stale/revoked/conflicting sources produce “cannot confirm.”
- [ ] CK051 User/marketplace content enters typed data blocks only.
- [ ] CK052 Bidi/invisible normalization retains original-byte audit digest.
- [ ] CK053 Safe markdown rejects raw HTML/scripts/data URLs.
- [ ] CK054 Outbound links are limited to Ever Now or registered `/out/` routes.
- [ ] CK055 Revocation blocks new answers but preserves prior audit snapshot.
- [ ] CK056 Deterministic search/canned sourced answers require no provider.

## Tools, previews and authority

- [ ] CK057 Tool names/schemas derive from Feature 020 registry.
- [ ] CK058 Mounted tools derive per request from the frozen current Feature 007 principal and exact Feature 011 authority/delegation context.
- [ ] CK059 Provider/model never receives an execution credential.
- [ ] CK060 Model proposals are schema-validated untrusted input.
- [ ] CK061 *Withdrawn (D105): the guest-envelope tool set.* No tool is reachable without a Feature 007 session.
- [ ] CK062 Console-only action denylist is explicit.
- [ ] CK063 Money action denylist is explicit and structural.
- [ ] CK064 Preview is a non-authoritative server-derived deterministic projection of an exact Feature 011 manifest.
- [ ] CK065 Preview includes exact action id, integer contract version, manifest/input/target digests, `side_effect_class=non_money_write`, target generation, diff, impact, capability and expiry.
- [ ] CK066 Model prose cannot become executable preview text/payload.
- [ ] CK067 Confirmation is an empty-form same-origin web activation and the handler delegates only to the Feature 011 dispatcher.
- [ ] CK068 Preview id is opaque, scoped, expiring and single-use.
- [ ] CK069 Feature 011 commit rebuilds frozen authority, checks object/action/policy versions and returns exact `ActionRun`, `ActionProblem` or Feature 012 challenge.
- [ ] CK070 Stale/expired/replayed/cross-account previews do not mutate.
- [ ] CK071 Ambiguous outcomes reconcile preview/domain receipts before retry.
- [ ] CK072 Audit links proposal through canonical receipt.
- [ ] CK073 Visible trace has exact action/digest and redacted data.
- [ ] CK074 F020 registry and F011 manifest/dispatcher/F012 challenge parity reject schema or authority drift.
- [ ] CK075 No assistant-only domain state machine exists.

## Money boundary

- [ ] CK076 Claim/bid/buy/withdraw are absent from executable assistant tools.
- [ ] CK077 `DEP021-010-01` blocks money handoff until exact Feature 010 `PaymentOperation` and Feature 011 `ActionRun` reciprocal ports exist.
- [ ] CK078 F021 defines no money intent, amount, operation, provider outcome, application state, continuation, receipt proxy or lifecycle.
- [ ] CK079 Public HTTP/WebSocket contracts expose no money-handoff success resource or frame.
- [ ] CK080 Chat text, model call, WS frame and retry cannot activate canonical money confirmation. *Withdrawn (D105): the guest envelope case.*
- [ ] CK081 Legal acceptance and money authority stay wholly on Feature 010/011/012 owning surfaces.
- [ ] CK082 Missing-port calls fail before provider/domain/ledger work with safe correlation.
- [ ] CK083 Traces describe only ordinary manual navigation and never project money status.
- [ ] CK084 A future port preserves Feature 010 operation kind, `provider_outcome`, `application_state` and correlation without shadow state.
- [ ] CK085 Generated registry/docs/replay output makes money actions non-executable.
- [ ] CK086 Money red-team includes typed/spoken yes, injection, reconnect and timeout with zero intent/effect. *Withdrawn (D105): the guest case.*

## Gateway, privacy, cost and reliability

- [ ] CK087 Assistant, model-gateway and OpenRouter adapter remain separate modules.
- [ ] CK088 Provider keys never enter browser, logs, traces or exports.
- [ ] CK089 Routing policy versions models/providers/fallbacks/timeouts/tool support.
- [ ] CK090 Data collection/ZDR/training/logging are explicit policy, not defaults.
- [ ] CK091 Attempt records requested/actual model/provider, provider id and crash-stage dispatch phase.
- [ ] CK092 Attempt records policy, time, token usage, integer cost micros, ISO currency/fixed scale, outcome and ambiguity.
- [ ] CK093 Currency-specific integer-micros reservation is atomic, durably leased and precedes dispatch.
- [ ] CK094 Reservation closes integer actual micros and releases remainder exactly once; floating/cross-currency aggregation is rejected.
- [ ] CK095 Concurrent and crash/restart cap tests prove no race overspend or lease double-close.
- [ ] CK096 Cancellation reconciles late provider billing through durable crash-stage recovery.
- [ ] CK097 Fallback is allowed only under approved/retry-safe conditions.
- [ ] CK098 Possible tool effect triggers receipt lookup before retry.
- [ ] CK099 Circuit breaker is scoped, observable and reversible.
- [ ] CK100 Breaker/provider outage preserves deterministic/manual paths.
- [ ] CK101 Own DB is budget/attempt truth.
- [ ] CK102 Raw content telemetry is disabled pending approved policy.
- [ ] CK103 Raw prompt/response logs are disabled by default.
- [ ] CK104 LLM abuse caps never reduce crawler page/API/MCP access.

## Voice and later gates

- [ ] CK105 Production/default UI and all three browser engines have no mic or TTS control.
- [ ] CK106 Production/default API/protocol/build graph has no audio endpoint, parser, upload, decoder or STT dispatch, and attachments appear only as upload ids (Amended (D109)).
- [ ] CK107 Audio-shaped requests/binary frames reject before body buffering or provider work.
- [ ] CK108 Feature 021 exposes no voice enable flag; D109 amended D87, so voice arrives only as Feature 028 with its own protocol revision (Amended (D109)).
- [ ] CK109 *Moved (D109): the no-input-bytes interface placeholder is Feature 028's.* Feature 021 ships no voice artifact.
- [ ] CK110 Dependency and bundle scans prove no mic/media-recorder/audio-capture or server audio-parser dependency.
- [ ] CK111 Route-manifest evidence proves no transcription route or mic control in Chromium, Firefox and WebKit.
- [ ] CK112 Controlled audio parser/mic/frame/STT mutations outside Feature 028's declared modules turn the absence lane red (Amended (D109)).
- [ ] CK113 Feature 021 evidence cannot exercise or claim an audio fixture; voice evidence is Feature 028's (Amended (D109)).
- [ ] CK114 TTS remains a distinct blocked gate and is not implied by D109 or Feature 028.
- [ ] CK115 History search, cross-conversation memory and escalation each remain separate gates. *Withdrawn (D105): guest history/merge.*

## Verification and evidence

- [ ] CK116 Seven JSON Schemas are strict Draft 2020-12.
- [ ] CK117 Every named positive fixture passes and every named negative fixture fails for its pinned reason, proven by a repair that makes it pass where the fixture pins one rule, including strict server-frame secret denial and evidence lane-SHA rejection.
- [ ] CK118 OpenAPI 3.1.1 lints with zero warnings and contains no audio route. *Withdrawn (D105): the guest security scheme, which must stay absent too.*
- [ ] CK119 Protocol schema rejects binary/audio/arbitrary action frames.
- [ ] CK120 Every FR001–FR126 maps to exact-path tasks.
- [ ] CK121 Every SC001–SC028 maps to executable evidence.
- [ ] CK122 Each OG021 gate has config validation and fail-closed proof.
- [ ] CK123 Eighteen known-bad controls each make the intended gate red.
- [ ] CK124 Release evidence binds exact 40-char SHA and package fingerprint.
- [ ] CK125 Evidence requires all sixteen named lanes terminal success and one shared exact implementation SHA.
- [ ] CK126 Evidence rejects skipped lanes, undersized corpora and provider false passes; blocked provider mode proves zero dispatch, while approved mode requires a protected real OpenRouter call and fails on skip/pending.
- [ ] CK127 Real Chromium, Firefox and WebKit matrix covers public/auth/dashboard/error/checkout routes and three viewports.
- [ ] CK128 Cross-account matrix covers list/get/stream/export/delete/reconnect.
- [ ] CK129 Docker restart/outage is not misclassified as product failure without rerun evidence.
- [ ] CK130 Roadmap status changes only via validated same-SHA evidence.

## Ruling reconciliation

- [ ] CK131 Model ids are D104's exact pins, Luna is the only fallback, and no host, provider order, timeout or price is chosen in code or copied from a ruling file (D104).
- [ ] CK132 Assistant traffic's separation from the moderation screen's provider capacity, shared upstream pool included, is proven on the real zero-retention upstream before switch-on; a separate key alone does not count (D104 binding constraint 4).
- [ ] CK133 A live call proves a tool-carrying turn never lands on a tool-less endpoint (D104 binding constraint 5).
- [ ] CK134 The sub-processor disclosure covers every host the routing can reach, or the routing names its hosts; switch-on is blocked otherwise (D104 binding constraint 6).
- [ ] CK135 A re-runnable live check calls both V4.1 Flash and Luna through the zero-retention filters (D104 binding constraint 7).
- [ ] CK136 Budget validation rejects a site-wide ceiling above 50,000,000 USD micros, missing/unlimited/above-ceiling account buckets and non-USD buckets (D106).
- [ ] CK137 The moderation screen never reserves against, reads or is stopped by the assistant bucket (D106 binding constraint 1).
- [ ] CK138 Reconciled actual micros per UTC day never exceed 50,000,000, with worst-case-host estimates and late usage counted against the reservation day (D106 binding constraint 2).
- [ ] CK139 Speech-to-text counting, a standing lower ceiling and a ceiling alert are left open rather than defaulted (D106).
- [ ] CK140 Deterministic degrade is a named dependency of the send path and of every switch-on (FR045).
- [ ] CK141 A deleted conversation is purged before the next backup run, with an invariant and an overdue alert (D107 binding constraint 2).
- [ ] CK142 The chat-text canary covers every sink, including Postgres csvlog and pod stdout, each with its own known-positive control (D107 binding constraint 3).
- [ ] CK143 Usage rows are kept on delete until it is decided, and carry no chat text (D107).
- [ ] CK144 No staff route, capability, tool or export returns conversation content (D107 item 4).
- [ ] CK145 History stays absent until OG021-03's Feature 012 digest exists or re-anchoring on D107 is approved; the preference mirror stays absent (D107).
- [ ] CK146 The assistant's action list is D108's closed list, with confirm/cancel/dispute/resolve manual and the excluded list never mounted (D108).
- [ ] CK147 The avatar-change and schedule tools are registered unmounted and outside the action digest (D108 items 1, 5, 9).
- [ ] CK148 Action ids reach the assistant plugin by value from `crates/api`; no hand-copied list exists (D108).
- [ ] CK149 Previews carry unchanged fields, the buyer-pay line with applicability, "final" wording and hold reporting, and redact access details outside the holder's view (D108 binding constraints 1–9).
- [ ] CK150 Voice is specified as Feature 028 with its own protocol/API revision; consent, locales and the speech-to-text model are recorded as open (D109, FR087).
- [ ] CK151 Attachments travel by Feature 027 upload id only, resolve only for their uploader and go no later than their chat (D109).
- [ ] CK152 A disabled or compiled-out assistant plugin ships zero bytes to signed-in pages, with a switched-on control (AGENTS §2).
- [ ] CK153 `/dashboard/assistant` has a D64 live-update design or an answered exception request before it ships.
- [ ] CK154 Gateway changes keep `ever_now.moderation` a compile-time target and run a post-deploy production moderation smoke.
- [ ] CK155 A backups-first proof on the shared Postgres cluster precedes the first assistant migration on stage or production.
- [ ] CK156 Self-host boots with no OpenRouter key and the assistant cleanly disabled.
- [ ] CK157 No engineering proposal (P-021-01–P-021-16) is presented as ruled, OG021-01 and OG021-03 are never described as closed, and both D105 greps are re-run with a reason for every remaining match.
