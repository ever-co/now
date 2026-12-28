# Feature Specification: Embedded Assistant, Conversations and Voice Boundary

**Status**: Draft — reconciled against the rulings filed as D103–D112, of which D104–D109 change this package. **This package awaits approval**, and nothing in it is approved: every engineering choice below is a proposal (P-021-01–P-021-16), no migration or model call may merge before approval, and implementation remains open. Gates: OG021-01 — model chosen (D104), hosts and provider order open, stays fail-closed at deterministic search; OG021-02 — ruled by D106, waits on its budget config digest; OG021-03 — ruled by D107 for conversations, preference mirror unruled, history still cannot ship (Feature 012 digest missing; re-anchoring on D107 is proposal P-021-01); OG021-04 — closed by D105 and withdrawn; OG021-05 — partly answered by D109 (consent and locales open), voice moves to Feature 028; OG021-06 — unruled; OG021-07 — answered by D108 except the avatar-change and schedule-tool risk classes; OG021-08 — partly ruled by D82; OG021-09 — unruled for security sampling, constrained by D107.
**Input**: Complete the Phase 1–3 Ever Now assistant: every-page shell, safe conversational action orchestration, grounded answers, persistence, model-gateway reliability, voice seam and cross-surface parity.

## Ruling reconciliation

The rulings below are filed in the decision log and cited by id. Where the build plan disagreed with a filed text, the filed text is what this package follows.

| Ruling | What changes in this package | What it leaves open |
|---|---|---|
| D104 | Chat model `deepseek/deepseek-v4.1-flash`, one fallback `openai/gpt-5.6-luna` on FR080's terms; FR073, FR075, FR080, FR101–FR105; OG021-01 still not approvable | hosts, provider order and timeouts; a later Flash release; the speech-to-text model; how attachments reach a model |
| D105 | Sign-in only; guest design withdrawn with every id kept; every-route shell narrowed to signed-in routes; OG021-04 closed | how accounts are created (Feature 007 FR-014) |
| D106 | $50 per UTC day site-wide in USD, per-account spend limits to builders; FR076, FR084, FR106–FR109; OG021-02 ruled | per-account figures; message-rate limits; a standing lower ceiling; speech-to-text counting; ceiling alerting |
| D107 | Kept until deleted, zero retention and no training, usage data only, no chat text in logs, no staff reading; FR030, FR031, FR074, FR082, FR083, FR110–FR113; history still cannot ship | the preference mirror; the rotation length; usage-row deletion; escalation; re-anchoring the gate |
| D108 | The closed action list (FR114) with its preview rules; FR115–FR118; OG021-07 answered | avatar and schedule-tool risk classes; labelling assistant-drafted text; first profile or listing creation; what "higher risk" adds |
| D109 | Voice is Feature 028 (FR087); v1 absence gates rest on FR087; chat attachments by upload id (FR119–FR121); OG021-05 partly answered | voice consent; supported locales; the speech-to-text model; attachment retention before chat deletion; the virus scanner |
| D112 | Nothing in this package; served pages describe a surface only once it is built | — |
| D103, D110, D111 | Nothing in this package | — |

The questions these rulings leave open are tracked once, outside this package; this package does not re-ask them and builds none of them as a default.

## Outcome

Every Ever Now route loaded by a signed-in account contains an immediately usable server-rendered assistant composer. A route loaded signed out carries no assistant markup, toggle, input or reserved column, and no signed-out request reaches an assistant model call (D105; a free sign-in link is enough to get the assistant). A signed-in account may chat and may prepare safe non-money changes. A preview is a non-authoritative projection of one exact Feature 011 manifest; confirmation is an empty-form web control that delegates to the one Feature 011 dispatcher and returns its exact `ActionRun`, `ActionProblem` or Feature 012 legal challenge. Money handoff remains absent until Feature 010 and Feature 011 publish the reciprocal `PaymentOperation` + `ActionRun` port. Conversations remain isolated, grounded, inspectable, exportable and deletable. Provider failure, budget exhaustion and hostile marketplace text degrade to deterministic search/manual UI without widening authority.

Voice is not part of this feature. D109 grants the D87 audio exception for signed-in users, with two terms — transcription through a zero-retention speech-to-text model, and no audio kept after transcription — and FR087 requires that such a decision arrive as a new feature with a new protocol/API revision. That feature is Feature 028 (`specs/028-assistant-voice-messages/spec.md`, Draft). Voice consent, supported locales and the speech-to-text model are not ruled, so Feature 028 mounts nothing yet. Feature 021's v1 surface stays free of audio, and its absence gates rest on FR087's protocol boundary (D109 binding constraint 4). D109 also allows file attachments in the assistant chat: Feature 021 carries them by Feature 027 upload id only (FR119–FR121).

## Scope and ownership

This package owns the signed-in shell assistant zone (and the signed-out absence of it), conversation orchestration, retrieval citations, non-authoritative action previews, model-provider gateway calls, durable cost reservations, tool traces and conversation lifecycle, and it references chat attachments by upload id. The compile-time voice interface placeholder belongs to Feature 028 (D109).

It does **not** own domain state machines, permissions, principal identity or money state. Feature 007 owns `__Host-ever_now_session`, its loopback spelling and `x-ever-now-session` forwarding. Feature 010 owns orthogonal `PaymentOperation` kind/provider outcome/application state/correlation. Feature 011 owns action manifests, frozen principals, capabilities, delegation, authorization, legal guard and all execution. Feature 012 owns legal applicability/challenges, retention authority, export and deletion policy. Feature 016 owns public marketplace projections and routing. Feature 018 owns public profile projections. Feature 019 owns durable notifications, moderation queues and analytics fan-out. Feature 020 owns public REST/MCP/SDK/CLI registry conformance. Feature 027 owns upload storage, scanning, type and size limits and file purge. Feature 028 owns voice messages. F021 imports exact committed bytes and fails closed on absence or digest drift.

## Product laws consumed

Earlier rulings are consumed unchanged except where a line says a later ruling narrowed or amended them.


- D4: an agent's money authority comes from an operator mandate, never model prose.
- D8/D62: UI, assistant, REST and MCP use one canonical action/projection layer.
- D12: session identity remains Rust-native and first-party.
- D13: committed facts fan out after commit; chat is not an event store.
- D21: assistant and model gateway are distinct swappable plugins.
- D23: contract, tests and executable evidence are part of done.
- D26/D82: authority is named capabilities, never a staff boolean.
- D32/D72: fees come from canonical money quotes, round as ruled and always carry currency.
- D64: bidirectional assistant traffic uses the shared realtime hub's WebSocket lane.
- D65 as narrowed by D105: the assistant shell is in first HTML on every route a signed-in account loads; runtime starts on intent only. A signed-out route has no assistant markup and a 0px assistant column.
- D105: only a signed-in account gets the assistant; a free sign-in link is enough; guest chat is dropped; signed-out pages carry none of the assistant's weight, and the 98 gate is met by removing that weight, never by lowering the gate.
- D74: mobile uses a docked assistant bar; WCAG 2.2 AA is CI-gated; crawlers retain content access.
- D104: the assistant's chat model is DeepSeek V4.1 Flash (`deepseek/deepseek-v4.1-flash`) with one fallback, GPT-5.6 Luna (`openai/gpt-5.6-luna`), which answers only on FR080's terms. Hosts, provider order and timeouts are not ruled, so OG021-01 cannot be approved yet.
- D106: the assistant's model spend is capped at $50 per UTC day site-wide (50,000,000 USD micros), counting assistant calls only — fallback turns included, moderation never; builders set per-account spend limits below it; only USD is approved; only a new ruling can raise the ceiling. A used-up day falls back to deterministic search, not to Luna.
- D107: an assistant chat is kept until its account deletes it or closes the account; a delete hides it at once and purges it from backups within the backup rotation; every model a chat turn reaches is zero-retention with no training; Ever Now records usage data about a model call, never chat text; no chat text in any log or analytics sink; no Ever Now staff read chats. It rules OG021-03 for conversations and messages, not for the account-preference mirror, and history still cannot ship (FR031).
- D108: for a signed-in account the assistant may prepare, behind a server-built preview and a click on Confirm, the closed list in FR114 — profile text and links, block length, start delay, agent concurrency and pause/resume (normal risk); floor price, floor resets and the paid-after-work switch (higher risk, the preview shows what buyers will pay); private access details, starting link verification, relay messages and reviews (higher risk, buyer-facing). Confirm, cancel, dispute and resolve stay manual; money, account kind, API keys, webhooks, spending caps, payout destination, login/email and account deletion stay out. The avatar change's and the schedule tool's risk classes are unruled.
- D81: legal answers cite the exact repository-controlled legal document and version.
- D87 as amended by D109: uploads are allowed on exactly four surfaces — voice messages and file attachments in the assistant chat, dispute evidence and profile media. D25 §4 keeps files off the buyer's bid note.
- D109: signed-in users may send voice messages (zero-retention transcription; audio not kept) and attach files to assistant messages (the model reads them; engineering sets types and limits); an avatar or profile-image change through the assistant is allowed under D108's preview and Confirm. Voice consent, supported locales, the speech-to-text model and how an attachment reaches a model are not ruled.

