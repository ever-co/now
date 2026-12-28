# Tasks: Embedded Assistant, Conversations and Voice Boundary

Unchecked tasks are work, not claims of completion. `[P]` means the task edits disjoint paths and may run in parallel after its stated dependencies.

## Explicit dependency graph

| Tasks | Depends on | Parallel rule |
|---|---|---|
| T001–T005, T007–T008 | none | `[P]` tasks are file-disjoint contract/config units |
| T006 | T002–T005 | workspace metadata after crate shapes |
| T009 | T002–T006 | Rust/schema equivalence after DTOs |
| T010 | T009 | all named validators/fixture mappings after schemas (done) |
| T011–T025 | T010; T016→T011/T015; T019→T013; T022→T011/T025 | `[P]` only across distinct shell/runtime files |
| T026–T030 | T011–T025 | browser/tool tests are file-disjoint |
| T031 | T010 | additive schema first |
| T032–T040 | T031; T036→T032; T039/T040→T032 | `[P]` repositories are file-disjoint |
| T041–T043 | T032–T040 | HTTP composition after repositories |
| T044–T050 | T031–T043; T050→T049 | tests/seeder are disjoint |
| T051–T055 | T003, T032–T043 | T051 owns upgrade; transport modules are disjoint |
| T056–T060 | T051–T055; T058→T056/T057 | browser/Rust tests are disjoint |
| T061–T075 | T031, T041, dependency digest gate T009 | adapters/tests are disjoint; T066→T061–T065; T075→T066–T070 |
| T076–T083 | T009, T032, T061; T080→T076–T079; T082→T080; T083→T082 | `[P]` only on distinct files |
| T084–T095 | T076–T083; T093→T076/T083; T094→T093; T095→T083/T085/T086 | workflow writer T094 is not parallel with later T157 |
| T096–T105 | T009, T076 | dependency/absence work only; no money implementation |
| T106–T114 | T001, T005, T031; T109/T110→T106/T107; T112/T113→T109/T110 | distinct gateway modules |
| T115–T125 | T106–T114; T118→T115–T117; tests→their implementations | provider lane cannot start until OG021-01 mode is resolved |
| T126–T135 | T041–T050, exact F007/F012 drift gate T009 | lifecycle UI/tests are disjoint |
| T136–T145 | T005, T010, T043; T144→T137; T145→T008/T140 | v1-surface absence tasks; no audio implementation in Feature 021 (Amended (D109); T141 moved to Feature 028) |
| T146–T153 | all implementation tasks; T153→T026/T090/T101/T121/T123/T136/T143 | three-engine and known-bad evidence only |
| T154–T160 | T146–T153; T155→T154; T156→T155; T157/T158→T155; T159→T157/T158; T160→T159 | one exact implementation SHA; no lane-local SHA |

## Phase A — Contract and configuration foundation

- [ ] T001 Add the assistant plugin feature/gate configuration types and startup validation in `crates/plugins/assistant/src/config.rs` (FR073–FR074, FR086–FR088).
- [ ] T002 [P] Add strict conversation/message Rust DTOs in `crates/contracts/assistant/src/conversation.rs` (FR016–FR032).
- [ ] T003 [P] Add strict protocol frame Rust DTOs in `crates/contracts/assistant/src/protocol.rs` (FR023–FR024).
- [ ] T004 [P] Add exact F011-manifest action-preview DTOs and compile-time money-shape absence assertions in `crates/contracts/assistant/src/actions.rs` (FR051–FR070).
- [ ] T005 [P] Add integer-micros provider attempt/reservation DTOs and `ChatProvider` in `crates/contracts/model-gateway/src/lib.rs`, keeping the moderation tracing target the compile-time constant `ever_now.moderation` (FR071–FR080, FR086–FR094). *Moved (D109): the no-bytes `SttProvider` placeholder is Feature 028's speech contract.*
- [ ] T006 Add `crates/contracts/assistant` to workspace/package metadata in `Cargo.toml` and `crates/contracts/assistant/Cargo.toml` (FR097).
- [ ] T007 [P] Add assistant problem codes/status mapping inside the Feature 021 contract crate in `crates/contracts/assistant/src/problems.rs` (FR022–FR032, FR055–FR057).
- [ ] T008 [P] Add approval-gate decision-id/value-digest validator tests in `crates/plugins/assistant/tests/assistant_gates.rs` (FR087–FR096).
- [ ] T009 Generate strict equivalence/drift tests for all seven F021 schemas plus exact F007/F010/F011/F012/F016/F020 pins and F018/F019/F027 unpublished-blocker states in `crates/contracts/assistant/tests/schema_equivalence.rs` (FR060, FR097, DEP021-010-01, DEP021-018-01, DEP021-019-01).
- [x] T010 `specs/021-assistant-conversation-voice/contracts/validate-contracts.cjs`, with `--self-test`, strict-compiles every schema, checks every named positive and negative fixture for its pinned reason, checks FR/SC/T/CK/KB/OG/DEP/P id closure, re-runs both D105 greps, checks filed-ruling citations and checks the OpenAPI references; it is wired as `verify:feature021:contracts` in `package.json` and as two steps in `tools/preflight.sh` (FR097–FR100, SC019).

## Phase B — Server-rendered shell and intent-only runtime

