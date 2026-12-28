# Exact Requirement Map

Each requirement appears literally so drift tooling can prove coverage without interpreting ranges.

| Requirement | Primary tasks | Executable proof |
|---|---|---|
| FR001 | T011, T022, T026, T030, T162 | route-manifest first HTML signed in; no assistant markup signed out (Narrowed (D105)) |
| FR002 | T013, T026 | real textarea no-JS check |
| FR003 | T011, T012, T018, T150 | CLS 0.00 artifact |
| FR004 | T011, T012, T014, T028 | responsive browser matrix |
| FR005 | T011, T012, T015, T028 | mobile docked-bar browser test |
| FR006 | T015, T016, T028 | mutually exclusive sheet test |
| FR007 | T019, T027, T029 | intent-only loader test |
| FR008 | T020, T029, T150 | saver/2g prefetch probe |
| FR009 | T013, T019, T027 | value/selection/IME test |
| FR010 | T013, T021, T026 | no-JS browser test |
| FR011 | T017, T018, T022, T023 | cache-byte/session-slot assertion that a cached shell never serves one audience's assistant markup to the other (Narrowed (D105)) |
| FR012 | T017, T018, T023 | cookie privacy and next-navigation account-mirror test |
| FR013 | T012, T014, T024, T028, T146, T147 | WCAG/keyboard matrix |
| FR014 | T150 | selected LCP element artifact |
| FR015 | T025, T149 | independent bundle report |
| FR016 | T002, T031, T032, T041, T130 | derived scope contract test |
| FR017 | T032, T036 | immutable-scope test (Withdrawn (D105): T037, T045 and the merge exception) |
| FR018 | T161 | signed-out refusal before lookup, zero model calls (Withdrawn (D105): T037, T045, T135 and the guest-gate absence test) |
| FR019 | T031, T032, T035, T041, T049, T050, T126, T127, T151 | 100k cursor/query-plan gate |
| FR020 | T002, T031, T033, T046, T057 | append-only message test |
| FR021 | T002, T038, T061, T109 | provenance persistence test |
| FR022 | T007, T034, T046 | idempotency conflict test |
| FR023 | T003, T033, T051–T060 | reconnect/resume matrix |
| FR024 | T003, T033, T034, T052–T060 | duplicate-effect matrix |
| FR025 | T036, T127 | new/archive/reopen test |
| FR026 | T036, T038 | context isolation test |
| FR027 | T036, T126, T127, T132 | cross-device history test |
| FR028 | T039, T042, T128, T131, T134 | export projection/lifecycle |
| FR029 | T039, T047, T128 | secret-canary export test |
| FR030 | T040, T042, T048, T129, T131, T134, T173 | immediate tombstone test and purge before the next backup (D107) |
| FR031 | T040, T042, T048, T129, T131 | policy-version lifecycle test; history absent until OG021-03's artifact exists (D107) |
| FR032 | T032, T038, T041, T044, T051, T133, T161 | full isolation matrix |
| FR033 | T061, T062, T073 | projection parity test |
| FR034 | T063, T073 | canonical quote parity test |
| FR035 | T064, T065, T073 | legal registry parity test |
| FR036 | T061, T064, T065, T066, T072 | snapshot/version test |
| FR037 | T066, T071, T075 | paragraph citation corpus |
| FR038 | T066, T071, T075 | fact/inference label test |
| FR039 | T066, T070, T072, T075 | cannot-confirm corpus |
| FR040 | T067, T091, T152 | injection corpus |
| FR041 | T067, T068 | unicode/control corpus |
| FR042 | T069, T074 | safe-markdown test |
| FR043 | T069, T074, T152 | outbound URL exfiltration test |
| FR044 | T065, T066, T072 | atomic revocation test |
| FR045 | T070, T124, T172 | no-provider deterministic test for outage, breaker, used-up day and no zero-retention endpoint; send-path and switch-on dependency |
| FR046 | T076–T079, T088, T093 | registry/authority parity gate |
| FR047 | T055, T079 | proposal-only host test |
| FR048 | T055, T077, T079, T091 | schema/scope/capability test |
| FR049 | T077, T091 | per-request authenticated mount matrix (Withdrawn (D105): the guest half) |
| FR050 | T077, T078, T091, T178 | console denylist corpus from composition-root ids |
| FR051 | T080, T089, T095 | deterministic preview golden |
| FR052 | T080, T081, T086, T089, T180 | preview completeness schema/golden with risk class and buyer-pay quote (D108) |
| FR053 | T080, T081, T089 | server-derived preview test |
| FR054 | T055, T082, T083, T085–T087, T090, T095 | explicit confirmation test |
| FR055 | T083, T090, T095 | commit-time stale-state test |
| FR056 | T082, T083, T087, T090 | scope/single-use/replay test |
| FR057 | T090, T123 | ambiguity receipt test |
| FR058 | T083, T084, T095 | end-to-end audit linkage |
| FR059 | T084, T085, T092, T180 | visible trace redaction test including access details (D108) |
| FR060 | T009, T076, T093, T094 | exact-digest parity gate |
| FR061 | T078, T100, T101 | structural money denylist test |
| FR062 | T096, T103, T105 | reciprocal-port absence/drift gate |
| FR063 | T004, T097, T099 | money-shape/route absence test |
| FR064 | T055, T099, T102 | HTTP/WS success-surface absence |
| FR065 | T055, T100–T103 | chat/WS zero-activation red-team (Withdrawn (D105): the guest case) |
| FR066 | T098, T102 | owning-surface-only manual navigation test |
| FR067 | T096, T103 | typed dependency-before-effect test |
| FR068 | T098, T101, T104 | manual-navigation-only trace test |
| FR069 | T097, T105 | exact future F010/F011 reciprocal-shape gate |
| FR070 | T100, T101, T104 | executable-money absence/replay drift test |
| FR071 | T005, T107, T115, T118 | plugin/trait boundary test (Moved (D109): the STT placeholder is Feature 028's) |
| FR072 | T118, T119 | provider-secret canary scan |
| FR073 | T001, T106, T115, T120, T163 | routing-version test with pinned ids and Luna as sole fallback (D104) |
| FR074 | T001, T106, T115, T120, T167 | privacy-policy test; zero retention verified per model (D107) |
| FR075 | T109, T114–T116, T120, T163 | integer cost/currency/phase attempt-ledger test with served host (D104) |
| FR076 | T110, T121 | USD reserve-before-dispatch race against account and site-wide buckets (D106) |
| FR077 | T110, T112, T121–T122 | integer-micros exactly-once close test |
| FR078 | T031, T110, T112, T121–T122 | durable lease/crash-recovery cap test |
| FR079 | T054, T058, T107, T112, T117, T122 | cancel/late-usage matrix |
| FR080 | T107, T113, T117, T120, T123 | fallback/ambiguity matrix; no fallback for a used-up day (D104, D106); no zero-retention V4.1 Flash endpoint judged by FR080's own test, search only when Luna cannot answer either (D107) |
| FR081 | T111, T124 | circuit-breaker fallback test |
| FR082 | T114, T175 | content-telemetry absence test; usage data only |
| FR083 | T114, T119, T174 | raw-prompt log canary test with per-sink controls |
| FR084 | T125 | crawler full-access regression; per-account message limit as an abuse limit |
| FR085 | T125, T152 | abuse-outcome corpus |
| FR086 | T001, T043, T136–T140, T144 | v1-surface voice-artifact absence proof (Amended (D109)) |
| FR087 | T001, T008, T140, T145 | no-enable-flag gate; D109 applicability and Feature 028 hand-off (Amended (D109)) |
| FR088 | T139, T140 | Feature 021 ships no STT artifact (Moved (D109): T005's placeholder, T108 and T141 go to Feature 028) |
| FR089 | T055, T136–T139, T144, T182 | route/parser/frame/dispatch absence test; inline attachment bytes refused (D109) |
| FR090 | T137, T142, T144, T149 | dependency/import/bundle absence scan |
| FR091 | T136, T138, T142, T146 | three-engine route/mic absence test |
| FR092 | T143, T144, T153 | voice-artifact controlled mutation |
| FR093 | T008, T140, T145, T154–T159 | audio evidence-claim rejection in Feature 021 (Amended (D109)) |
| FR094 | T108, T138, T144, T145 | TTS absence test |
| FR095 | T135, T145 | later-gate absence test |
| FR096 | T088, T145 | escalation/action eligibility gate |
| FR097 | T006, T009, T010, T076, T125, T146, T154–T159 | one-SHA exact dependency/decision evidence |
| FR098 | T146–T152, T154–T159 | sixteen-lane, three-engine, 100k and conditional-provider matrix |
| FR099 | T143, T153, T155, T156 | eighteen known-bad controls |
| FR100 | T154–T160 | validated status importer |
| FR101 | T106, T115, T120, T163 | pinned ids, served host, reasoning headroom, empty completion as failure |
| FR102 | T165 | protected live tool-support call |
| FR103 | T164 | live separation check on the real zero-retention upstream before switch-on; a separate key alone does not count |
| FR104 | T166 | disclosure-covers-hosts switch-on check |
| FR105 | T125, T167 | re-runnable two-model live check |
| FR106 | T110, T121, T168 | budget config validation and digest |
| FR107 | T169 | moderation still runs with the assistant bucket used up |
| FR108 | T170 | day reconciliation at or below 50,000,000 micros |
| FR109 | T171 | open spend questions stay unbuilt |
| FR114 | T088, T178–T181 | closed D108 action list |
| FR115 | T179 | avatar and schedule tools unmounted and undigested |
| FR116 | T178 | ids passed by value; hand-copied list fails parity |
| FR117 | T180, T181 | D108 preview golden tests |
| FR118 | T180 | open D108 questions stay unbuilt |
| FR119 | T182 | attachments by upload id only; inline bytes refused |
| FR120 | T183 | attachments go no later than their chat |
| FR121 | T184 | attachment-derived changes need preview and Confirm; no model path before approval |
| FR122 | T185 | disabled-plugin zero-bytes e2e with a switched-on control |
| FR123 | T186 | D64 live-update design or an exception to it |
| FR124 | T187 | moderation target constant and post-deploy production moderation smoke |
| FR125 | T188 | backups-first proof before the first migration reaches stage or production |
| FR126 | T189 | self-host boot with no OpenRouter key |
| FR110 | T040, T173 | purge before the next backup run, overdue alert |
| FR111 | T174, T177 | chat-text canary with conversation-store and per-sink controls; bind-parameter logging approval-gated, with no absence-only csvlog probe |
| FR112 | T114, T175 | usage rows kept on delete, no text |
| FR113 | T176 | no staff read path |

## Success-criterion map

| Criterion | Evidence tasks |
|---|---|
| SC001 | T026, T030, T162 |
| SC002 | T027 |
| SC003 | T146, T148–T150 |
| SC004 | T029, T150 |
| SC005 | T073, T075 |
| SC006 | T091, T152 |
| SC007 | T089, T090, T095 |
| SC008 | T100–T103 |
| SC009 | T093, T094 |
| SC010 | T044, T133, T161 |
| SC011 | T049, T050, T151 |
| SC012 | T109, T110, T112, T121, T122 |
| SC013 | T059, T060, T122, T123 |
| SC014 | T070, T124, T172 |
| SC015 | T047, T092, T119 |
| SC016 | T136–T140, T144 |
| SC017 | T136–T140, T142–T144 |
| SC018 | T048, T131, T134, T173 |
| SC019 | T010, T153, T155, T156 |
| SC020 | T028, T146, T147 |
| SC021 | T169 |
| SC022 | T170 |
| SC023 | T174 |
| SC024 | T173 |
| SC025 | T164, T165, T167 |
| SC026 | T179, T180 |
| SC027 | T182, T183 |
| SC028 | T185 |

## Approval-gate map

| Gate | Requirement/tasks | Required fail-closed evidence |
|---|---|---|
| OG021-01 | FR071–FR081, FR101–FR105; T008, T106–T125, T163–T167, T154–T159 | models chosen by D104, hosts and order open: no real provider dispatch while blocked; protected fail-on-skip two-model OpenRouter lane when approved |
| OG021-02 | FR076–FR078, FR106–FR109; T008, T110, T121–T122, T168–T172, T154–T159 | ruled by D106; no metered dispatch without its budget config digest |
| OG021-03 | FR011–FR012, FR025–FR031, FR074, FR082–FR083, FR110–FR113; T008, T017, T023, T036, T039–T048, T106, T114, T173–T177, T154–T159 | ruled by D107 for conversations; no history until the Feature 012 digest exists or proposal P-021-01 is approved |
| OG021-04 | Withdrawn (D105) — FR018; T161, T154–T159 (T037, T045, T135 withdrawn) | recorded `withdrawn` with D105's path/SHA-256; signed-out refusal proven by T161 |
| OG021-05 | FR086–FR093; T008, T136–T140, T142–T145, T153–T159 | partly answered by D109; no audio implementation in Feature 021; voice is Feature 028 |
| OG021-06 | FR094; T008, T138, T145, T154–T159 | no TTS control/provider |
| OG021-07 | FR046–FR060, FR096, FR114–FR118; T008, T076–T095, T178–T181, T154–T159 | answered by D108 except avatar/schedule classes; public reads/navigation only until the digest and action layer exist |
| OG021-08 | FR096; T008, T145, T154–T159 | no escalation target/action |
| OG021-09 | FR074, FR082–FR083, FR111; T008, T106, T114, T174, T154–T159 | metadata-only own-DB telemetry; no chat text in any sink (D107) |

## Dependency-blocker map

| Blocker | Requirements/tasks | Required fail-closed evidence |
|---|---|---|
| DEP021-010-01 | FR062–FR070; T009, T096–T105, T154–T160 | no assistant money resource, terminal state or dispatch until the exact F010 `PaymentOperation` plus F011 `ActionRun` reciprocal port is published and matched |
| DEP021-018-01 | FR033–FR035; T009, T062, T073, T154–T160 | no answer requiring an unpublished Feature 018 profile projection |
| DEP021-019-01 | FR096; T009, T145, T154–T160 | no notification or escalation fan-out until Feature 019 publishes and matches its owning contract |
| DEP021-027-01 | FR119–FR121; T182–T184, T154–T160 | no chat attachment until Feature 027 publishes its uploads contract (upload id, ownership, scanning, type/size limits, purge) |