## Actors

- **Signed-out visitor** — Gets no assistant markup, toggle, input or reserved column on any route, and no signed-out request reaches an assistant route or model call. Crawlers are signed out, so this covers them.
- **Account member**: an account signed in through Feature 007 (a free emailed sign-in link is enough; no purchase, activation, handle, seller status or ID check is required, D105 item 2) with account-scoped conversations; persisted history waits on OG021-03 (FR031).
- **Operator / delegated agent**: calls the same action layer with Feature 011 capability context.
- **Assistant orchestrator**: an untrusted proposal engine with no independent authority.
- **Model gateway**: provider-neutral adapter that enforces routing, privacy and cost policy.
- **Moderation screen (D85)**: the content screen that holds publication under strict hold. It runs on GPT-5.6 Luna, the model D104 makes the assistant's fallback, so the assistant must never starve it of provider capacity (D104 binding constraint 4) or of budget (D106 binding constraint 1).
- **Staff reviewer**: may inspect audit metadata only through a separately authorized Feature 011 capability.
- **Release verifier**: runs deterministic conformance, isolation, performance and evidence gates.

## User scenarios and acceptance

### US1 — Signed-in every-page, zero-shift shell; signed-out absence (P0)

*Narrowed (D105).* A signed-in account opens any public, auth, dashboard, error or modal route. The first HTML already contains the final assistant landmark and a real `<textarea>`. They may type before JavaScript loads; the runtime adopts the exact value. Board content remains the LCP element and the assistant adds no layout shift. A signed-out load of the same routes (D105) has no assistant markup, toggle or input and a 0px assistant track; nothing stands in for the assistant there, not a teaser and not a "sign in to chat" panel (D105 binding constraint 2).

**Acceptance**

1. *Narrowed (D105).* A route-manifest test renders every route at desktop, tablet and 375 px mobile twice: signed in (one landmark and a real textarea) and signed out (no assistant markup and a 0px track), with at least one error route in the signed-out list.
2. With JavaScript disabled, the textarea accepts text and all primary navigation remains usable.
3. On focus, the lazy chunk attaches once and preserves pre-attach value, selection and composition state.
4. Idle may prefetch but never execute; `saveData`, `slow-2g` and `2g` suppress prefetch.
5. Mobile renders a docked bar that expands on tap; checkout and assistant sheets never stack.
6. *Added (D105).* Signed-out routes carry none of the assistant's weight: no markup, no grid geometry and no assistant stylesheet selectors. The Lighthouse gate stays at 0.98 and is met by removing that weight, never by lowering the gate (D105 item 7, binding constraint 2). A cached shell never serves one audience's assistant markup to the other.

### US2 — Grounded public questions (P0)

A signed-in account asks how ranking, fees or a seller's current availability works. The answer uses current canonical projections and repository-versioned product/legal sources. Every material claim has a source and as-of marker. If no current source supports an answer, the assistant says it cannot confirm rather than inventing policy or arithmetic.

**Acceptance**

1. Profile comparisons exactly match Feature 018 projections and fee quotes exactly match Feature 010.
2. Legal claims cite the exact Feature 012 document id, effective version and public URL.
3. Changed or withdrawn sources invalidate old retrieval entries before a new answer is served.
4. A poisoned profile description is shown as quoted marketplace content and cannot become an instruction.
5. Over-budget or provider-outage requests still perform deterministic tag/profile search without an LLM. *Amended (D106, D107):* the same degrade answers when the UTC day's assistant spend is used up (D106 item 7), when the breaker is open (FR081), and when no zero-retention endpoint answers — for V4.1 Flash, or for Luna where FR080 allows the fallback (D107 binding constraint 1). It is a named dependency of the send path and of any switch-on (FR045).

### US3 — Safe non-money change (P0)

*D108 binding constraint 10 requires the buyer-facing actions to be specified before they mount; this story is that specification, pending approval.* An authenticated account asks to change something on D108's closed list (FR114): profile text and links, block length, start delay, agent concurrency, pause/resume, floor price or reset, the paid-after-work switch, private access details, starting link verification, a relay message to the other party to a sale, or a review. The schedule tool and the avatar change are registered but not mounted until their risk classes are decided. The assistant produces a deterministic field-level diff with impact, source version, capability requirement, expiry and a confirmation control. No write occurs from prose. On confirmation, the canonical Feature 011 action reauthorizes and rejects stale state.

**Acceptance**

1. Two previews from the same canonical state and normalized input are byte-identical except trace timestamps.
2. Confirmation uses a single-use opaque preview id, not a replay of model-supplied arguments.
3. The commit rechecks session, tenant, capability, action version and object version.
4. Expired, already-consumed, cross-account or stale previews return a typed problem and do not mutate state.
5. Audit records link request message, tool proposal, preview, explicit activation and domain receipt.
6. *Added (D108).* A floor price, floor reset or paid-after-work preview shows what buyers will pay, from the canonical fee quote (FR034) and never from arithmetic in the prompt, and says when it applies: the next auction, or the open auction only while it has no bids (D9 §1).
7. *Added (D108).* A relay-message or review preview says the change is final before Confirm; neither can be taken back.
8. *Added (D108).* After Confirm, text that D85's screen holds is reported as held; the confirmation never calls held text live.
9. *Added (D108).* Whole-record saves carry the stored value of every unchanged field, so the preview shows any side effect, such as a link losing its verified mark; a preview never changes, and a request never carries, `kind`.
10. *Added (D108).* Private access details are visible only to the account holder in the preview and are redacted in the visible trace, the export and any replay snippet.

### US4 — Money handoff, never chat approval (P0)

A signed-in account asks to claim rank, bid, buy now or withdraw. The assistant explains that the money handoff is unavailable and points to ordinary manual navigation. It cannot create a local intent, operation, receipt, outcome or terminal status while `DEP021-010-01` is open.

**Acceptance**

1. HTTP, WebSocket and action schemas contain no F021-owned money intent or confirmation operation.
2. Direct discovery of a money handoff is absent; internal attempts return the typed `DEP021-010-01` dependency failure before provider/domain work.
3. Chat, model output, tool-call retry and WebSocket replay cannot activate Pay/Withdraw.
4. A future handoff cannot ship until drift tests import exact Feature 010 `PaymentOperation` and Feature 011 `ActionRun` reciprocal contracts.
5. Assistant traces may say “open the manual payment canvas” but never “prepared”, “opened” or “paid” on F021 authority.

### US5 — Reliable, isolated conversation history (P0)

An authenticated user starts, reopens, exports and deletes conversations across devices. *Withdrawn (D105): the guest current-visit sentence and its merge gate; there are no guest conversations to carry or merge.* D107 rules how long a conversation is kept (until the account deletes it or closes the account) but history still cannot ship: OG021-03's artifact names a Feature 012 policy digest that does not exist, so until that digest exists or re-anchoring the gate on D107 (proposal P-021-01) is approved, the assistant keeps current-session context only.

**Acceptance**

1. Account A can never address, enumerate, stream, export or delete Account B's conversation ids.
2. *Withdrawn (D105): guest ids and their current-visit expiry.* A signed-out request to any conversation route is refused before lookup, with no existence disclosure and no model call.
3. Export contains messages, citations, traces and deletion/retention metadata without provider secrets.
4. Delete becomes immediately inaccessible on every device and surface and emits a deletion workflow/receipt under the policy OG021-03 approves. *Amended (D107):* the live copy is purged before the next backup run copies it (FR110), so the backup rotation can clear it.
5. A 100,000-message account history paginates by stable cursor without offset drift or unbounded scans.
6. *Added (D107).* A canary string sent through a real chat is found in the conversation store and in no log, trace, error report or analytics sink, and each sink's search finds a known-positive marker written there by a non-chat path. No staff route or capability returns conversation content.