- [ ] T011 *Narrowed (D105).* Implement the signed-in shell landmarks/grid, and the signed-out branch that renders no assistant markup and a 0px track, in `packages/shell/shell/src/Shell.tsx` (FR001, FR003–FR005, FR011).
- [ ] T012 [P] Implement final desktop/tablet/mobile geometry and reduced-motion styles in `packages/shell/shell/src/shell.css` (FR003–FR005, FR013).
- [ ] T013 [P] Implement the initial real textarea/composer markup in `packages/shell/shell/src/AssistantShell.tsx` (FR002, FR009–FR010).
- [ ] T014 [P] Implement the desktop open panel/tablet rail controls in `packages/shell/shell/src/AssistantPanel.tsx` (FR004, FR013).
- [ ] T015 [P] Implement D74 docked mobile bar/full-screen sheet in `packages/shell/shell/src/AssistantMobile.tsx` (FR005–FR006).
- [ ] T016 Implement assistant/checkout sheet mutual exclusion state in `packages/shell/shell/src/sheet-coordinator.ts` (FR006).
- [ ] T017 [P] Implement functional-only preference parsing/writing in `packages/shell/shell/src/preferences.ts` (FR011–FR012). *Amended (D107): the account mirror is unruled (D107 item 5) and stays absent.*
- [ ] T018 [P] Implement the <=1KB prepaint geometry script generator in `packages/shell/shell/src/prepaint.ts` (FR003, FR011–FR012).
- [ ] T019 Implement intent-only dynamic import and textarea state adoption in `apps/web/src/assistant/loader.ts` (FR007, FR009).
- [ ] T020 [P] Implement saver/2g-aware idle prefetch without execution in `apps/web/src/assistant/prefetch.ts` (FR008).
- [ ] T021 [P] Implement safe no-JS docs/search fallback markup in `packages/shell/shell/src/AssistantFallback.tsx` (FR010).
- [ ] T022 *Narrowed (D105).* Add the shell to the actual SolidStart root boundary in `apps/web/src/app.tsx` for signed-in readers only, without route-specific duplication, keeping the signed-out absence built in `dc7edd7` and re-citing its "item (k)" comment as D105 (FR001, FR011).
- [ ] T023 [P] Add fixed-size post-paint session decoration slots in `apps/web/src/shell/session-decoration.ts` (FR011–FR012). *Amended (D107): the next-navigation account preference mirror stays unbuilt while D107 item 5 leaves it unruled.*
- [ ] T024 [P] Add accessible live/status announcement primitives in `packages/shell/shell/src/AssistantStatus.tsx` (FR013, SC020).
- [ ] T025 Add package exports in `packages/shell/shell/src/index.ts` and bundle boundaries in `packages/shell/shell/package.json` (FR015).
- [ ] T026 [P] *Narrowed (D105).* Add first-HTML/no-JS assertions for every route loaded signed in, and no-markup/0px-track assertions for the same routes loaded signed out, in `apps/web/e2e/assistant-shell-ssr.spec.ts`; keep both existing guards (`apps/web/e2e/shell.spec.ts` signed-out list and `apps/web/e2e/flow-dead-ends.spec.ts` W2-ASSIST-09) (FR001–FR002, FR010, SC001).
- [ ] T027 [P] Add pre-hydration typing/selection/IME tests in `apps/web/e2e/assistant-shell-hydration.spec.ts` (FR007–FR009, SC002).
- [ ] T028 [P] Add responsive/sheet/focus/keyboard tests in `apps/web/e2e/assistant-shell-responsive.spec.ts` (FR004–FR006, FR013, SC020).
- [ ] T029 [P] Add saveData/2g and no-preintent-network tests in `apps/web/e2e/assistant-shell-network.spec.ts` (FR007–FR008, SC004).
- [ ] T030 *Narrowed (D105).* Add the route-manifest shell coverage check in `tools/check-assistant-shell-routes.mjs`: signed-in routes carry exactly one assistant landmark, signed-out routes carry none; KB021-01 removes the landmark from a signed-in error route and KB021-13 injects one into a signed-out route, and each must turn the check red (FR001, FR099, KB021-01, KB021-13).

## Phase C — Conversation persistence and scoped HTTP lifecycle

- [x] T031 Add additive assistant tables/indexes/RLS-compatible predicates in a `p_assistant` plugin schema under `crates/plugins/assistant/migrations/` (proposal P-021-04; FR016–FR032, FR075–FR078); none reaches stage or production before T188's backups-first proof. *Done: `crates/plugins/assistant/migrations/20260917180000_assistant_schema.sql`, the plugin registered and dark by default (`EVER_NOW_ASSISTANT_ENABLED=1` and a key of its own switch it on). Its merge hold is released; T188 still gates stage and production.*
- [ ] T032 Implement scope-first conversation repository reads in `crates/plugins/assistant/src/conversations/repository.rs` (FR016–FR019, FR032).
- [ ] T033 [P] Implement atomic sequence allocation and message append in `crates/plugins/assistant/src/conversations/append.rs` (FR020–FR024).
- [ ] T034 [P] Implement client-idempotency body fingerprinting/conflict behavior in `crates/plugins/assistant/src/conversations/idempotency.rs` (FR022, FR024).
- [ ] T035 [P] Implement stable `(updated_at,id)` cursor encoding in `crates/plugins/assistant/src/conversations/cursor.rs` (FR019).
- [ ] T036 Implement new/archive/reopen transitions in `crates/plugins/assistant/src/conversations/lifecycle.rs` (FR025–FR027).
- [ ] T037 *Withdrawn (D105): the hashed current-visit `__Host-ever_now_assistant_guest`/loopback envelope, `x-ever-now-assistant-guest` forwarding and `conversations/guest.rs`. Nothing is built; the id stays so the design is not restored. Its replacement proof is T161.* (FR016–FR018)
- [ ] T038 [P] Implement context builder with strict conversation isolation in `crates/plugins/assistant/src/conversations/context.rs` (FR026, FR032).
- [ ] T039 [P] Implement the strict export lifecycle/redaction-attestation schema in `crates/plugins/assistant/src/conversations/export.rs` (FR028–FR029).
- [ ] T040 Implement immediate tombstone + the deletion workflow OG021-03 approves (Feature 012's, or D107's if proposal P-021-01 is approved) in `crates/plugins/assistant/src/conversations/delete.rs`, with the live-copy purge ahead of the next backup (T173) (FR030–FR031, FR110).
- [ ] T041 Add scoped list/create/get routes with exact F007 forwarded-session admission, refusal of any request without a session before lookup, and private/no-store/Vary headers in `crates/api/src/assistant/conversations.rs` (FR016–FR019, FR032). *Withdrawn (D105): distinct guest carrier ambiguity handling.*
- [ ] T042 Add scoped export/delete/status routes in `crates/api/src/assistant/lifecycle.rs` (FR028–FR031).
- [ ] T043 Wire only non-audio assistant HTTP routes in `crates/api/src/assistant/mod.rs` (FR086, FR089).
- [ ] T044 [P] Test account A/B existence-safe list/get isolation in `crates/plugins/assistant/tests/conversation_isolation.rs` (FR032, SC010).
- [ ] T045 [P] *Withdrawn (D105): the guest current-visit boundary test in `crates/plugins/assistant/tests/guest_scope.rs`; with no guest scope there is nothing to bound. Signed-out refusal is T161; history-search absence stays with T145.* (FR017–FR018, FR095)
- [ ] T046 [P] Test append idempotency and body conflict in `crates/plugins/assistant/tests/message_idempotency.rs` (FR020–FR024).
- [ ] T047 [P] Test export redaction with seeded secrets in `crates/plugins/assistant/tests/export_redaction.rs` (FR028–FR029, SC015).
- [ ] T048 [P] Test immediate invisibility and deletion receipt lifecycle in `crates/plugins/assistant/tests/deletion.rs` (FR030–FR031, SC018).
- [ ] T049 Add 100k message data generator in `crates/db/src/seed/assistant.rs` (FR019, SC011).
- [ ] T050 Add indexed cursor/no-gap/no-duplicate scale test in `crates/plugins/assistant/tests/history_100k.rs` (FR019, SC011).

