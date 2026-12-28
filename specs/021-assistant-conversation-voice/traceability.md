# Traceability: Feature 021

## Requirement-to-delivery map

| Requirements | Delivery paths | Primary evidence |
|---|---|---|
| FR001–FR015 | `packages/shell/shell/**`, `apps/web/src/assistant/**`, `apps/web/e2e/assistant-shell.spec.ts`, `apps/web/e2e/shell.spec.ts` | route manifest signed in and signed out (D105), no-JS, IME, CLS/LCP, axe, bundle report |
| FR016–FR032 | `crates/plugins/assistant/src/conversations/**`, migration, HTTP/WS handlers | isolation matrix, reconnect/replay, 100k cursor plan, export/delete |
| FR033–FR045 | `crates/plugins/assistant/src/retrieval/**`, source publisher, safe renderer | citation corpus, revocation, unsupported answer, deterministic fallback |
| FR046–FR060 | registry consumer, `tools/check-assistant-action-parity.mjs`, preview service | parity digest, injection corpus, preview replay/stale tests |
| FR061–FR070 | reciprocal-port absence probes, compile/route guards and manual navigation only | money red-team matrix proves zero local intent/state/effect while `DEP021-010-01` is open |
| FR071–FR085 | model-gateway contract, OpenRouter adapter, budget/attempt persistence | cap race, provider fallback/cancel/ambiguity, secret scan, breaker |
| FR106–FR109 | `crates/plugins/assistant/src/budget/**`, budget tests, moderation separation test | config validation, moderation-still-runs, UTC-day reconciliation, open questions unbuilt |
| FR119–FR121 | `crates/api/src/assistant/**` attachment references, Feature 027 upload ids | id-only frames, owner-only resolution, deletion with the chat |
| FR114–FR118 | `crates/api/src/actions/**` (proposal P-021-09), `crates/plugins/assistant/src/tools/**`, parity check | closed D108 list, unmounted avatar/schedule, ids by value, preview golden tests |
| FR110–FR113 | `crates/plugins/assistant/src/deletion/**`, canary and staff-boundary checks | purge-before-backup alert, per-sink canary, usage rows kept, no staff read path |
| FR101–FR105 | `crates/plugins/model-openrouter/**`, `crates/api/tests/live_openrouter_assistant.rs`, disclosure check | pinned-id/served-host attempts, protected two-model live check, tool-support live call, moderation separation, disclosure-covers-hosts |
| FR086–FR096 | v1-surface absence probes (Amended (D109): the placeholder moved to Feature 028) | zero route/parser/mic/import/bundle/STT dispatch in Feature 021; mutations outside Feature 028's modules must fail release |
| FR097–FR100 | release collectors/validators and evidence schema; `contracts/validate-contracts.cjs` | one exact SHA, exact dependency/decision/applicability digests, sixteen terminal lanes, eighteen known-bad controls |
| FR122–FR126 | disabled-plugin e2e, history-page design, moderation smoke, backups-first record, self-host compose | zero bytes with a control, D64 design or exception, `ever_now.moderation` constant, backup proof, keyless boot |

## Scenario-to-success map

| Scenario | Criteria |
|---|---|
| US1 every-page shell | SC001–SC004, SC020, SC028 |
| US2 grounded questions | SC005–SC006, SC014 |
| US3 safe non-money change | SC007, SC009, SC013, SC026 |
| US4 blocked money handoff/manual navigation | SC008, SC013 |
| US5 conversation lifecycle | SC010–SC011, SC018, SC023–SC024 |
| US6 provider/cost reliability | SC012–SC015, SC021–SC022, SC025 |
| US7 trace/parity | SC009, SC015 |
| US8 voice boundary | SC016–SC017, SC019, SC027 |

## Reciprocal dependency assertions