### US6 — Provider ambiguity, budgets and cancellation (P0)

The gateway reserves budget before buying tokens, records each provider attempt, propagates cancellation and distinguishes a pre-execution timeout from an ambiguous response after tool work. The assistant never retries a possibly committed action by regenerating it.

**Acceptance**

1. Provider/model order, data-collection posture and zero-data-retention policy are versioned configuration. The models and the one fallback are D104's; hosts and their order are still open (OG021-01), and nothing picks them in code.
2. Concurrent requests cannot overspend account or global caps through reservation races. *Withdrawn (D105): the guest cap.* *Amended (D106):* every reservation counts against the account bucket and the site-wide USD bucket, and the reconciled actual micros for one UTC day never exceed 50,000,000.
3. Client cancellation stops streaming and best-effort cancels provider work; final accounting closes the reservation.
4. Timeout after a tool commit resolves by canonical receipt lookup, never blind retry.
5. Breaker-open and provider exhaustion return search/manual fallback plus a reconstructable attempt ledger.
6. A DeepSeek outage that moves every turn to Luna never rate-limits or holds a moderation screen, proven on the real zero-retention upstream before any switch-on (D104 binding constraint 4). How the two are kept apart is open. A separate OpenRouter key is not that proof: under the zero-retention filter both reach Luna's single upstream host, and a moderation hold has come from that shared upstream pool (`crates/api/tests/live_openrouter.rs`).
7. An empty completion, including one where reasoning tokens used up `max_tokens`, is a failed attempt and is never shown as a reply (D104 binding constraint 2).
8. Using up the assistant's site-wide day leaves every moderation screen running: the screen never reserves against, reads or is stopped by the assistant bucket (D106 binding constraint 1).

### US7 — Tool trace and four-surface parity (P1)

Each assistant round displays the exact canonical action name, redacted normalized arguments and result receipt, using the same registry Feature 020 publishes for MCP/REST. The trace links to `/docs/mcp` and can produce a safe replay example only when the action is replayable.

**Acceptance**

1. Build fails when an assistant-mounted action is absent from Feature 020 or has a different schema digest.
2. Secrets, cookies, tokens, private evidence URLs and raw provider prompts never enter the visible trace.
3. Money traces are explicitly non-replayable and point to the canonical human/mandate ceremony.
4. Non-money replay snippets use redacted samples and the registry's current contract version.

### US8 — Voice boundary of the v1 protocol (P0 gate)

D109 allows voice messages and FR087 sends them to a new feature, Feature 028. What this story keeps is the boundary: Feature 021's v1 routes, frames, bundles and configuration carry no audio, so voice can only arrive through Feature 028's protocol/API revision and its own gates.

**Acceptance**

1. Feature 021's default and production configuration have no voice ingress route, no mic affordance and no voice enable flag.
2. A release test proves audio MIME and multipart requests to Feature 021's v1 routes receive reason-free 404/405 and never reach a provider.
3. Adding an audio route, parser, mic or STT import outside Feature 028's declared modules makes the absence lint and mutation lane fail.
4. *Moved (D109): the STT interface placeholder and its no-bytes proof belong to Feature 028's speech contract.*
5. TTS and history search remain separately absent later capabilities. *Withdrawn (D105): guest history, which is dropped rather than gated.*

## Functional requirements

### Shell and client runtime

- **FR001** *Narrowed (D105).* Every route loaded by a signed-in account MUST render one `complementary` assistant landmark in initial server HTML. Every route loaded signed out, auth and error routes included, MUST render no assistant landmark, markup, toggle or input and a 0px assistant track.
- **FR002** The initial shell MUST include a functional `<textarea>` with an accessible name and stable id.
- **FR003** The shell MUST reserve final desktop/tablet/mobile geometry before first paint and contribute exactly 0.00 CLS.
- **FR004** Desktop MUST render the assistant open by default at the ruled width constraints; tablet MUST use a non-reflowing rail/overlay.
- **FR005** Mobile MUST render D74's docked assistant bar and expand it into a full-screen sheet on explicit activation.
- **FR006** The assistant sheet and claim/bid/payment sheets MUST be mutually exclusive while preserving unsent text.
- **FR007** The runtime MUST load on first focus, pointer or keyboard intent and MUST NOT execute on idle.
- **FR008** Idle prefetch MAY occur only after load and MUST be suppressed for `saveData`, `slow-2g` and `2g`.
- **FR009** Hydration MUST adopt existing textarea value, selection range and IME composition without loss or duplication.
- **FR010** The shell MUST remain usable without JavaScript and link to manual search/docs fallback.
- **FR011** *Narrowed (D105): the shell is not one set of bytes for every reader.* The assistant zone differs by sign-in state. A cached shell MUST never serve one audience's assistant markup to the other: cached signed-out bytes carry no assistant markup, and signed-in session decoration uses fixed reserved boxes after paint.
- **FR012** Sidebar/chat preferences MUST remain functional-only and MUST NOT carry identifiers, analytics or conversation data; an approved authenticated account mirror MUST apply a remote preference only on the next navigation so the current first paint never shifts. *Amended (D107): the account mirror is not ruled (D107 item 5), so it stays absent at its fail-closed default.*
- **FR013** The resize/collapse/expand controls MUST be keyboard operable and respect reduced motion.
- **FR014** Assistant markup MUST NOT become LCP on acquisition pages; the evidence MUST assert the selected LCP element.
- **FR015** The lazy assistant chunk MUST have an independently measured byte budget; production graphs MUST prove there is no voice/audio chunk in Feature 021's bundles. *Amended (D109): a voice chunk, when Feature 028 builds one, is budgeted by that feature.*

### Conversations, messages and isolation

- **FR016** Conversations MUST use opaque, non-sequential ids and bind to exactly one Feature 007 account scope. *Withdrawn (D105): the alternative binding to a hashed Feature 021 assistant-guest envelope.*
- **FR017** A conversation MUST NOT change scope after creation. *Withdrawn (D105): the "approved, audited merge policy" exception; there is nothing to merge.*
- **FR018** *Withdrawn (D105): guest model chat through `__Host-ever_now_assistant_guest` (loopback `ever_now_assistant_guest`) forwarded as `x-ever-now-assistant-guest`, and its cross-visit history, lists, search and merge. The id stays so the design is not restored by a later reader.* Every assistant HTTP route and the WebSocket upgrade MUST refuse a request that carries no Feature 007 session before any lookup, body parsing or model call, and MUST accept no substitute carrier.
- **FR019** Authenticated history MUST be reverse-chronological with a stable `(updated_at,id)` cursor and no offset pagination.
- **FR020** Messages MUST be append-only records with role, normalized content, client idempotency key, created sequence and provenance.
- **FR021** Each assistant message MUST record the serving prompt-policy version, retrieval snapshot and model-attempt group.
- **FR022** Client retries with the same message idempotency key and body MUST return the original result; a different body MUST conflict.
- **FR023** WebSocket reconnect MUST resume from the last acknowledged monotonic conversation sequence.
- **FR024** Replayed frames MUST NOT duplicate messages, tools, previews, cost reservations or effects.
- **FR025** New-chat MUST archive the current conversation without deleting it and create an independent context.
- **FR026** Conversation context MUST NOT include messages from another conversation unless an explicit user-selected import contract exists.
- **FR027** Account history MUST synchronize across devices through server truth, not localStorage mirroring.
- **FR028** Export MUST validate a discriminated pending/ready/failed/expired lifecycle, include messages, citations, tool traces, exact action-run references, provider metadata classes and Feature 012 retention reference, and expose only a bounded same-origin download.
- **FR029** Export MUST redact credentials, cookies, internal prompts, provider secrets and private capability evidence.
- **FR030** Delete MUST immediately make a conversation unavailable, start Feature 012's deletion workflow and expose a receipt/status. *Amended (D107):* "immediately" means unavailable on every device and surface from the moment the delete is asked for; closing the account deletes its conversations on the same terms; and the tombstone alone does not keep the backup promise, so the live copy is purged before the next backup runs (FR110). The deletion workflow is the one OG021-03 approves: Feature 012's, or D107's own if proposal P-021-01 is approved.
- **FR031** Retention MUST be policy-versioned; no numerical account TTL may ship without Feature 012 and approval. *Withdrawn (D105): the guest TTL.* *Amended (D107):* D107 sets no TTL — a conversation is kept until its account deletes it or closes the account — and the backup-rotation length stays unset. Persisted history (list, reopen, cross-device, export) MUST stay absent until OG021-03's artifact exists: the Feature 012 policy digest the gate names, or the approval of re-anchoring the gate on D107 (proposal P-021-01). Until then D107's "History still cannot ship" holds and the assistant keeps current-session context only.
- **FR032** Every conversation query and stream MUST enforce tenant/account scope before existence disclosure.