## Phase D — WebSocket protocol, resume and client store

- [ ] T051 Implement same-origin WS upgrade accepting exactly one canonical F007 `x-ever-now-session`, rejecting a missing session, duplicates, malformed and unknown carriers before lookup in `crates/api/src/assistant/ws.rs` (FR016, FR018, FR023, FR032). *Withdrawn (D105): the F021 `x-ever-now-assistant-guest` alternative.*
- [ ] T052 [P] Implement strict frame decoding/version errors in `crates/plugins/assistant/src/transport/decode.rs` (FR023–FR024).
- [ ] T053 [P] Implement durable replay after authorized sequence in `crates/plugins/assistant/src/transport/resume.rs` (FR023–FR024).
- [ ] T054 [P] Implement bounded delta coalescing/backpressure in `crates/plugins/assistant/src/transport/backpressure.rs` (FR023, FR079).
- [ ] T055 Implement text message/cancel dispatch and preview-status emission while structurally rejecting preview-confirm, money, audio and arbitrary-action frames in `crates/plugins/assistant/src/transport/dispatch.rs` (FR047–FR048, FR054, FR064–FR065, FR089).
- [ ] T056 [P] Implement browser WS client with ack/resume in `apps/web/src/assistant/transport.ts` (FR023–FR024).
- [ ] T057 [P] Implement durable-message/delta state reducer in `apps/web/src/assistant/store.ts` (FR020–FR024).
- [ ] T058 Integrate runtime composer/send/cancel state in `apps/web/src/assistant/AssistantRuntime.tsx` (FR009, FR020–FR024, FR079).
- [ ] T059 [P] Add disconnect/reorder/duplicate protocol tests in `crates/plugins/assistant/tests/ws_resume.rs` (FR023–FR024, SC013).
- [ ] T060 [P] Add browser reconnect/no-duplicate tests in `apps/web/e2e/assistant-reconnect.spec.ts` (FR023–FR024, SC013).

## Phase E — Retrieval, grounding and safe rendering

- [ ] T061 Add source/snapshot/citation persistence in `crates/plugins/assistant/src/retrieval/model.rs` (FR033–FR045).
- [ ] T062 Implement the exact Feature 016 live projection adapter and a typed `DEP021-018-01` fail-closed branch with no Feature 018-backed answer until its contract is published in `crates/plugins/assistant/src/retrieval/marketplace.rs` (FR033, DEP021-018-01).
- [ ] T063 [P] Implement Feature 010 fee/quote adapter without local arithmetic in `crates/plugins/assistant/src/retrieval/money.rs` (FR034).
- [ ] T064 [P] Implement Feature 012 legal registry adapter in `crates/plugins/assistant/src/retrieval/legal.rs` (FR035–FR036).
- [ ] T065 [P] Implement repository product-doc publisher/version digest in `tools/publish-assistant-sources.mjs` (FR035–FR036, FR044).
- [ ] T066 Implement immutable answer snapshot/citation selection in `crates/plugins/assistant/src/retrieval/snapshot.rs` (FR036–FR039, FR044).
- [ ] T067 [P] Implement typed untrusted-content blocks and length caps in `crates/plugins/assistant/src/safety/content.rs` (FR040–FR041).
- [ ] T068 [P] Implement bidi/invisible normalization + original-byte digest in `crates/plugins/assistant/src/safety/normalize.rs` (FR041).
- [ ] T069 [P] Implement safe markdown subset renderer in `apps/web/src/assistant/render-safe.ts` (FR042–FR043).
- [ ] T070 Implement deterministic search/canned source fallback in `crates/plugins/assistant/src/retrieval/fallback.rs` (FR039, FR045).
- [ ] T071 [P] Render paragraph citation markers/as-of/inference labels in `apps/web/src/assistant/CitedMessage.tsx` (FR037–FR039).
- [ ] T072 [P] Add source revocation/invalidation tests in `crates/plugins/assistant/tests/retrieval_revocation.rs` (FR036, FR039, FR044).
- [ ] T073 [P] Add fee/profile/legal projection parity tests, including Feature 018 unpublished-state refusal, in `crates/plugins/assistant/tests/retrieval_parity.rs` (FR033–FR035, SC005, DEP021-018-01).
- [ ] T074 [P] Add safe-render outbound URL/HTML tests in `apps/web/src/assistant/render-safe.test.ts` (FR042–FR043).
- [ ] T075 Add unsupported/conflicting-source corpus test in `crates/plugins/assistant/tests/grounding_corpus.rs` (FR037–FR039, SC005).

## Phase F — Registry tools, safety and non-money previews