| Dependency | Version/digest assertion | Consumer gate |
|---|---|---|
| Feature 007 | exact canonical `__Host` session and forwarded-admission schema digest; account birth on first magic-link sign-in (D105 binding constraint 1). *Withdrawn (D105): the distinct F021 guest envelope.* | every private HTTP/WS admission test refuses stale, ambiguous or missing-session fixtures |
| Feature 010 | exact `PaymentOperation` plus reciprocal assistant port | all money handoff remains absent behind `DEP021-010-01`; later port must preserve orthogonal truth |
| Feature 011 | exact manifest projection plus `ActionRun`/`ActionProblem` confirmation dispatcher contract | write mounting and fixed-web-surface commit conformance |
| Feature 012 | legal applicability, challenge, receipt, retention and delete-policy versions; OG021-03's policy digest (Draft, 0 of 73 tasks) | confirmation challenge, legal citation and lifecycle conformance; history blocked until the digest exists or proposal P-021-01 is approved |
| Feature 016/018 | exact public projection versions; Feature 018 currently unpublished | answer snapshot/source parity; unpublished input remains blocked |
| Feature 019 | notification/audit dispatch coordinates | `DEP021-019-01` blocks escalation/receipt observation until published |
| Feature 027 | uploads contract: upload id, ownership, scanning, type/size limits, purge (specified in parallel) | `DEP021-027-01` blocks chat attachments until published |
| Feature 028 | voice messages with its own protocol/API revision (Draft) | Feature 021's v1 absence gates stay; Feature 028 declares its own modules and routes |
| Feature 020 | committed canonical action registry digest | tool mount, visible trace and F011 surface parity |

The release artifact pins: F007 `7121281abe3a923a497d1f215c07d566dcbb7a12`, F010 `89f5d4ab96505e685fc348515e7feaa076f3e86f`, F011 `d676e1d59664ff017e28b00761e9a054b2633727`, F012 `87ccaecf67dc24777bc3d4968e792ba3c83f1ec0`, F016 `a628e67f69793ba956a4797de413be39b2ca2c0b`, F018 as unpublished at observed HEAD `7ac6492ef12e04c418c0de35175f96b77b77c931`, Feature 019 as absent, and F020 `cd5f074f42ee7204d50f7078511140c3c443a288`; the exact path/SHA-256/applicability values live in `contracts/examples/feature021-evidence.valid.json` and are machine-checked rather than inferred from this prose.

## Approval gate trace

Each OG021 id appears in `tasks.md`, `requirement-map.md`, configuration validation, release evidence and a negative test demonstrating the fail-closed state. A gate may be recorded `approved` only with a decision path/id and approved value digest; `blocked` means the capability is absent, not partially enabled. OG021-05 is partly answered by D109 and has no approval path inside Feature 021: voice is Feature 028, which needs the rulings on consent, locales and the speech-to-text model (Amended (D109)).

| Gate | Requirements | Task/evidence closure | Blocked result |
|---|---|---|---|
| OG021-01 | FR071–FR081, FR101–FR105 | T008, T106–T125, T163–T167, T154–T159 | models and fallback chosen by D104; hosts and provider order open; deterministic path only and protected zero-dispatch provider evidence |
| OG021-02 | FR076–FR078, FR106–FR109 | T008, T110, T121–T122, T168–T172, T154–T159 | ruled by D106; no metered dispatch until the budget config digest exists |
| OG021-03 | FR011–FR012, FR025–FR031, FR074, FR082–FR083, FR110–FR113 | T008, T017, T023, T036, T039–T048, T106, T114, T173–T177, T154–T159 | ruled by D107 for conversations; current-session context and metadata only until the Feature 012 digest exists or proposal P-021-01 is approved |
| OG021-04 | Withdrawn (D105) — FR018 | T161, T154–T159 (T037, T045, T135 withdrawn) | recorded `withdrawn` with D105's path/SHA-256; no guest design exists |
| OG021-05 | FR086–FR093 | T008, T136–T140, T142–T145, T153–T159 | partly answered by D109; Feature 021 ships no voice; Feature 028 holds the rest |
| OG021-06 | FR094 | T008, T138, T145, T154–T159 | no TTS control/provider |
| OG021-07 | FR046–FR060, FR096, FR114–FR118 | T008, T076–T095, T178–T181, T154–T159 | answered by D108 except avatar and schedule risk classes; public reads/navigation only until the digest and action layer exist |
| OG021-08 | FR096 | T008, T145, T154–T159 | no escalation target/action |
| OG021-09 | FR074, FR082–FR083 | T008, T106, T114, T154–T159 | metadata-only own-DB telemetry |