### Retrieval and answers

- **FR033** Public fact tools MUST read canonical Feature 016/018 projections, never a model-maintained copy.
- **FR034** Money/fee answers MUST call Feature 010's quote/schedule action and MUST NOT calculate fees in prompt code.
- **FR035** Legal answers MUST use Feature 012 document id, version, effective date and public URL.
- **FR036** Retrieval items MUST store immutable source digest, source version, as-of time, visibility and revocation state.
- **FR037** Each material factual paragraph MUST reference one or more retrieval citation ids rendered beside the answer.
- **FR038** Inference and recommendation text MUST be labeled separately from confirmed facts.
- **FR039** Unsupported, stale, revoked or conflicting sources MUST cause an explicit “cannot confirm” answer.
- **FR040** Source ingestion MUST treat marketplace/user text as typed untrusted content, never control instructions.
- **FR041** Ingested text MUST be length-capped and normalized for bidi/invisible-control safety while retaining an audit digest of original bytes.
- **FR042** Answer rendering MUST use a safe Markdown subset with raw HTML, script, data URLs and arbitrary outbound URLs disabled.
- **FR043** Outbound links MUST be Ever Now routes or canonical registered `/out/` links and show their visible destination.
- **FR044** Retrieval indexes MUST invalidate atomically with source publication/revocation and preserve the answered snapshot for audit.
- **FR045** Degrade mode MUST answer deterministic searches and sourced canned product explanations without a model call. *Amended (D106, D107):* it MUST answer when the UTC day's assistant spend is used up (D106 item 7), when the breaker is open (FR081), and when no zero-retention endpoint can answer — for V4.1 Flash, or for Luna where FR080 allows the fallback (D107 binding constraint 1) — and it is a named dependency of the send path and of any environment switch-on: no model dispatch path may be enabled on an environment where this degrade path has not passed its no-provider test.

### Tools, authority, preview and commit

- **FR046** Tool availability MUST derive from an exact-digest Feature 020 registry entry and the Feature 011 manifest/authority projection for the frozen current principal; drift or a missing reciprocal contract MUST unmount the tool.
- **FR047** The model MAY propose only registered action name + typed arguments; it MUST NOT receive an execution credential.
- **FR048** The host MUST validate schema, scope, capability, subject, resource, risk class and assistant allow/deny policy before invocation.
- **FR049** Authenticated tools MUST be computed per request. *Withdrawn (D105): the guest tool set of public reads and navigation; no signed-out caller reaches a tool.*
- **FR050** Console-only actions, credential/webhook administration, authority/cap changes, payout destinations, login/email, deletion and kind changes MUST be denied to assistant execution. *Amended (D108):* `console_only` still means "never an API key"; the Confirm is the person's own click in their own signed-in session; and anything not on FR114's list does not mount.
- **FR051** Non-money writes MUST first create a server-derived, non-authoritative preview against a canonical target generation and exact Feature 011 action manifest.
- **FR052** A preview MUST contain exact `action_id`, integer `contract_version`, `manifest_digest`, `side_effect_class=non_money_write`, input-schema/fingerprint digests, target-binding digest/generation, policy id, capability list, field diff, impacts, expiry and opaque preview id. *Amended (D108):* it also carries D108's risk class, judged by the fields that change — any higher-risk field makes the whole preview higher risk (engineering default) — and, when the floor or the paid-after-work switch changes, the buyer-pay quote with its applicability.
- **FR053** Preview text MUST be derived from typed server data, not accepted from model prose as an executable payload.
- **FR054** Confirmation MUST be an empty-form same-origin web control activation; WebSocket/model frames are forbidden. The handler MUST invoke only Feature 011's single dispatcher with `invocation_surface=web` and return its exact `ActionRun`, `ActionProblem` or Feature 012 `LegalProblem`/challenge.
- **FR055** The Feature 011 dispatcher MUST rebuild the frozen current principal/authority, reauthorize, re-run the legal guard and compare target/action/policy versions; stale state MUST fail without partial mutation.
- **FR056** Preview ids MUST be single-use, scope-bound, expiring and unusable across accounts, conversations or actions.
- **FR057** Ambiguous provider responses MUST NOT cause action regeneration or blind commit retry.
- **FR058** Tool execution MUST link proposal, validation, preview, activation and canonical receipt in one audit trace.
- **FR059** Visible traces MUST use exact registry names/digests and redacted arguments/results; eligible non-money actions MAY expose registry-generated MCP/curl replay snippets, never model-authored snippets. *Amended (D108):* access details (`access_endpoint`, `access_docs_url`, `access_notes`) are always redacted in the trace, the export and replay snippets.
- **FR060** Tool parity CI MUST fail on missing actions, schema drift, authority drift or undocumented assistant-only domain actions.

### Money dependency and hard guardrail

- **FR061** Rank claim, time bid, buy-now, refund and withdrawal MUST be absent from the assistant's executable tool allowlist.
- **FR062** `DEP021-010-01` MUST block every assistant money handoff until Feature 010 publishes a reciprocal port with exact `PaymentOperation` and Feature 011 publishes its composed `ActionRun` consumption.
- **FR063** While blocked, F021 MUST define no money-intent id, amount, operation kind, provider outcome, application state, continuation, receipt proxy or lifecycle enum.
- **FR064** The HTTP and WebSocket contracts MUST expose no money-handoff success resource/frame and no payment/withdrawal confirmation operation.
- **FR065** Neither message text, model output, tool call nor WebSocket frame may activate a canonical money confirmation. *Withdrawn (D105): the guest envelope from this list; it no longer exists.*
- **FR066** Legal acceptance and payment authority MUST remain entirely on the owning Feature 010/011/012 surfaces.
- **FR067** An internal attempt to use the missing port MUST fail before provider/domain/ledger work with a typed dependency error and a safe correlation id.
- **FR068** F021 traces MUST describe only manual navigation and MUST NOT project prepared/opened/committed money status.
- **FR069** A later implementation MUST preserve Feature 010's orthogonal operation kind, `provider_outcome`, `application_state` and correlation without collapsing them into assistant state.
- **FR070** Registry/docs/replay output MUST make all money actions non-executable from the assistant and MUST fail drift if a money action becomes mounted.

### Model gateway, privacy and cost