- [ ] T076 Implement Feature 020 registry loader plus exact committed-HEAD digest/applicability pinning in `crates/plugins/assistant/src/tools/registry.rs` (FR046, FR060, FR097).
- [ ] T077 Implement per-request tool set from the frozen current Feature 007 principal and Feature 011 delegation/authority context in `crates/plugins/assistant/src/tools/allowlist.rs` (FR046, FR048–FR050). *Withdrawn (D105): the guest-envelope read/navigation tool set.*
- [ ] T078 [P] Encode permanent console-only and money-action denial policy (FR050, FR061). *Amended (D108): the policy is read from the ids `crates/api` passes into the assistant plugin at composition (T178), so `crates/plugins/assistant/src/tools/deny.rs` holds no hand-copied list.*
- [ ] T079 [P] Validate model proposals against exact registry JSON Schema in `crates/plugins/assistant/src/tools/validate.rs` (FR047–FR048).
- [ ] T080 Implement non-authoritative preview construction from exact F011 `action_id`, integer `contract_version`, `manifest_digest`, `side_effect_class=non_money_write`, input/target/policy digests and target generation in `crates/plugins/assistant/src/previews/build.rs` (FR051–FR053).
- [ ] T081 [P] Implement field impact/reversibility projection in `crates/plugins/assistant/src/previews/impact.rs` (FR052–FR053).
- [ ] T082 Implement single-use scoped preview storage in `crates/plugins/assistant/src/previews/repository.rs` (FR054–FR056).
- [ ] T083 Implement empty-form same-origin web confirmation that rebuilds F007/F011 frozen authority, calls only the F011 dispatcher with `invocation_surface=web`, and returns exact ActionRun/ActionProblem/F012 challenge in `crates/plugins/assistant/src/previews/confirm.rs` (FR054–FR058).
- [ ] T084 [P] Implement redacted visible tool-trace projection in `crates/plugins/assistant/src/tools/trace.rs` (FR058–FR059).
- [ ] T085 [P] Render exact tool/preview/confirmation controls in `apps/web/src/assistant/ToolTrace.tsx` (FR054, FR059).
- [ ] T086 [P] Render deterministic preview diff/impact/expiry in `apps/web/src/assistant/ActionPreview.tsx` (FR052–FR054).
- [ ] T087 Implement the exact Origin/CSRF/content-type admitted empty-form confirmation control with no activation token/body authority in `apps/web/src/assistant/confirm-preview.ts` (FR054–FR056).
- [ ] T088 Add adapters for FR114's eligible actions in `crates/plugins/assistant/src/tools/non_money.rs` (FR046–FR060, FR096, FR114). *Amended (D108): the schedule and avatar tools are registered unmounted (T179).*
- [ ] T089 [P] Add preview determinism golden tests in `crates/plugins/assistant/tests/preview_determinism.rs` (FR051–FR053, SC007).
- [ ] T090 [P] Add stale/expired/replayed/cross-scope preview tests in `crates/plugins/assistant/tests/preview_confirm.rs` (FR054–FR057, SC007).
- [ ] T091 [P] Add poisoned-content/tool-confusion corpus in `crates/plugins/assistant/tests/injection_corpus.rs` (FR040, FR046–FR050, SC006).
- [ ] T092 [P] Add visible/export trace secret canaries in `crates/plugins/assistant/tests/trace_redaction.rs` (FR059, SC015).
- [ ] T093 Implement F020 registry + F011 manifest/ActionRun/ActionProblem + F012 challenge drift checker in `tools/check-assistant-action-parity.mjs` (FR046, FR052, FR054, FR060, SC009).
- [ ] T094 Add parity checker/known-bad mutations to `.github/workflows/contracts.yml` without removing existing jobs (FR099, KB021-03).
- [ ] T095 Add browser non-money preview/confirm/stale tests in `apps/web/e2e/assistant-actions.spec.ts` (FR051–FR058, SC007).

## Phase G — Money reciprocal blocker and hard guardrail

- [ ] T096 Add the `DEP021-010-01` exact pinned F010 `PaymentOperation` reciprocal-port absence probe in `tools/check-assistant-money-port.mjs` (FR062–FR063, FR069).
- [ ] T097 Add compile-time absence assertions for F021 money intent/operation/outcome/application/continuation/receipt/lifecycle types in `crates/contracts/assistant/tests/money_shape_absence.rs` (FR063, FR069).
- [ ] T098 [P] Render ordinary manual canvas navigation only, without handoff id/status or money copy, in `apps/web/src/assistant/ManualMoneyNavigation.tsx` (FR064–FR068).
- [ ] T099 Add route/protocol manifest assertions that no money-handoff success resource/frame or confirmation operation exists in `tools/check-assistant-money-routes.mjs` (FR064–FR067).
- [ ] T100 [P] Add compile-time/action-registry assertion that rank claim, bid, buy-now, refund and withdrawal are unmounted in `crates/plugins/assistant/tests/money_denylist.rs` (FR061, FR065, FR070).
- [ ] T101 [P] Add chat/WS/retry money red-team tests proving zero local intent and zero effect in `crates/plugins/assistant/tests/money_guard.rs` (FR061–FR070, SC008). *Withdrawn (D105): the guest-carrier case.*
- [ ] T102 [P] Add three-engine browser tests proving assistant money requests expose manual navigation only and no payment activation in `apps/web/e2e/assistant-money-guard.spec.ts` (FR064–FR068, SC008).
- [ ] T103 [P] Add internal missing-port tests proving typed dependency failure before provider/domain/ledger calls in `crates/plugins/assistant/tests/money_dependency.rs` (FR062, FR067).
- [ ] T104 Ensure generated replay/docs mark every money action absent/non-replayable in `apps/web/src/assistant/replay-example.ts` (FR068, FR070).
- [ ] T105 Add a drift fixture that may turn green only when owning F010 PaymentOperation + F011 ActionRun reciprocal schemas are both published in `crates/plugins/assistant/tests/fixtures/feature010-money-port.json` (FR062–FR063, FR069).

## Phase H — Model gateway, budgets, cancellation and provider adapter