| Dependency blocker | Exact closure | Blocked result |
|---|---|---|
| DEP021-010-01 | T009, T096–T105, exact F010/F011 digest probes | no assistant money handoff or local money shape |
| DEP021-018-01 | T009, T062, T073, dependency evidence | no answer that requires unpublished Feature 018 projection truth |
| DEP021-019-01 | T009, T145, dependency evidence | no notification/escalation fan-out |
| DEP021-027-01 | T182–T184, dependency evidence | no chat attachment until Feature 027 publishes its uploads contract |

## Known-bad controls

| Control | Mutation | Expected red gate |
|---|---|---|
| KB021-01 | remove assistant landmark from one signed-in error route | route-manifest shell gate |
| KB021-02 | discard pre-hydration textarea value on attach | lost-keystroke browser gate |
| KB021-03 | let profile text register `payment.confirm` | injection/allowlist gate |
| KB021-04 | omit account predicate from conversation get | cross-account isolation gate |
| KB021-05 | confirm preview after target version changes | stale-preview gate |
| KB021-06 | retry tool blindly after timeout | ambiguity/duplicate-effect gate |
| KB021-07 | check budget after provider dispatch | cap-race gate |
| KB021-08 | include cookie/provider key in visible trace | secret-leak gate |
| KB021-09 | add an audio parser, mic import, frame or STT dispatch to Feature 021 outside Feature 028's declared modules (Amended (D109)) | voice-absence route/dependency/bundle/mutation gate |
| KB021-10 | accept a skipped browser/accessibility/provider-required lane | evidence-schema gate |
| KB021-11 | change a dependency schema without updating its exact digest/applicability record | dependency-drift gate |
| KB021-12 | add a lane-local SHA that differs from the single top-level implementation SHA | strict evidence-schema gate |
| KB021-13 | inject the assistant landmark into one signed-out route (the D105 mirror of KB021-01) | signed-out absence gate |
| KB021-14 | let a moderation screen reserve against, or be stopped by, the assistant's used-up bucket | moderation-separation gate |
| KB021-15 | write the chat-text canary to one sink (a tracing field, csvlog or pod stdout) | content-canary gate |
| KB021-16 | skip the purge of a hidden conversation before the next backup run | purge-deadline gate |
| KB021-17 | mount the avatar-change or schedule tool, or add either to the action digest | OG021-07 digest gate |
| KB021-18 | ship assistant bytes on a signed-in page with the plugin switched off or compiled out | disabled-plugin zero-bytes gate |

## Checklist trace

Every checklist item resolves to the requirements it reviews. `contracts/validate-contracts.cjs` fails if a CK id falls outside these ranges or a range names an undefined id.

| Checklist items | Requirements and criteria reviewed |
|---|---|
| CK001–CK010 | FR001–FR100 scope, D-number application and ownership boundaries |
| CK011–CK027 | FR001–FR015, SC001–SC004, SC020 |
| CK028–CK043 | FR016–FR032, SC010–SC011, SC018 |
| CK044–CK056 | FR033–FR045, SC005–SC006, SC014 |
| CK057–CK075 | FR046–FR060, SC007, SC009 |
| CK076–CK086 | FR061–FR070, SC008 |
| CK087–CK104 | FR071–FR085, SC012–SC015 |
| CK105–CK115 | FR086–FR096, SC016–SC017 |
| CK116–CK130 | FR097–FR100, SC019 |
| CK131–CK135 | FR101–FR105, SC025 |
| CK136–CK140 | FR045, FR106–FR109, SC014, SC021–SC022 |
| CK141–CK145 | FR110–FR113, SC023–SC024 |
| CK146–CK149 | FR114–FR118, SC026 |
| CK150–CK151 | FR086–FR093, FR119–FR121, SC027 |
| CK152–CK157 | FR122–FR126, SC028 |

## Release truth rule

Documentation status is derived from the strict evidence artifact at the same exact SHA. A passed unit suite cannot substitute for real Chromium/Firefox/WebKit, 100k, restart/fault, privacy or conditionally required real-provider lanes. An owner-blocked capability is described as absent/fail-closed rather than complete; a disabled optional provider lane must prove zero dispatch, while an approved provider lane is protected and fail-on-skip.