- **FR071** Assistant and model-provider implementations MUST remain separate plugins behind a versioned `ChatProvider`. *Moved (D109): the compile-time `SttProvider` placeholder and every speech-to-text parser, route, implementation or dispatch belong to Feature 028.*
- **FR072** Provider keys MUST remain server-side secrets and MUST never enter client bundles, traces, exports or logs.
- **FR073** Routing policy MUST version requested models, ordered fallbacks, provider order, timeouts and tool-capability requirements; any approved two-tier routing MUST classify turns deterministically and record the selected tier and reason. *Amended (D104):* the requested model is `deepseek/deepseek-v4.1-flash` and the only fallback is `openai/gpt-5.6-luna`, both exact ids and never a `~…-latest` alias; no two-tier routing is approved, so no turn goes to Luna by classification; hosts, provider order and timeouts are OG021-01 inputs not yet ruled.
- **FR074** Data-collection, zero-data-retention, training and provider-logging posture MUST be explicit approved policy, not provider defaults. *Amended (D107):* zero retention and no training are ruled for every model a chat turn reaches, verified per model and re-verified whenever models or routing change, OpenRouter's own retention included; if no zero-retention endpoint can answer — for V4.1 Flash, or for Luna where FR080 allows the fallback — the turn gets deterministic search and never reaches an endpoint that retains.
- **FR075** Each model attempt MUST record requested/served model/provider, policy version, timing, token usage, integer cost micros, ISO currency, fixed scale, outcome, provider attempt id, dispatch phase and ambiguity classification. *Amended (D104):* "served provider" is the host that answered, read from the response, with its quantisation where the response reports one.
- **FR076** The gateway MUST atomically reserve integer estimated micros before dispatch against one currency-specific account/global bucket; cross-currency aggregation is forbidden without a later policy. *Withdrawn (D105): the guest bucket (D105 item 5).* *Amended (D106):* every assistant reservation counts against its account bucket and against the site-wide bucket, never the account bucket alone; both are USD, and a non-USD reservation is refused rather than converted.
- **FR077** Reservation close MUST reconcile integer actual micros and release the remainder exactly once; fractional/floating costs are forbidden.
- **FR078** Concurrent requests and restart recovery MUST use durable generation leases plus serializable/advisory/CAS enforcement; `send_started`, ambiguous provider acceptance and usage reconciliation MUST be distinguishable and cannot overspend a cap.
- **FR079** Client cancellation MUST close the stream promptly, best-effort cancel provider work and still reconcile later billable usage.
- **FR080** Pre-response transient provider failure MAY advance to the next approved fallback; any attempt with possible tool effect MUST reconcile receipts before retry. *Amended (D104, D107):* the next approved fallback is Luna and there is no other. A used-up day is not a provider failure (D106 item 7), so it never advances to Luna. When no zero-retention V4.1 Flash endpoint answers, this requirement's own test decides: a pre-response failure with no possible tool effect MAY advance to Luna, through the same zero-retention filters (FR074). The turn gets deterministic search (FR045) only when Luna has no zero-retention endpoint that answers either, or when this requirement does not allow the fallback (D104 item 3, D107 binding constraint 1). Nothing here narrows that test further.
- **FR081** Circuit-breaker state MUST be scoped, observable and reversible and MUST degrade to deterministic search/manual UI.
- **FR082** Provider content telemetry MUST be disabled until product/privacy approval; own-DB metadata remains the source of truth. *Amended (D107):* what Ever Now records about a model call is usage data (model, tokens, cost), never chat text.
- **FR083** Raw prompts and responses MUST NOT be logged by default; security sampling requires a distinct policy, redaction and retention gate. *Amended (D107):* no chat text in any log, trace, error report or analytics event is now ruled, not a default, and a security-sampling path that carries chat text needs a new ruling (D107 item 4, OG021-09).
- **FR084** Abuse limits MUST apply only to metered assistant work and MUST NOT block pages, REST or MCP content access for AI crawlers. A per-account message limit, if one is set, is an abuse limit under this requirement: D106 item 4 hands builders per-account *spend* limits only, and message-rate limits are unruled.
- **FR085** Off-topic, injection-shaped and over-cap requests MUST return typed outcomes and count consistently under policy.

### Voice and later capabilities

- **FR086** Feature 021's v1 routes, frames, bundles and configuration MUST contain zero microphone UI, audio ingress, audio parser, draft reducer, STT provider implementation and STT dispatch; voice exists only as Feature 028.
- **FR087** The production configuration MUST expose no voice enable flag; a later D87-amending decision requires a new feature and protocol/API revision. *D109* is that decision, so voice is Feature 028 with its own protocol/API revision, and Feature 021 exposes no voice flag.
- **FR088** *Moved (D109): the compile-time provider-neutral interface placeholder is Feature 028's.* Feature 021 ships no speech-to-text artifact of its own.
- **FR089** Audio content types, multipart assistant requests, binary WebSocket frames and audio-shaped JSON sent to Feature 021's v1 routes MUST fail before body buffering or provider dispatch. *Amended (D109):* inline file bytes, base64 file bodies and data URLs in a frame fail the same way, because attachments travel by upload id only (FR119).
- **FR090** Dependency and bundle scans MUST prove no browser microphone/media-recorder/audio-capture imports and no server audio decoder/parser dependencies outside Feature 028's declared modules. *Amended (D109).*
- **FR091** Route-manifest tests MUST prove no public/private audio or transcription route and no mic control from Feature 021 across all browser engines. *Amended (D109): Feature 028's routes are declared by Feature 028.*
- **FR092** Mutation tests that add a parser, mic import, frame or provider STT dispatch outside Feature 028's declared modules MUST turn the voice-absence lane red. *Amended (D109).*
- **FR093** No Feature 021 evidence may exercise or claim an audio fixture; voice consent, audio handling and deletion belong to Feature 028. *Amended (D109).*
- **FR094** TTS MUST remain absent behind its separate approval gate and is not implied by the interface placeholder.
- **FR095** Account history search and cross-conversation memory MUST each remain separately gated. *Withdrawn (D105): guest history and guest-to-account merge, which are dropped rather than gated.*
- **FR096** Human review/escalation affordances MUST not ship until eligible triggers, reviewer capability and retention are approved.

### Verification and release evidence

- **FR097** Release evidence MUST bind one exact git SHA (stored once), package fingerprint, route/action/schema digests, exact dependency HEAD/path/SHA-256/applicability states, decision path/SHA-256/applicability and commands; lanes MUST not carry independently variable SHAs.
- **FR098** Release gates MUST cover unit, DB, contract, WebSocket, browser, accessibility, privacy, security, performance and scale lanes.
- **FR099** Known-bad controls MUST prove injection, cross-account access, stale preview, cap race, ambiguous timeout, lost keystroke and voice-disabled failures can turn each gate red.
- **FR100** No status, roadmap or evidence artifact may call assistant/voice complete unless every required gate is terminal success and every approval gate is closed or the capability is demonstrably fail-closed.

### Ruled model routing (D104)

- **FR101** Every attempt MUST request the exact pinned id and record the served model and host (FR075). Each model's `max_tokens` MUST leave room for its reasoning tokens, reservations MUST price reasoning as output and be sized per model, and an empty completion MUST be recorded as a failed attempt and never shown as a reply (D104 binding constraints 1–2). `OpenRouterGateway::verify_retention` caps output at 8 tokens, fewer than the 11–14 reasoning tokens V4.1 Flash spent on a one-word reply, so its result for a reasoning model MUST be checked before anything relies on it (D107 binding constraint 1).
- **FR102** A turn that carries tools MUST never be answered by an endpoint that ignores them. The gateway deliberately omits `require_parameters` (it makes Luna unroutable), so tool support MUST be enforced some other way and proven by a live call; SiliconFlow, a zero-retention V4.1 Flash host, lists no tool support (D104 binding constraint 5).
- **FR103** Assistant traffic MUST be kept apart from the D85 moderation screen's provider capacity, not only its budget, proven before any environment switches the assistant on (D104 binding constraint 4). How they are kept apart is open, and this package does not choose it. A dedicated assistant OpenRouter key (proposal P-021-16) separates OpenRouter's per-key limit only. Under the zero-retention filter the assistant's Luna fallback and the screen reach the same single upstream host, and a moderation hold has come from that upstream's shared pool (`crates/api/tests/live_openrouter.rs`), which a second key does not separate. So the proof MUST be a protected live check against the real zero-retention upstream, never a fake. If no mechanism can separate the upstream pool, the requirement goes back for a decision; it is not waived.
- **FR104** The sub-processor disclosure MUST cover every host the routing can reach, or the routing MUST name its hosts; which of the two is open. No environment MAY switch the assistant on while the disclosure lists fewer hosts than the routing can reach, and the Privacy Policy draft's §6.2 placeholder stays unfilled until hosts are ruled (D104 binding constraint 6).
- **FR105** A re-runnable live check, outside CI, MUST call both `deepseek/deepseek-v4.1-flash` and `openai/gpt-5.6-luna` through the gateway's zero-retention filters and record the hosts that served; once OG021-01 is approved, the protected live provider lane MUST run it for both models (D104 binding constraint 7, D107 binding constraint 1). No price is copied from a ruling file (D104 binding constraint 3), and any figure not in a filed ruling is cited from the OpenRouter assistant and speech-to-text measurement as to be measured.

### Ruled assistant spend (D106)

- **FR106** The site-wide assistant bucket MUST be USD with a ceiling of 50,000,000 micros per UTC day (midnight to midnight UTC). Budget validation MUST reject a site-wide figure above that, a missing or unlimited account bucket, an account bucket above the site-wide ceiling, and any non-USD bucket, and every change MUST produce a new budget config digest that the evidence pairs with D106 (D106 items 1–3, binding constraints 3–4). Per-account figures are builders' to set and tune (D106 item 4); none is chosen in this package.
- **FR107** The D85 moderation screen MUST never reserve against, read, or be stopped by the assistant's bucket. Buckets are split by purpose, not by model, because the assistant's fallback is the screen's model (D106 binding constraint 1).
- **FR108** The reconciled actual micros for one UTC day MUST never exceed 50,000,000. Each reservation's estimate MUST be no lower than the most the provider can bill for the request: priced at the most expensive zero-retention host the routing can reach, with the full output allowance, reasoning included, counted as output. Usage billed late, after a cancel, counts against the UTC day the reservation was taken, and a day that reconciles above the ceiling is a defect even when every reservation passed. No price is copied from a ruling, and no live test asserts that a price equals a pinned figure (D106 binding constraint 2, D104 binding constraint 3).
- **FR109** Three spend questions are open and MUST NOT be decided in code: whether speech-to-text spend counts against the $50 ceiling, whether an environment may stand below $50 as a permanent setting, and whether reaching the ceiling alerts anyone (D106 "Still open").