- [ ] T106 Implement routing/privacy policy validation in `crates/contracts/model-gateway/src/policy.rs`: exact pinned ids only, no `~…-latest` alias, Luna as the sole fallback, hosts and provider order as required-but-unset owner inputs that keep dispatch disabled (FR073–FR074, FR101). *Amended (D104): the two-tier classification half stays unbuilt, because no two-tier routing is approved.*
- [ ] T107 [P] Implement typed provider request/stream/usage events in `crates/contracts/model-gateway/src/chat.rs` (FR071, FR075, FR079–FR080).
- [ ] T108 *Moved (D109): the no-input-bytes `SttProvider` placeholder in `crates/contracts/model-gateway/src/stt.rs` belongs to Feature 028; Feature 021 defines no speech-to-text artifact.* (FR086–FR094)
- [ ] T109 Implement attempt-group persistence with provider attempt id, dispatch phase and integer cost micros/currency/scale in `crates/plugins/assistant/src/gateway/attempts.rs` (FR075).
- [ ] T110 Implement currency-specific integer-micros reservation/close and durable generation leases in `crates/plugins/assistant/src/gateway/budget.rs`, reserving against the account bucket and the site-wide USD bucket together (FR076–FR078, FR106).
- [ ] T111 [P] Implement scoped circuit breaker in `crates/plugins/assistant/src/gateway/breaker.rs` (FR081).
- [ ] T112 [P] Implement cancellation and lease-based late-usage reconciliation across all crash phases in `crates/plugins/assistant/src/gateway/cancel.rs` (FR077–FR079).
- [ ] T113 Implement ambiguity classification/receipt-before-retry policy in `crates/plugins/assistant/src/gateway/retry.rs` (FR080).
- [ ] T114 Implement metadata-only own-DB telemetry in `crates/plugins/assistant/src/gateway/telemetry.rs`: usage data (model, tokens, cost) and never chat text (FR075, FR082–FR083, FR112).
- [ ] T115 Implement OpenRouter server-side chat adapter in `crates/plugins/model-openrouter/src/chat.rs`, requesting `deepseek/deepseek-v4.1-flash` or `openai/gpt-5.6-luna` exactly and recording the served host and quantisation (FR071–FR075, FR101).
- [ ] T116 [P] Implement OpenRouter provider/model metadata parsing in `crates/plugins/model-openrouter/src/metadata.rs` (FR075).
- [ ] T117 [P] Implement OpenRouter cancel/timeout/error classification in `crates/plugins/model-openrouter/src/errors.rs` (FR079–FR080).
- [ ] T118 Wire provider adapter through plugin manifest/config without browser secret exposure in `crates/plugins/model-openrouter/src/lib.rs` (FR071–FR074).
- [ ] T119 [P] Add provider key/browser/export/log canaries in `crates/plugins/model-openrouter/tests/secret_boundary.rs` (FR072, FR083, SC015).
- [ ] T120 [P] Add ordered fallback/privacy policy tests using a fake provider in `crates/plugins/assistant/tests/provider_routing.rs`: Luna answers only after a pre-response V4.1 Flash failure with no possible tool effect, including no zero-retention V4.1 Flash endpoint answering, and never for a used-up day; the turn gets deterministic search when Luna has no zero-retention endpoint either or FR080 does not allow the fallback; an empty completion is a failed attempt (FR073–FR075, FR080, FR101).
- [ ] T121 [P] Add integer-micros cap race and floating/non-USD rejection tests, including the site-wide bucket, in `crates/plugins/assistant/tests/budget_race.rs` (FR076–FR078, FR106, SC012). *Amended (D106): only USD is approved, so the multi-currency case is a rejection case.*
- [ ] T122 [P] Add kill/restart at reserve/send-started/provider-accepted/streaming/terminal/reconcile plus lease-steal and late-billing tests in `crates/plugins/assistant/tests/cancellation.rs` (FR077–FR079, SC012–SC013).
- [ ] T123 [P] Add timeout-after-tool receipt reconciliation tests in `crates/plugins/assistant/tests/ambiguous_tool.rs` (FR057, FR080, SC013).
- [ ] T124 [P] Add breaker, outage, used-up-day and no-zero-retention-endpoint (neither V4.1 Flash nor an allowed Luna fallback) deterministic-fallback tests with zero provider calls in `crates/plugins/assistant/tests/degrade.rs` (FR045, FR081, SC014).
- [ ] T125 Add metered-panel-only abuse policy (any per-account message limit is an FR084 abuse limit, not a D106 figure) and content-access regression test in `crates/plugins/assistant/src/gateway/abuse.rs` and `crates/plugins/assistant/tests/crawler_access.rs`; add protected OpenRouter evidence mode that is real/fail-on-skip only when OG021-01 is approved and otherwise proves zero dispatch (FR084–FR085, FR097).

## Phase I — Authenticated history UI, export and deletion

- [ ] T126 Implement stable cursor history client in `apps/web/src/assistant/history-api.ts` (FR019, FR027). *Blocked (D107): no history surface ships before OG021-03's artifact exists (FR031); T126–T134 wait on it.*
- [ ] T127 [P] Implement history list/reopen/new controls in `apps/web/src/assistant/History.tsx` (FR019, FR025–FR027).
- [ ] T128 [P] Implement export UI with redaction/format disclosure in `apps/web/src/assistant/ExportConversation.tsx` (FR028–FR029).
- [ ] T129 [P] Implement delete/status UI that renders the owning Feature 012 legal challenge when deletion is gated; do not invent reauthentication behavior absent from Feature 007/011 in `apps/web/src/assistant/DeleteConversation.tsx` (FR030–FR031).
- [ ] T130 Add an exact Feature 007 canonical-session, forwarded-admission and raw-cookie ambiguity reciprocity fixture in `crates/plugins/assistant/tests/fixtures/feature007-session.json` (FR016–FR018). *Withdrawn (D105): the distinct F021 guest-envelope half.*
- [ ] T131 Add exact Feature 012 applicability, receipt, retention and deletion-policy reciprocity fixture in `crates/plugins/assistant/tests/fixtures/feature012-policy.json` (FR028–FR031); if proposal P-021-01 is approved, the fixture pins D107's path and SHA-256 instead of a Feature 012 digest.
- [ ] T132 [P] Add cross-device history browser tests in `apps/web/e2e/assistant-history.spec.ts` (FR019, FR027, SC010).
- [ ] T133 [P] Add account A/B list/get/stream/export/delete browser matrix in `apps/web/e2e/assistant-isolation.spec.ts` (FR032, SC010).
- [ ] T134 [P] Add export/delete browser lifecycle tests in `apps/web/e2e/assistant-lifecycle.spec.ts` (FR028–FR031, SC018).
- [ ] T135 *Withdrawn (D105): the absent guest-history/search/merge assertions in `apps/web/e2e/assistant-guest-gates.spec.ts`; a gate test for a dropped design is what invites a later reader to open it. Signed-out absence is T026/T161.* (FR018, FR095)

## Phase J — Voice boundary, disabled launch lane

- [ ] T136 Add voice-disabled production route-manifest assertion for Feature 021's v1 routes in `crates/api/tests/assistant_voice_disabled.rs` (FR086, FR089, SC016). *Amended (D109): the absence now scopes Feature 021's v1 surface; voice is Feature 028 and lives only in its declared modules.*
- [ ] T137 [P] Add dependency/import probe proving no audio request parser, multipart admission, upload persistence, browser capture or STT adapter registration exists outside Feature 028's declared modules in `tools/check-no-launch-audio.mjs` (FR086, FR089). *Amended (D109): the absence now scopes Feature 021's v1 surface; voice is Feature 028 and lives only in its declared modules.*
- [ ] T138 [P] Add browser assertion that Feature 021 renders no mic/TTS control by default in `apps/web/e2e/assistant-voice-disabled.spec.ts` (FR086, FR094, SC016). *Amended (D109): the absence now scopes Feature 021's v1 surface; voice is Feature 028 and lives only in its declared modules.*
- [ ] T139 [P] Add a build-graph/route-manifest test proving the assistant plugin registers no STT provider implementation or dispatch target in `crates/plugins/assistant/tests/voice_disabled.rs` (FR086–FR089, SC016). *Amended (D109): the absence now scopes Feature 021's v1 surface; voice is Feature 028 and lives only in its declared modules.*
- [ ] T140 Add compile/startup assertions that Feature 021 has no voice implementation or config key and that OG021-05's applicable decision is D109 with consent and locales open, in `crates/plugins/assistant/tests/assistant_voice_gate.rs` (FR087–FR088).
- [ ] T141 *Moved (D109): the compile-only ABI test for the `SttProvider` placeholder goes with the placeholder to Feature 028.* (FR089–FR090)
- [ ] T142 [P] Add bundle/import graph assertion proving no mic, media-recorder, audio upload or transcript-draft client module ships in Feature 021's bundles in `apps/web/e2e/assistant-voice-bundle-absence.spec.ts` (FR091–FR092). *Amended (D109): the absence now scopes Feature 021's v1 surface; voice is Feature 028 and lives only in its declared modules.*
- [ ] T143 [P] Add the controlled mutation that introduces an audio parser, mic import, STT registration or transcript draft outside Feature 028's declared modules and requires the absence gate to fail in `tools/known-bad/feature021.mjs` (FR091–FR093, SC017, KB021-09). *Amended (D109): the absence now scopes Feature 021's v1 surface; voice is Feature 028 and lives only in its declared modules.*
- [ ] T144 Add lint that rejects every audio route, parser, upload, mic and STT implementation outside Feature 028's declared modules in `tools/check-no-launch-audio.mjs` (FR086–FR094, KB021-09). *Amended (D109): the absence now scopes Feature 021's v1 surface; voice is Feature 028 and lives only in its declared modules.*
- [ ] T145 Record TTS, history-search and escalation gate absence with exact decisions/digests in `tools/check-assistant-later-gates.mjs` (FR094–FR096). *Withdrawn (D105): guest-history, which is dropped rather than gated.*

## Phase K — Performance, accessibility, security and release evidence

- [ ] T146 Extend `apps/web/playwright.config.ts` with real Chromium, Firefox and WebKit projects and add WCAG 2.2 AA axe route-manifest journeys in `apps/web/e2e/assistant-a11y.spec.ts` (FR013, FR097, SC020).
- [ ] T147 [P] Add keyboard/focus-obscuring/status announcement manual assertions in `apps/web/e2e/assistant-keyboard.spec.ts` (FR013, SC020).
- [ ] T148 [P] Extend scale seeder to hottest board/profile plus 100k messages in `tools/seed-scale.mjs` (FR098, SC003, SC011).
- [ ] T149 Measure critical/lazy chunk byte budgets and prove no voice/audio chunk exists in Feature 021's graph in `tools/measure-assistant-bundles.mjs` (FR015, FR086, SC003–SC004).
- [ ] T150 Measure CLS/LCP element and saver-prefetch field probes in `tools/measure-assistant-shell.mjs` (FR003, FR008, FR014, SC003–SC004).
- [ ] T151 [P] Capture 100k history query plans and bounded scan assertions in `tools/measure-assistant-history.mjs` (FR019, SC011).
- [ ] T152 [P] Run injection/tool-confusion/URL exfiltration corpus from `crates/plugins/assistant/tests/fixtures/assistant-injection.jsonl` (FR040–FR050, SC006).
- [ ] T153 Add all eighteen known-bad controlled mutations (KB021-01–KB021-18), including dependency-digest drift and lane-local SHA drift, in `tools/known-bad/feature021.mjs` (FR099, SC019).
- [ ] T154 Add one-exact-implementation-SHA evidence collector with exact dependency/decision/applicability/digest records in `tools/release/collect-feature021-evidence.mjs` (FR097–FR100).
- [ ] T155 Add strict evidence validator that rejects lane-local SHA, missing browser engines, conditional-provider false passes, missing decisions/blockers and undersized corpora in `tools/release/validate-feature021-evidence.mjs` (FR097–FR100, SC019).
- [ ] T156 [P] Add evidence-schema valid/invalid fixture tests in `tools/release/validate-feature021-evidence.test.mjs` (FR099, SC019).
- [ ] T157 Add additive CI `assistant-contracts` lane running strict AJV pairs, zero-warning Redocly, Biome and exact drift probes in `.github/workflows/contracts.yml` (FR098–FR100).
- [ ] T158 Add additive CI `assistant-security-scale` lane running three-engine browser, 100k, restart/fault, security and conditionally protected real OpenRouter evidence in `.github/workflows/performance.yml` (FR098–FR100).
- [ ] T159 Record exact commands/SHA/query plans/browser artifacts/gate states in `docs/measurements/assistant/latest.json` only from collector output (FR097–FR100).
- [ ] T160 Update the roadmap status only through the validated evidence importer in `tools/release/apply-feature021-status.mjs` (FR100).

## Phase L — Ruling reconciliation tasks

Tasks T161 onward come from the rulings filed as D104–D109. None is started, and none may merge a migration or a model call before this package is approved.

Releasing T031's merge hold lets its schema merge, dark by default; it approves no model call, and T161 onward are still not started.