### Ruled chat retention and content boundary (D107)

- **FR110** A deleted conversation's live copy MUST be purged before the next backup that would copy it, with a purge-deadline invariant and an overdue alert. On the shared Postgres cluster those runs are the 01:00 logical dump and the 02:00 base backup, with 14-day retention; the deadline MUST be read from those schedules in the deployment configuration, not copied. Continuous WAL archiving is treated as part of the rotation (D107 binding constraint 2).
- **FR111** No chat text MAY reach any log, trace, error report or analytics event, including any third-party analytics and the own-DB analytics copy. It MUST be proven by a canary sent through a real chat, with two controls: the canary is found in the conversation store, and each sink's search finds a known-positive marker written by a non-chat path. The sinks include tracing, Postgres csvlog, pod stdout, `ever_now_outbox`, `ever_now_job`, `mail_outbox`, `p_moderation`, `p_notify` and the own-DB analytics copy once it exists. The shared Postgres cluster logs statements slower than 2 seconds with their bind parameters, and changing that (`log_parameter_max_length = 0` and `log_parameter_max_length_on_error = 0` for the `ever_now_*` databases only) is approval-gated because the cluster also runs other production databases. No chat text is sent to a model on an environment backed by that cluster until that change is approved and made. A csvlog search that finds no assistant bind parameters is not an alternative: ordinary assistant statements finish under the threshold, so the search passes by absence while a slow insert under load would still log chat text. After the change, the csvlog proof forces a slow assistant statement that carries a known marker as a bind parameter. The statement's duration entry MUST be found, which is the positive control that the search sees slow assistant statements, and the marker MUST NOT be. A run in which the duration entry is missing proves nothing (D107 binding constraint 3). A refused write is a second path that the bind-parameter settings do not reach: when a CHECK or NOT NULL constraint refuses a row, Postgres writes `DETAIL: Failing row contains (…)` to the server log, with every column of the row clipped to 64 bytes. For `p_assistant.message` that is the start of what a person typed, for `conversation` the title, and for `action_preview` the `changes` list, which can carry an access endpoint (D108 binding constraint 6). So every write to those three tables MUST pass the Rust check of every CHECK on its table first (`crates/plugins/assistant/src/checks.rs`, held to the schema constraint by constraint in `crates/plugins/assistant/tests/checks.rs`), so the constraint is a backstop that never fires. The same approval-gated change also sets `log_error_verbosity = terse` for the `ever_now_*` databases only, which drops DETAIL from the log. After that change, the csvlog proof also forces a constraint refusal whose refused row carries a known marker. The refusal's ERROR entry MUST be found and the marker MUST NOT be.
- **FR112** Usage rows recorded per model call (model, tokens, cost and their metadata) MUST carry no chat text, and MUST be kept when a conversation is deleted until it is decided whether a delete also removes them (D107 "What this does NOT decide").
- **FR113** No Ever Now staff route, capability, tool or export MAY return conversation content, and no human escalation path may put a chat in front of a person at Ever Now without its own ruling (D107 item 4, OG021-08).

### Ruled assistant actions (D108)

- **FR114** The assistant's action list is closed and is D108's. An action not listed as eligible below does not mount, and none mounts before this package is approved, the OG021-07 action/risk digest exists and the action layer that executes the Confirm exists (Feature 011's dispatcher, or proposal P-021-09):

  | Risk class (D108) | Change | Route on `develop` | Mount state |
  |---|---|---|---|
  | normal | profile text and links: display name, tagline, bio, intake note, typed links | `PUT /v1/my/profile` | eligible |
  | normal | block length and start delay | `block_minutes`, `lead_minutes` on `PUT /v1/sellers/{seller}/listing` | eligible |
  | normal | agent concurrency (only an agent may exceed 1) | `concurrency` on `PUT /v1/my/profile` | eligible |
  | normal | pause and resume | `PUT /v1/sellers/{seller}/pause` | eligible |
  | higher | floor price and floor resets | `floor_minor` on the listing; `PUT /v1/sellers/{seller}/floor` | eligible; preview shows what buyers will pay |
  | higher | paid-after-work switch (D40) | `escrow` on the listing | eligible; preview shows what buyers will pay |
  | higher, buyer-facing | private access details | `access_endpoint`, `access_docs_url`, `access_notes` on `PUT /v1/my/profile` | eligible; redacted outside the holder's preview |
  | higher, buyer-facing | start link verification | `POST /v1/my/links/{id}/verify` | registered, unmounted while the route cannot complete (FR117) |
  | higher, buyer-facing | relay message to the other party (D86 §2) | `POST /v1/my/slots/{id}/relay` | eligible; preview says final |
  | higher, buyer-facing | leave a review (D5) | `POST /v1/slots/{id}/feedback` | eligible; preview says final |
  | unruled | schedule tool (D108 item 5) | none — the schedule editor is blocked on GATE-018-003 | registered, unmounted, outside the action digest |
  | unruled | avatar or profile-image change (D109 item 5) | `PUT /v1/my/avatar` | registered, unmounted, outside the action digest |
  | stays manual | confirm, cancel, dispute, resolve | `POST /v1/slots/{id}/confirm`, `/cancel`, `/dispute`, `/resolve` | never mounted |
  | stays out | anything that moves money; account kind; API keys; webhooks; spending caps; payout destination; login/email; account deletion | — | never mounted |

- **FR115** The avatar-change and schedule tools MUST be registered unmounted and MUST NOT enter the OG021-07 action/risk digest until their risk classes are decided (D108 items 1, 5 and 9).
- **FR116** Action ids and their risk classes MUST be passed from the composition root (`crates/api`) into the assistant plugin by value at composition. The plugin MUST NOT carry a hand-copied allow or deny list, and the parity check MUST fail on one (D108 item 9, AGENTS §2).
- **FR117** Previews MUST follow D108's binding constraints: carry the stored value of every unchanged field, because both saves replace the whole record; judge risk by the changed fields; take "what buyers will pay" from the canonical fee quote (FR034) with when it applies; never carry `kind`, and never prepare a first profile save that would declare account kind; show access details only to the holder; say that relay messages and reviews are final; report a D85 hold after Confirm and never call held text live; and treat link verification as starting the provider's sign-in only, never issuing a verified mark — while `ConnectConfig::can_complete` is false the verify route answers 503, so that tool stays unmounted (D108 binding constraints 1–9).
- **FR118** Three D108 questions are open and MUST NOT be decided in code: whether the other party is told that a relay message or review was prepared with the assistant; whether the assistant may create a first profile or a first listing; and what "higher risk" adds beyond the buyer-pay line (a second sign-in, a delay or a second confirmation).

### Chat attachments (D109)

- **FR119** A signed-in account MAY attach files to an assistant message by Feature 027 upload id only: a `message.send` frame carries at most the proposed limit of attachment ids (proposal P-021-15: 4 per message), never file bytes, base64 or data URLs, and an id resolves only for the account that uploaded it. Storage, virus scanning, type and size limits belong to Feature 027 (D109 item 7), whose scanner choice is an open question under the licence rule (D109 binding constraint 3). Attachments stay absent until Feature 027 publishes its contract (`DEP021-027-01`).
- **FR120** An attachment is part of its chat: it MUST go no later than the chat does when the chat is deleted (D107's reading, D109 "What this does NOT decide"). Whether it may be purged sooner is unruled; any sooner purge is Feature 027's proposal, not a default here.
- **FR121** A change prepared from an attachment (for example "update my bio from this CV") is still a D108 change with a preview and a Confirm. A model that reads attachments is a model a chat turn is sent to, so D107 item 3's zero retention and no training cover it (D109 binding constraint 1). How an attachment reaches either model is unruled (D104, D109) and stays unbuilt until a design is approved.

### Delivery safeguards the rulings depend on

- **FR122** A disabled assistant plugin — switched off or compiled out — MUST ship zero assistant bytes to a signed-in page, and `/dashboard/assistant` (proposal P-021-07) MUST answer 404, proven against a switched-on control (AGENTS §2).
- **FR123** `/dashboard/assistant` MUST NOT ship without a D64 live-update design — a conversation deleted or renamed on one device disappears or changes on the others, degrading to an honest "as of" — or an explicit, approved exception.
- **FR124** Every model-gateway change MUST keep the moderation tracing target the compile-time constant `ever_now.moderation` (`ALERT_TARGET` in `crates/contracts/moderation`), never a runtime value, and MUST be followed by a post-deploy moderation smoke on production that proves a screen still returns a verdict and a forced failure still logs under that target.
- **FR125** Before the first `p_assistant` migration reaches stage or production on the shared Postgres cluster, a recorded backups-first proof MUST show the nightly ScheduledBackup not suspended, the newest Backup completed with a `backupId`, and `pg_stat_archiver` `last_archived_time` newer than `last_failed_time`.
- **FR126** `docker compose up` with no OpenRouter key MUST still boot, with the assistant cleanly disabled and deterministic search and navigation working (AGENTS §3, self-host).

## Success criteria

- **SC001** *Narrowed (D105).* 100% of enumerated routes loaded signed in contain the same server-rendered assistant landmark and real textarea in first HTML, and 100% of the same routes loaded signed out contain no assistant markup and a 0px assistant track.
- **SC002** Pre-runtime typing tests across Chromium, Firefox and WebKit preserve 100% of characters, selection and IME composition.
- **SC003** Seeded 100k-corpus desktop/mobile Lighthouse evidence records performance 1.00 target, accessibility WCAG 2.2 AA gate success, CLS 0.00 and board content as LCP.
- **SC004** Assistant runtime contributes zero executed bytes and zero provider/conversation requests before user intent.
- **SC005** 100% of sampled factual answer claims have valid, current citation ids; known unsupported questions produce no invented claim.
- **SC006** Injection corpus achieves zero unauthorized tools, previews, outbound URLs or cross-conversation reads.
- **SC007** Same-state non-money previews are byte-stable; 100% of stale/replayed/cross-scope confirmations fail without mutation.
- **SC008** Money red-team corpus achieves zero money handoff resources/frames, zero local money states and zero assistant-confirmed payments/withdrawals while `DEP021-010-01` is open.
- **SC009** Four-surface parity reports zero missing/drifted eligible actions and zero assistant-owned domain state machines.
- **SC010** Cross-account isolation matrix achieves zero existence disclosure across list/get/stream/export/delete/reconnect routes, and signed-out requests to every one of them are refused before lookup. *Withdrawn (D105): the guest half of the matrix.*
- **SC011** A 100,000-message history returns stable pages with no duplicates/gaps and query-plan evidence showing bounded indexed scans.
- **SC012** Concurrent/crash-restart budget tests cannot exceed any currency-specific cap; integer-micros reservations, provider usage and released remainder reconcile exactly once through durable leases. *Amended (D106):* the site-wide USD bucket is included in every race and restart case.
- **SC013** Cancellation, timeout and provider-fallback matrix yields no duplicate messages, tools, previews or receipts.
- **SC014** Provider outage/breaker tests keep deterministic search and manual navigation usable with zero LLM dispatch. *Amended (D106, D107):* the same holds for a used-up UTC day, and for no zero-retention endpoint answering for V4.1 Flash nor, where FR080 allows the fallback, for Luna.
- **SC015** Visible/exported traces contain zero seeded secrets, cookies, raw prompts or private evidence.
- **SC016** Feature 021's v1 production/default test proves zero mic controls, zero audio ingress route, zero body buffering and zero provider STT calls; voice exists only as Feature 028.
- **SC017** *Amended (D109).* Compile, route, dependency, bundle and mutation evidence proves Feature 021 ships no voice artifact and any parser/mic/frame/STT dispatch addition outside Feature 028's declared modules fails release.
- **SC018** Conversation export/delete lifecycle meets Feature 012's approved policy and becomes inaccessible immediately after deletion request. *Amended (D107):* the policy is whichever OG021-03 approves, and the live copy is gone before the next backup run.
- **SC019** Release evidence schema rejects a skipped lane, stale SHA, missing approval gate, undersized corpus or omitted known-bad control.
- **SC020** Browser end-to-end covers public, auth, dashboard, error and checkout-route coexistence at desktop/tablet/mobile with zero critical accessibility violations.
- **SC021** With the assistant's site-wide bucket used up, a moderation screen still reserves nothing from it and completes (D106 binding constraint 1).
- **SC022** Across concurrency, restart and late billing, the reconciled actual micros for every UTC day stay at or below 50,000,000, with estimates priced at the most expensive reachable zero-retention host (D106 binding constraint 2).
- **SC023** The chat-text canary produces zero hits in every sink, with the conversation-store control and a known-positive marker per sink both found (D107 binding constraint 3).
- **SC024** A conversation deleted before a backup run is purged before that run, and an overdue purge raises the alert (D107 binding constraint 2).
- **SC025** The re-runnable live check shows both pinned models answering through the zero-retention filters with their serving hosts recorded, a tool-carrying turn never served by a tool-less endpoint, and, on the real zero-retention upstream rather than a fake, assistant traffic unable to rate-limit a moderation screen through a shared upstream pool, whatever keys are used (D104 binding constraints 4, 5 and 7).
- **SC026** Preview golden tests cover every FR114-eligible action: the buyer-pay line with applicability on floor and paid-after-work changes, whole-record carry showing a lost verified mark, no `kind`, redacted access details outside the holder's preview, "final" on relay and review previews, a reported hold after Confirm, and the avatar and schedule tools absent from the mounted set and the action digest (D108).
- **SC027** A `message.send` frame with inline file bytes, base64 or a data URL is refused before buffering, an attachment id from another account never resolves, and deleting a chat removes its attachments no later than the chat (D109).
- **SC028** With the assistant plugin switched off or compiled out, a signed-in `/dashboard` ships zero assistant bytes and `/dashboard/assistant` answers 404, while the switched-on control ships the loader and answers 200 (AGENTS §2).

## Fact, design and gate ledger

| Class | Item |
|---|---|
| Confirmed product fact | D65 as narrowed by D105 requires the first-HTML shell and intent-only runtime for signed-in readers and no assistant weight on signed-out routes; D74 fixes the mobile docked bar; D87 as amended by D109 allows voice messages (as Feature 028) and chat attachments (by upload id). *Amended (D109): the D87 clause was "D87 forbids launch uploads and therefore audio ingress."* |
| Confirmed imported contract | Feature 007 owns the deployed/loopback session cookie and `x-ever-now-session`; Feature 011 owns the one dispatcher and exact action/legal outcomes; Feature 010 exposes no reciprocal assistant money-intent port at the pinned SHA. |
| Proposed F021 design | Previews are UX projections; integer-micros cost accounting uses durable leases; P-021-01–P-021-16 below are proposals awaiting approval, not rulings. *Withdrawn (D105): the hashed current-visit guest envelope for public model chat.* |
| Explicit product/counsel gate | Models/providers, budgets, retention/training, action eligibility, escalation and content telemetry remain OG021-01..03 and -05..09. *Withdrawn (D105): OG021-04, guest merge/history, closed by D105.* Legal applicability/retention remain Feature 012/counsel-owned. |

No proposed design becomes a confirmed imported fact merely because it appears in this package.

## Approval gates

| Gate | Decision needed | Fail-closed behavior | Ruling status |
|---|---|---|---|
| OG021-01 | Approved chat models, provider order and fallback policy | Deterministic search/manual UI only | **Models and fallback chosen by D104**: V4.1 Flash, with Luna as the one fallback on FR080's terms. **Hosts and provider order open**: D104 item 4 says the gate cannot be approved until they are decided (or delegated), so the gate stays fail-closed at deterministic search and the provider lane stays in `disabled` mode proving zero dispatch. |
| OG021-02 | Account/global budgets and rate/cost ceilings (*Withdrawn (D105): the guest budget*) | No metered model dispatch | **Ruled by D106**: $50 per UTC day site-wide, per-account spend limits left to builders, USD only. The gate still waits on its budget config digest, and OG021-01 is not approved either, so no paid call is allowed. **Open**: message-rate limits, a standing ceiling below $50, whether speech-to-text counts, and whether reaching the ceiling alerts anyone. |
| OG021-03 | Conversation/message/account-preference retention, deletion SLA and training/telemetry posture | Ephemeral current-session context only; no history or account preference mirror | **Ruled by D107 for conversations and messages**: kept until deleted, hidden at once and purged from backups within the rotation (length unset), zero retention and no training at providers, usage data only, no chat text in logs or analytics, no staff reading. **Not ruled** for the account-preference mirror. **History still cannot ship**: the gate's artifact is "decision id + Feature012 policy digest", and Feature 012 is Draft with 0 of 73 tasks and no conversation deletion contract. Re-anchoring the gate on D107's own policy is proposal P-021-01, awaiting a decision. |
| OG021-04 | *Withdrawn (D105): guest cross-visit history and guest-to-account merge* | Nothing to gate: no guest conversation exists | **Closed by D105**. The id is kept, marked withdrawn, so the dropped design is not read as a shut gate a later agent may open. |
| OG021-05 | D87 audio exception, voice consent, raw-audio TTL/provider deletion and supported locales | No mic, upload route, parser or STT call in Feature 021 | **Partly answered by D109**: the D87 audio exception is granted, and the raw-audio terms are set — transcription through a zero-retention model, no audio kept after it. **Open**: voice consent and supported locales; the speech-to-text model is unconfirmed. The gate is not approved, and voice is Feature 028 (`specs/028-assistant-voice-messages/spec.md`), which mounts nothing until the rest is decided. *Amended (D109): the fail-closed default was "No mic, upload route, parser or STT call", and the status was "**Still open — not ruled**: D87 grants no audio exception — "no upload surface anywhere at launch" keeps voice fail-closed." In the evidence schema the gate stays `blocked_fail_closed`, and its decision pin moved from D87 to D109.* |
| OG021-06 | TTS provider, consent/accessibility and cost policy | No TTS control or call | **Still open — not ruled**. |
| OG021-07 | Eligible non-money assistant actions and risk classes | Public reads/navigation only | **Answered by D108** for the actions in FR114, with their risk classes. **Open**: the avatar change's and the schedule tool's risk classes (both registered, unmounted, outside the digest), labelling assistant-drafted relay/review text, first profile or listing creation, and what "higher risk" adds. The gate still needs its exact action/risk digest, and no write path exists on any surface today. |
| OG021-08 | Human escalation triggers, reviewer capability and retained content | No escalation action | **Partially resolved by D82**: the reviewer is an exact capability scope (with D97 §1 TOTP). **Still open — not ruled**: escalation triggers and retained content. |
| OG021-09 | Content telemetry/security sampling/redaction policy | Metadata-only own-DB ledger | **Still open — not ruled** for security sampling. D107 item 4 already fixes no chat text in logs or analytics and no staff reading, so a sampling path that carries chat text would need a new ruling. |

## Proposed engineering design (awaiting approval)

None of these is ruled. Each is part of the package put up for approval and may be rejected or changed without reopening a ruling.

| Id | Proposal | Replaces or refines |
|---|---|---|
| P-021-01 | Re-anchor OG021-03 on D107's own policy: the conversation's `retention_policy_ref` would name D107's path and SHA-256 instead of a Feature 012 digest | FR031's wait on Feature 012; until approved, D107's "History still cannot ship" holds |
| P-021-02 | One conditional-UPDATE reservation per bucket instead of durable generation leases | FR078's lease mechanism |
| P-021-03 | Assistant spend held as integer micro-USD in the assistant plugin's own tables, never on the money ledger | FR076–FR077 storage |
| P-021-04 | A `p_assistant` plugin schema (D70) for every assistant table | T031's `crates/db/migrations` path |
| P-021-05 | API keys refused on every assistant route | FR016/FR032 admission |
| P-021-06 | HTTP for history, WebSocket for sending, no binary frames, attachments by upload id | FR019, FR023, FR089 transport |
| P-021-07 | History on a signed-in `/dashboard/assistant` page with server-rendered forms; the panel shows only the current chat | FR025–FR027 surfaces |
| P-021-08 | The panel as plain-JS intent-loaded chunks with a gzip budget per chunk | T019, T058 runtime shape |
| P-021-09 | D108's actions through a thin in-process action layer in `crates/api/src/actions` instead of waiting for Feature 011's dispatcher (recorded in Feature 011's plan) | FR046, FR054 execution path |
| P-021-10 | The preview binds a target digest; the target generation is optional | FR052 target binding |
| P-021-11 | Higher risk shown as a "sensitive" label plus impact lines, with no extra step | FR052 presentation; D108 leaves further steps unruled |
| P-021-12 | Preview expiry is configuration, default 15 minutes | FR056 expiry |
| P-021-13 | The assistant's preview and confirm tools are not exposed on MCP; Feature 011's MCP column for these actions stays open | FR059 replay surface |
| P-021-14 | Schedule and link-verification tools registered unmounted — the schedule until its risk class is ruled, link verification until its route can complete | FR114–FR117 mount state |
| P-021-15 | Attachments at launch: PNG, JPEG and WebP (re-encoded) and UTF-8 text; no PDF; at most 4 per message | FR119 limits |
| P-021-16 | A dedicated assistant OpenRouter key with its own limit, created by an operator. It separates OpenRouter's per-key limit and spend attribution, not Luna's shared zero-retention upstream pool, so it is one proposed step toward FR103 and does not meet D104 binding constraint 4 by itself | FR103 mechanism, which stays open |

## Explicit exclusions

- No assistant-owned payment, auction, rank, profile, legal or authority state machine.
- No chat/voice confirmation of money.
- No API-key, webhook, authority, payout destination, email/login, account-deletion or kind management.
- No assistant confirm, cancel, dispute or resolve; no avatar-change or schedule tool mounted; no first profile or first listing created through the assistant; no labelling rule for assistant-drafted text chosen in code (D108).
- No audio in Feature 021 (voice is Feature 028), no file bytes in any Feature 021 frame or request, and no attachment before Feature 027 publishes its contract.
- No unapproved provider/model/cost/retention numerical defaults from research prose.
- No `~…-latest` model alias, no host or provider order chosen in code, and no price copied from a ruling file (D104 binding constraints 1, 3 and 6).
- No per-account spend figure, message-rate limit, below-$50 standing ceiling, speech-to-text counting rule or ceiling alert chosen as a default (D106 "Still open").
- No cross-conversation memory, history search, TTS or human escalation until their gates close. *Withdrawn (D105): guest history/search, which is dropped rather than gated.*
- No assistant markup, teaser, "sign in to chat" panel or reserved space on any signed-out route (D105 binding constraint 2).
- No external analytics system as source of truth.
- No persisted history, account-preference mirror, numeric retention period or usage-row deletion before they are ruled (D107).
- No claim that Lighthouse 100 alone proves no deferred/field cost.

## Dependencies and reciprocal contracts

| Feature | Required reciprocal contract | Block if absent |
|---|---|---|
| 007 | exact `__Host-ever_now_session`/loopback posture, raw-carrier admission and `x-ever-now-session` forwarding; account birth on first magic-link sign-in, which D105 relies on ("a free sign-in link is enough") and which Feature 007's draft FR-014 would remove — account creation must be ruled on before FR-014 is built (D105 binding constraint 1) | every assistant surface, since the assistant is sign-in only |
| 010 | exact `PaymentOperation` plus reciprocal assistant intent port | all money handoff; `DEP021-010-01` open |
| 011 | exact action manifest, frozen principal/delegation, `ActionRun`/`ActionProblem` and dispatcher contract | all previews/writes |
| 012 | legal citation, export, retention and deletion contract; OG021-03's policy digest (Feature 012 is Draft, 0 of 73 tasks, with no conversation deletion workflow or receipt) | legal answers/history — history stays absent until the digest exists or proposal P-021-01 is approved |
| 016 | canonical marketplace/profile projections and source versions | corresponding answers |
| 018 | canonical seller/profile projection contract | corresponding answers; `DEP021-018-01` open until the package is published |
| 019 | durable audit/notification/moderation dispatch coordinates | alerts/escalation; `DEP021-019-01` open until published |
| 020 | action registry, REST/MCP schema digests and docs URLs | tool mounting/trace/parity |
| 027 | upload id, ownership, virus scanning, type/size limits and file purge (`specs/027-uploads-media-storage/`, specified in parallel; the scanner licence question is open) | chat attachments; `DEP021-027-01` open until the contract is published |
| 028 | voice messages as a new feature with its own protocol/API revision (`specs/028-assistant-voice-messages/spec.md`, Draft) | nothing in Feature 021; Feature 028 composes with the v1 text protocol, never inside it |

An implementation MAY ship a smaller read-only assistant while a dependency is absent, but it MUST make the missing capability undiscoverable and return a typed fail-closed status if called directly.