- [ ] T161 Refuse every signed-out request to every assistant HTTP route and the WebSocket upgrade before lookup, body parsing or model call, and prove zero model calls and zero existence disclosure in `crates/api/tests/assistant_signed_out.rs`; add `tools/check-no-assistant-guest.mjs`, which fails if any guest carrier, guest module or guest bucket name reappears in `crates/`, `apps/` or this package outside a D105 withdrawal line. Any deployed absence probe — an assistant route or the WebSocket upgrade answering 404 on production while the assistant is off — is paired with a probe of the same path through the same ingress on dev answering 401 or 101, so a missing route cannot pass for a refused one (FR018, FR032, SC010, D105 items 1 and 3).
- [ ] T162 Add a signed-out error route to the signed-out list in `apps/web/e2e/shell.spec.ts`, keep W2-ASSIST-09 in `apps/web/e2e/flow-dead-ends.spec.ts`, re-cite both files' "item (k)" comments as D105, and add the KB021-13 mirror: a mutation that injects the assistant landmark into one signed-out route must turn `tools/check-assistant-shell-routes.mjs` and the e2e guard red (FR001, SC001, KB021-13, D105 binding constraints 2 and 3).
- [ ] T163 Pin both model ids and record what served in `crates/plugins/model-openrouter/src/lib.rs`, with tests in `crates/plugins/model-openrouter/tests/assistant_routing.rs`: exact ids, served model/host/quantisation from the response, per-model `max_tokens` headroom for reasoning, empty completion as failure; and check what `verify_retention` returns for V4.1 Flash at its 8-token cap before anything relies on it (FR101, FR075, D104 binding constraints 1–2, D107 binding constraint 1).
- [ ] T164 Prove assistant traffic cannot starve the moderation screen before any switch-on (FR103, SC025, D104 binding constraint 4). The mechanism is open. A dedicated assistant key (proposal P-021-16, which an operator creates) separates OpenRouter's per-key limit only. The proof is a protected, re-runnable live check in `crates/api/tests/live_openrouter_assistant.rs` (`#[ignore]`, run by command, never in CI) against the real zero-retention upstream. For the assistant's Luna route and the moderation route it records which upstream served each and whether both draw on the same upstream pool, and it fails while they do, whatever keys sent them. It never drives a rate-limit storm at a pool that production moderation shares. A fake-provider test in `crates/api/tests/assistant_moderation_separation.rs` may also prove the two gateways share no client-side limiter, breaker or retry state, with a planted shared limiter as its control. It is named as proving only that, because a fake cannot reproduce a shared upstream pool. If no mechanism separates the upstream pool, the result goes back for a decision.
- [ ] T165 Add a protected, re-runnable live call proving a tool-carrying turn never lands on an endpoint without tool support (for example SiliconFlow), without reintroducing `require_parameters`, in `crates/api/tests/live_openrouter_assistant.rs` (`#[ignore]`, run by command, never in CI) (FR102, SC025, D104 binding constraint 5).
- [ ] T166 Tie the routing's reachable hosts to the sub-processor disclosure: a check that fails switch-on while the disclosure lists fewer hosts than the zero-retention filter can reach, with the Privacy Policy §6.2 placeholder left unfilled until hosts are decided (FR104, D104 binding constraint 6).
- [ ] T167 Make the live provider check re-runnable for both models: a command in `crates/api/tests/live_openrouter_assistant.rs` that calls `deepseek/deepseek-v4.1-flash` and `openai/gpt-5.6-luna` through `data_collection = deny` and `zdr = true`, records served hosts, and asserts no price; figures not in a filed ruling are cited from the OpenRouter assistant and speech-to-text measurement as to be measured. After OG021-01 approval it becomes the protected live provider lane (FR105, SC025, D104 binding constraint 7, D107 binding constraint 1).
- [ ] T168 Add budget config validation in `crates/plugins/assistant/src/budget/config.rs` with tests in `crates/plugins/assistant/tests/budget_config.rs`: reject a site-wide USD ceiling above 50,000,000 micros, a missing, unlimited or above-ceiling account bucket and any non-USD bucket; emit a new budget config digest on every change (FR106, D106 binding constraints 3–4).
- [ ] T169 Exhaust the assistant's site-wide bucket, then run a real moderation screen and show it reserves nothing from, reads nothing of and is not stopped by the assistant bucket, in `crates/api/tests/assistant_bucket_moderation.rs`; KB021-14 (moderation reserving against the assistant bucket) must turn it red (FR107, SC021, KB021-14, D106 binding constraint 1).
- [ ] T170 Reconcile actual micros per UTC day in `crates/plugins/assistant/tests/budget_day_reconcile.rs`: estimates priced at the most expensive reachable zero-retention host with the full output allowance as output, late usage counted against the reservation's day, and the day total never above 50,000,000 across concurrency and restart. No live test asserts that a price equals a pinned figure (FR108, SC022, D106 binding constraint 2, D104 binding constraint 3).
- [ ] T171 Keep the three D106 open questions unbuilt — speech-to-text counting, a standing ceiling below $50 per environment, and an alert on reaching the ceiling — and record them in the open questions instead of defaults (FR109).
- [ ] T172 Make the deterministic degrade a named dependency: the send path and every environment switch-on refuse to enable model dispatch unless `crates/plugins/assistant/tests/degrade.rs` (T124) has passed for a used-up day, an open breaker and no zero-retention endpoint for either model, with zero provider calls (FR045, SC014, US2 acceptance 5).
- [ ] T173 Add the purge-deadline invariant and alert in `crates/plugins/assistant/src/deletion/purge.rs` with tests in `crates/plugins/assistant/tests/purge_deadline.rs`: a conversation hidden before a backup run is purged before that run, reading the 01:00 logical-dump and 02:00 base-backup schedules from the deployment configuration rather than copying them, and an overdue purge raises an alert under a known target; KB021-16 (purge skipped) must turn it red (FR110, SC024, KB021-16, D107 binding constraint 2).
- [ ] T174 Add the content-boundary canary with per-sink positive controls in `crates/api/tests/assistant_content_canary.rs`: send a canary through a real chat, find it in the conversation store, then search tracing, Postgres csvlog, pod stdout, `ever_now_outbox`, `ever_now_job`, `mail_outbox`, `p_moderation`, `p_notify` and the own-DB analytics copy once it exists — each search first finding a known-positive marker written by a non-chat path; KB021-15 (canary written to one sink) must turn it red (FR111, SC023, KB021-15, D107 binding constraint 3).
- [ ] T175 Keep usage rows on delete: `crates/plugins/assistant/tests/deletion.rs` proves a delete removes conversation content and keeps `model_attempt` usage rows, which carry no text, until it is decided (FR112).
- [ ] T176 Prove no staff surface reads chats: `tools/check-assistant-staff-boundary.mjs` fails if any staff route, capability, tool or export reaches conversation content, with a planted control that turns it red (FR113, D107 item 4).
- [ ] T177 Treat Postgres bind-parameter logging on the shared Postgres cluster as approval-gated: no chat text is sent to a model on an environment backed by that cluster until a change is approved that sets `log_parameter_max_length = 0` and `log_parameter_max_length_on_error = 0` for the `ever_now_*` databases only and the change is made (backups proven first, the cluster's other databases confirmed unchanged). There is no probe-only alternative, because an empty csvlog search passes by absence. After the change, prove it in `crates/api/tests/assistant_content_canary.rs` (T174): force an assistant statement past the 2-second threshold with a known marker as a bind parameter, find its duration entry in csvlog (positive control), and find no marker. The same forced statement run before the change must find the marker, which proves the search can see it (FR111, D107 binding constraint 3). The same change sets `log_error_verbosity = terse` for those databases, because a constraint refusal logs the refused row in DETAIL whatever the bind-parameter settings are. The canary also forces a constraint refusal (a person's message over the 20,000-character bound, carrying the marker, sent past the Rust check). Its ERROR entry is found and the marker is not. Run before the change, it finds the marker.
- [ ] T178 Pass action ids and risk classes from `crates/api` into the assistant plugin by value at composition, and make `tools/check-assistant-action-parity.mjs` fail on a hand-copied allow or deny list inside `crates/plugins/assistant`, with a planted copy as its control (FR116, D108 item 9).
- [ ] T179 Register the avatar-change and schedule tools unmounted, keep them out of the OG021-07 action/risk digest, and add KB021-17 (either tool mounted or digested) that must turn the digest gate red (FR115, KB021-17, D108 items 1, 5 and 9).
- [ ] T180 Add preview golden tests for every FR114-eligible action in `crates/api/tests/assistant_previews.rs`: whole-record carry (a lost verified link mark visible), risk judged by changed fields, the buyer-pay line from the canonical fee quote with applicability (next auction; open auction only while it has no bids), no `kind` and no first profile save, access details redacted in trace/export/replay, "final" on relay and review previews, and a D85 hold reported after Confirm (FR117, SC026, D108 binding constraints 1–8).
- [ ] T181 Keep link verification registered but unmounted while `ConnectConfig::can_complete` is false, and prove Confirm only starts the provider flow and never writes a verified mark (FR117, D108 binding constraint 9, proposal P-021-14).
- [ ] T182 Carry chat attachments by Feature 027 upload id only: `message.send` accepts at most the proposed 4 `attachment_ids` (proposal P-021-15), refuses inline bytes, base64 bodies and data URLs before buffering, and resolves an id only for the uploading account, in `crates/api/tests/assistant_attachments.rs`; nothing mounts before Feature 027 publishes its contract (FR089, FR119, SC027, DEP021-027-01).
- [ ] T183 Delete a chat's attachments no later than the chat, and leave any sooner purge to Feature 027's proposal (FR120, SC027).
- [ ] T184 Keep any attachment-to-model path unbuilt until a design is approved, and prove a change prepared from an attachment still needs a preview and a Confirm (FR121).
- [ ] T185 Add `apps/web/e2e/assistant-disabled-zero-bytes.spec.ts`: with the assistant plugin switched off, and with it compiled out, a signed-in `/dashboard` ships no assistant loader, history link or assistant bytes and `/dashboard/assistant` answers 404; the switched-on control ships the loader and answers 200; KB021-18 must turn it red (FR122, SC028, KB021-18).
- [ ] T186 Write the D64 live-update design for `/dashboard/assistant` — deleted or renamed conversations patch on every open device, with an honest "as of" when the stream is down — or, if a live update is not worth it, an explicit, approved exception; the page does not ship before one of the two exists (FR123).
- [ ] T187 Keep the moderation tracing target the compile-time constant `ever_now.moderation` through every model-gateway change (a test fails if a moderation event is logged under any other target), and add a post-deploy production moderation smoke to every gateway change's deploy watch: a screen returns a verdict and a forced failure logs under `ever_now.moderation` (FR124).
- [ ] T188 Before the first `p_assistant` migration reaches stage or production, record a backups-first proof on the shared Postgres cluster — the nightly ScheduledBackup not suspended, newest Backup `completed` with a `backupId`, `pg_stat_archiver` `last_archived_time` newer than `last_failed_time` — in the deploy PR, and name the restore point relied on (FR125).
- [ ] T189 Prove `docker compose up` with no OpenRouter key boots, the assistant is cleanly disabled, and deterministic search and navigation work (FR126).

## Ordering summary

T001–T010 precede implementation. Shell (T011–T030), retrieval safety (T061–T075) and v1-surface voice absence (T136–T145, Amended (D109)) can proceed independently. Conversation DB/HTTP precedes WS/client. Feature 007/012 reciprocity precedes authenticated history; Feature 011/020 reciprocity precedes writes; Feature 010 precedes money handoff. No model dispatch ships before budget/privacy policy and deterministic fallback. Release tasks T146–T160 run only against one exact implementation SHA.

## Approval-gate task closure

| Gate | Task evidence | Fail-closed launch state |
|---|---|---|
| OG021-01 | T008, T106–T125, T163–T167, T154–T159 | models and fallback are D104's; hosts and provider order are open, so real provider dispatch is absent and the lane proves zero dispatch; approval (D104 plus a hosts/order ruling) makes the protected OpenRouter lane mandatory, fail-on-skip and two-model |
| OG021-02 | T008, T110, T121–T122, T168–T172, T154–T159 | ruled by D106; no metered dispatch until its budget config digest exists and OG021-01 is approved |
| OG021-03 | T008, T017, T023, T036, T039–T048, T106, T114, T173–T177, T154–T159 | ruled by D107 for conversations; ephemeral/no-history posture until the Feature 012 policy digest exists or proposal P-021-01 is approved |
| OG021-04 | *Withdrawn (D105)* — T037, T045 and T135 are withdrawn; T161 proves signed-out refusal and T154–T159 record the gate as `withdrawn` with D105's path/SHA-256 | no guest design exists to gate |
| OG021-05 | T008, T136–T140, T142–T145, T153–T159 | partly answered by D109 (consent and locales open); Feature 021's v1 surface has no audio parser/mic/STT runtime; voice is Feature 028 (T108 and T141 moved there) |
| OG021-06 | T008, T138, T145, T154–T159 | no TTS control/provider exists |
| OG021-07 | T008, T076–T095, T178–T181, T154–T159 | answered by D108 except the avatar and schedule risk classes; no action mounts before package approval, the action/risk digest and an action layer exist |
| OG021-08 | T008, T145, T154–T159 | no assistant escalation target mounts |
| OG021-09 | T008, T106, T114, T154–T159 | metadata-only own-DB telemetry until content-sampling policy is approved |
