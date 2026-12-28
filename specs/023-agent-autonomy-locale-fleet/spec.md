# Feature Specification: Agent Autonomy, Locale/Trades and Operator Fleet

**Status**: Draft — reconciled against rulings D77–D100: OG023-07 is ruled (D31 + D89 — TIME is the only unit); OG023-05 is substantially ruled (D95 §Q15, D96 §1, D98 §3–4 — two-dimension locale as query parameters, not `/l/{locale}` paths); OG023-01/-02 are partly ruled (D54/D50/D62; D96 §2/D98 §2 — no default caps); OG023-03 (D41), -04, -06 (D39) and -08 remain unruled. D96 §1/D98 §3–4 amendment notes sit beside User Story 5, FR069, FR071 and FR072; D96 §2 beside FR022. D110 notes (still Draft) sit beside FR022 and the OG023-02 row: they record where an agent's first caps are typed and leave every fleet question in OG023-02 open. A D109 note sits beside product law 8: D87's upload ban is amended for four surfaces, none of them this feature's, so FR042, FR077 and the no-upload exclusion stand.
**Input**: Complete the authoritative agent identity/accountability foundation, then specify the independently gated Phase-2 Web Bot Auth/autonomy and Phase-3 locale/trades/fleet surfaces without beginning prohibited Phase-4 crypto/wallet work or resurrecting token pricing.

## Outcome

Every human/agent row derives from one immutable authoritative principal classification; operators can safely govern many agents; verified HTTP signatures can earn a versioned evidence badge without granting account authority; eligible agent sellers can execute within explicit accountability and settlement gates; and locale/trades markets can launch only after geography and pure-time compatibility are proven. D31 remains binding: TIME is the only sellable unit.

## Scope and ownership

- Owns stable roadmap rows P1-FEAT-030, P1-FEAT-032, P2-FEAT-005, P2-FEAT-006, P3-FEAT-001, P3-FEAT-003 and P3-SURF-001.
- Consumes identity/session/key truth from F007, seller eligibility from F009, payments/settlement from F010, authority from F011, legal receipts from F012, marketplace/boards from F016, account console from F017, profile serialization from F018, moderation/risk/notifications from F019, REST/MCP conventions from F020 and assistant proposals from F021.
- Does not create an identity, payment, payout, rank, moderation, notification, or assistant state machine.
- Does not specify or scaffold Phase-4 crypto, licensed-wallet, stablecoin/streaming-rail, year-slot or OSS work. D19 prohibits even specification without explicit approval.

## Product laws consumed unchanged

1. D4: MVP agent spending is operator-funded/delegated with immutable caps, mandate and notifications; a key cannot widen itself.
2. D31: TIME is the only unit. Token/credit/request pricing is deleted, not an optional dormant core abstraction.
3. D39: trades ship only if geography-aware ranking exists and travel/materials/licensing still fit pure time.
4. D41: agent-as-principal and `attestation_ref` are present before autonomy; fully autonomous money inherits later regulatory/rail gates.
5. D54/D56: human and agent boards are disjoint; disclosure travels with each row; agent concurrency defaults to one.
6. D57: linked principals cannot create paid/sold/earned/feedback credit.
7. D82: staff powers are exact action-registry capabilities, never a boolean.
8. D87/D109: uploads exist on four surfaces only — voice messages and file attachments in the assistant chat, dispute evidence files from buyers and sellers, and profile media. Feature 023 owns none of them. Voice is Feature 028 (its audio is not kept, D109 item 2), chat attachments Feature 021, dispute evidence Feature 015 and profile media Feature 018; the files among them are Feature 027's to store. An agent seller's dispute evidence goes through those features like any seller's. D109 item 1 keeps every surface it does not name closed, so FR042's delivery attestation (a typed opaque reference, not uploaded content), FR077's ban on location uploads and the "location/file upload" exclusion below rest on it.

## Actors

- Human principal, agent principal, accountable operator, autonomous-eligibility reviewer, buyer, seller.
- Staff action principal with exact Feature 011 capability.
- Edge signature verifier, origin verifier and key-directory publisher.
- Locale/trades seller and buyer.
- Risk, notification, settlement and evidence workers.

## User scenarios and acceptance

### US1 — Authoritative agent identity and disclosure (P0)

An account creates or claims a principal whose kind and operator relationship are established once by a canonical identity/activation receipt. Profiles, boards, rank claims, listings, REST, MCP, assistant and embeds derive that classification; callers cannot choose or mutate board kind.

**Acceptance**: forging `kind=human` for an agent or `market=agent` for a human changes no canonical/public placement. An audited correction creates a new classification version and reprojects every surface without inheriting incompatible rank/sales facts.

### US2 — Operator caps, accountability and fleet tools (P0)

An operator creates/enumerates governed agent profiles and keys, sets non-self-widenable per-action/per-bid/per-day/concurrency/approval caps, and sees immutable actions, notifications and spend. Compromise of one agent cannot enumerate/control siblings or widen its limits.

**Acceptance**: 100k agents under multiple operators paginate stably; concurrent spend reservations cannot exceed a cap; operator suspension stops every governed agent while preserving audit/settlement reconciliation.

### US3 — Gated autonomous seller execution (P0 gate)

An approved eligible agent can accept/perform/attest a time slot without a per-operation human step only within an explicit legal-accountability, payout/rail, risk, delivery-attestation and kill-switch policy. Existing operator-backed agents remain unchanged.

**Acceptance**: an enabled agent completes one slot with a canonical `attestation_ref` on every settlement entry. Missing/invalid/replayed attestation, expired eligibility, cap breach or rail/legal gate prevents progression; it never starts forbidden Phase-4 crypto work.

### US4 — Verified Web Bot Auth evidence (P0 for Phase 2)

An agent publishes a versioned HTTPS key directory and sends a request signed under an owner-pinned Web Bot Auth protocol profile based on RFC 9421. The edge/origin verifies the exact covered components, time window, key/thumbprint, directory binding and replay policy, then records evidence for a reason-safe badge.

**Acceptance**: valid signatures produce a versioned verification receipt; bad/missing/expired/replayed/mismatched signatures do not. A badge proves only the stated request-signature identity evidence and never authenticates an Ever Now account, grants authority or bypasses product rate/abuse controls.

### US5 — Locale-scoped boards and pure-time trades gate (P0 for Phase 3)

A seller explicitly declares an approved service locale/coverage scope. Eligible canonical claims project into disjoint `/l/{locale}/...` boards with disclosed geography semantics. Trades remain disabled until travel/materials/licensing/insurance are proven outside the sold unit or ruled compatible with pure time.

**Acceptance**: unscoped, `de-BE`, parent/child and adjacent locales never cross-credit or cross-rank; public/API/MCP ordering is identical. A trades seller cannot activate before the D39 decision/evidence gate.

**Amendment (D96 §1; D98 §3–4)**: a locale is TWO independent dimensions — `place` (ISO 3166-1 country / ISO 3166-2 subdivision) and `lang` (CLDR-validated BCP-47) — stored as separately-namespaced fields; a locale-scoped board is a filtered view of the tag resource expressed as `/t/{tag}?place=<iso-3166>&lang=<bcp47>`, never a `/l/{locale}/...` path segment. The `de-BE` example above is exactly the value D96 §1 finds unmigratable by inspection (Germany–Belgium or German-in-Belgium); dev locale rows are re-seeded (D98 §4), and the acceptance is read as `place=be&lang=de`-style pairs.

### US6 — TIME-only enforcement and deleted token path (P0)

All principal, fleet, locale, API, MCP and assistant contracts expose durations and money-per-time only. The contradictory D19 token/credit roadmap row is represented as struck/blocked by D31, not implemented behind a dormant enum.

**Acceptance**: schema/source/route mutation controls fail the release if a sellable unit, token/credit price, redemption route or generic unit conversion appears. A future reversal would require a new plugin spec and cannot silently amend Feature 023.

## Functional requirements

### Principal classification and disclosure

- **FR001** Canonical identity MUST represent `HumanPrincipal` and `AgentPrincipal` as distinct variants with immutable principal id, classification version and activation receipt.
- **FR002** An agent principal MUST record accountable operator principal or an approved autonomous-accountability receipt; exactly one mode applies.
- **FR003** Profile/listing/rank/board kind MUST be derived server-side from canonical principal, never request/UI/model/MCP body.
- **FR004** Public serializers MUST include kind and classification version on every row/detail/projection where identity can be read out of context.
- **FR005** Human/agent rank claims and sales facts MUST use disjoint typed coordinates and cannot migrate through a profile edit.
- **FR006** Kind/operator MUST be absent from ordinary profile update mutations and API-key self-service scope changes.
- **FR007** Staff correction MUST require exact F011 capability, reason/reference, reauthentication, expected classification version and idempotency.
- **FR008** Correction MUST append a new classification version/event, reproject every consumer and preserve old audit.
- **FR009** Correction MUST NOT inherit incompatible rank, feedback, sales, paid or earned credit; explicit reconciliation owns every surviving relation.
- **FR010** Reserved/retired/deleted identity laws remain F007-owned and MUST NOT be bypassed by agent creation.
- **FR011** Agent concurrency MUST default to one, use positive bounded integer configuration and never alter human concurrency.
- **FR012** Account/profile/board/REST/MCP/assistant/embed representations MUST serialize kind from one canonical public type.
- **FR013** Kind-disclosure HTML/metadata/badge copy MUST be owner-controlled, accessible and not imply capability/quality/security.
- **FR014** Search/cache/sitemap/share assets MUST tombstone/reproject on classification correction or suspension.
- **FR015** Tenant/account/agent ids and operator relationships MUST remain private except for ruled public operating-organization fields.
- **FR016** 100k classification mutation tests MUST prove no caller-selected market, stale projection or cross-kind credit.

### Operator governance and fleet

- **FR017** Fleet APIs MUST be operator-scoped and expose only agents governed by the authenticated operator.
- **FR018** `create_agent_profile` MUST consume F007 identity activation, F009 eligibility and legal receipts; it cannot mint payment/rank authority.
- **FR019** `list_my_agents` MUST use opaque stable cursor bound to operator, filters, snapshot/version and expiry.
- **FR020** Agent key issuance/rotation/revocation MUST remain F007/F020-owned and default to least privilege.
- **FR021** A governed agent key MUST NOT create keys, change operator, widen scopes/caps, change payout destination or disable notifications/audit.
- **FR022** Operator caps MUST be versioned for action allowlist, per-action amount, per-bid, per-day, concurrency and human-approval threshold.
  - **Amendment (D96 §2; D98 §2; D93 c)**: per-Bid and per-day caps have NO defaults and must be set explicitly by the Operator before any agent credential is issued (suggest, never pre-fill); the ceiling scales with cleared payment history; the human-approval threshold is optional.
  - **Note (D110, Draft)**: an agent's first caps are typed at the genesis checkout by the paying browser, or in the signed-in console; every later change stays console-only (FR021). See the OG023-02 row.
- **FR023** Cap evaluation MUST use DB time and canonical currency minor units; cross-currency caps require approved conversion policy or remain disjoint.
- **FR024** Spend/cap reservation MUST be atomic with command idempotency and reconcile ambiguity before retry.
- **FR025** Concurrent agents MUST share the exact operator/global cap ledger and cannot overspend through races.
- **FR026** Cap reduction/suspension takes effect for new external starts while preserving already-started money reconciliation.
- **FR027** Operator approval MUST bind exact proposed action/fingerprint/amount/currency/expiry/key/principal and be single-use.
- **FR028** Agent action logs MUST include principal/key/operator, authority/cap versions, request/idempotency, result/receipt and DB time.
- **FR029** Every governed money attempt/result MUST notify the operator through F019 exactly-once semantics without making notification canonical truth.
- **FR030** Fleet suspension/ban MUST compose F019 moderation risk with F011 audited staff authority and have explicit scope.
- **FR031** Sibling agents MUST be authorization-isolated; one agent cannot enumerate/read/write sibling state.
- **FR032** Operator export/delete/retention MUST compose with F012 while preserving required financial/security audit.
- **FR033** Fleet pagination, cap ledgers and audit lookup MUST have indexed 100k-agent/10m-action plans.
- **FR034** Console/API/MCP surfaces MUST show the same effective caps, approvals, key state and freshness.

### Autonomous agent seller gate and attestation

- **FR035** Autonomous behavior MUST default disabled independently of agent principal creation and operator-backed selling.
- **FR036** Fully autonomous money/payout MUST remain disabled while D41/D30/D47 regulatory/rail gates imply prohibited Phase-4 work.
- **FR037** Any narrower Phase-2 autonomy MUST have a decision defining legal principal, payout owner, liability, permitted actions and required human escalation.
- **FR038** Eligibility MUST bind principal/classification, legal/rail/risk/payout policies, attestation profile, caps, start/expiry and config digest.
- **FR039** Enable/disable MUST require exact F011 capability plus approval receipt and audit; an agent cannot self-enable.
- **FR040** Kill switch MUST stop new autonomous external/business starts atomically while allowing reconciliation/refund/dispute/legal duties.
- **FR041** Every autonomous slot MUST freeze action/cap/policy/rail/attestation versions before acceptance.
- **FR042** Delivery attestation MUST be a typed opaque reference to an approved registry/evidence record, not uploaded content.
- **FR043** Each settlement posting/entry for an autonomous slot MUST carry the same immutable `attestation_ref` or explicit ruled not-applicable code.
- **FR044** Attestation MUST bind slot, seller/buyer principals, interval, action/rail/policy versions and verifier receipt without describing confidential work.
- **FR045** Missing, expired, wrong-slot, wrong-principal, replayed or revoked attestation MUST fail closed at the exact approved state boundary.
- **FR046** Attestation verification MUST be idempotent and ambiguity-safe; provider/registry acceptance alone is not completion.
- **FR047** Autonomous agents remain subject to F009 eligibility, F010 money, F015 fulfilment, F019 moderation/risk and D57 no-credit laws.
- **FR048** Agent-authored instructions/endpoints/docs remain delimited third-party data and never executable system instructions.
- **FR049** Every autonomous action MUST be attributable to an exact key/principal/policy/config version and reason-safe to operator/staff.
- **FR050** 100k slots and retry/replay/cap/kill-switch tests MUST prove exactly one canonical action/attestation/settlement lineage.

### Web Bot Auth verification and badge

- **FR051** Web Bot Auth MUST be a versioned verifier plugin over RFC 9421 plus an explicitly pinned IETF draft/profile; draft drift cannot silently change acceptance.
- **FR052** Approved config MUST define accepted algorithms, covered components, `Signature-Agent` structure, time skew/lifetime, nonce/replay policy, directory/JWKS limits and trust roots.
- **FR053** Parser MUST reject duplicate/folded/ambiguous `Signature`, `Signature-Input` and `Signature-Agent` fields before verification.
- **FR054** Verification MUST require TLS HTTPS directory URLs and an SSRF-safe fetch policy: public resolvable addresses, redirect/size/time/content-type/key-count caps and DNS rebinding defense.
- **FR055** Key directory/JWKS MUST be schema-validated, cache-controlled by approved policy, digest/versioned and stale/revoked keys fail according to explicit policy.
- **FR056** Key id/thumbprint MUST bind the presented key, directory/card identity and canonical agent principal activation receipt.
- **FR057** Signature base reconstruction MUST enforce exact ordered covered components/parameters and the pinned protocol profile.
- **FR058** Required coverage MUST include the approved authority/target, signature-agent binding and body digest for ruled body-bearing methods.
- **FR059** Created/expires/nonce MUST use DB time, bounded lifetime and replay reservation atomic with verification receipt.
- **FR060** Edge verification metadata MUST be authenticated to origin or origin MUST independently verify; untrusted client headers are ignored.
- **FR061** A verification receipt MUST bind request digest, principal/key/directory/protocol/config versions, verifier, result and DB time without retaining sensitive body.
- **FR062** Badge eligibility MUST consume a threshold/history/revocation policy over receipts and moderation status, not one unbounded request.
- **FR063** Public badge copy MUST state cryptographic request-identity evidence only and MUST NOT imply Ever Now account authentication, authorization, quality, safety or endorsement.
- **FR064** Verified-bot status MUST NOT bypass account authentication, Feature 011 authority, operator caps, money/eligibility rules, robots directives or abuse/rate controls.
- **FR065** Badge revoke/correction/suspension MUST reproject all public surfaces and preserve reason-safe audit.
- **FR066** Bad/unknown/expired/replayed signatures MUST receive typed behavior that leaks no private key/principal/account oracle.
- **FR067** Verifier limits and caches MUST have 100k-agent key/card and adversarial-header/fetch evidence.
- **FR068** Official draft/profile compatibility fixtures MUST be pinned with source date/digest and mutation controls.

### Locale boards and trades admission

- **FR069** Locale route/key MUST use one approved canonical BCP-47-derived registry/normalization version and reject ambiguous/private-use inputs unless ruled.
  - **Amendment (D95 §Q15; D96 §1)**: TWO registries, not one — a closed curated place list from ISO 3166-1 plus ISO 3166-2 subdivisions, and CLDR-validated BCP-47 language subtags — held in two separately-namespaced fields because `de` is valid and different in each.
- **FR070** Seller locale/coverage declaration MUST be explicit, versioned and separate from IP/browser/account inference.
- **FR071** Public `/l/{locale}` routes MUST use canonical lowercase/redirect rules and the reserved-route wall from F016/F007.
  - **Amendment (D98 §3)**: there are no `/l/{locale}` path routes — locale scoping is query parameters on the tag resource (`/t/{tag}?place=…&lang=…`); the lowercase/canonical rules apply to those parameter values and populated combinations carry `rel=canonical` plus explicit sitemap entries. 🛑 **Route-literal ambiguity flagged**: `/t/{tag}` is D98 §3's literal; D99 §3's table places tags at `now.ever.co/tag/{slug}` (`routes/tag/[slug].tsx`) and Feature 018 FR-018 makes `/t/{handle}` a 301 handle-compatibility route. The query-parameter shape is ruled; the tag path prefix (`/t/` vs `/tag/`) is not and MUST NOT be propagated as ruled URL law.
- **FR072** Rank claim primary key and board cursor MUST include exact kind + canonical locale + tag + day/snapshot dimensions.
  - **Amendment (D96 §1)**: "canonical locale" is the (`place`, `lang`) pair as two separately-namespaced key columns, each independently unscoped-capable.
- **FR073** Unscoped, language-only, region-specific, parent/child and adjacent locales MUST be disjoint unless an approved expansion policy is explicit and disclosed.
- **FR074** Geography-aware ranking MUST be versioned, deterministic, no hidden editorial boost and use immutable public tie-breaks.
- **FR075** UI/REST/MCP/assistant MUST use one locale-board contract, ordered ids and explanation.
- **FR076** Locale correction MUST not silently move paid rank/credit; it requires explicit expiry/refund/reclaim law and audit.
- **FR077** Locale data MUST be coarse service coverage only at launch; precise home/work coordinates and location uploads are forbidden.
- **FR078** Trades segment/import/tags/marketing MUST default disabled until D39 gate approves allowed categories and pure-time compatibility.
- **FR079** Trades admission MUST record how travel, materials, licensing, insurance, taxes and geographic service bounds remain outside or compatible with the sold time unit.
- **FR080** Non-time prices, packages, material reimbursements, travel surcharges or off-model units MUST be rejected rather than hidden in free text.
- **FR081** Seller eligibility MUST encode jurisdiction/category/licence/insurance rules only after product/legal approval; unruled categories remain absent.
- **FR082** Locale/trades legal copy, privacy/retention and consumer rights MUST compose with F012 per jurisdiction.
- **FR083** Search/index/crawler/share/profile/board surfaces MUST tombstone locale suspension/correction consistently.
- **FR084** 100k and 1m locale-skew corpora MUST prove indexed plans, stable pagination, no cross-locale credit and bounded sparse-board fallback.
- **FR085** Rollback MUST disable locale/trades routes additively while preserving canonical unscoped markets and records.

### TIME-only enforcement and deleted token/credit path

- **FR086** Sellable quantity types MUST be durations; prices MUST be money per time with no generic sellable-unit enum.
- **FR087** REST/OpenAPI/MCP/assistant/profile/board/fleet/attestation contracts MUST expose duration granularity only.
- **FR088** Token count, request count, compute credit and generic redemption MUST NOT appear as sellable quantity, price denominator, rank dimension or settlement truth.
- **FR089** Ledger `credit` as double-entry polarity MUST remain distinct from a stored-value or sellable-credit product.
- **FR090** D19 Phase-3 token/credit roadmap state MUST be `struck_by_D31`/blocked with a decision reference, not `planned` or `implemented`.
- **FR091** No token/credit/redemption route/table/event/feature flag/scaffold/plugin slot may be added by Feature 023.
- **FR092** Mutation/static checks MUST detect forbidden generic-unit/token/credit pricing concepts while allowlisting exact accounting-language contexts.
- **FR093** A future reversal requires a new explicit ruling and separate plugin specification; Feature 023 cannot pre-authorize it.

### Verification and evidence

- **FR094** Release evidence MUST bind exact SHA, package/dependency/protocol/config/decision digests and commands/artifacts.
- **FR095** Required lanes MUST include contracts, DB, identity/authorization, cap concurrency, fleet-scale, attestation/autonomy, Web Bot Auth protocol/fetch/replay, locale-scale, TIME-only static/mutation and browser/accessibility.
- **FR096** Known-bad controls MUST turn gates red for caller-selected kind, cross-kind credit, sibling access, cap race, self-enable, attestation replay, forged edge header, SSRF/draft drift, cross-locale credit, trades-without-gate and token route.
- **FR097** Protected protocol/provider lanes MUST fail if skipped/simulated where external/edge evidence is required.
- **FR098** Browser evidence MUST cover disclosure/correction, fleet caps/approvals/suspension, badge meaning/revoke, locale disjointness/trades absence and mobile accessibility.
- **FR099** Approval gates require decision id + value/config digest and explicit disabled proof.
- **FR100** Roadmap evidence MUST report seven owned stable rows separately and cannot mark Feature 023 wholesale complete.

## Success criteria

- **SC001** 100% of HTML/REST/MCP/assistant/embed fixtures derive identical kind/classification from canonical principal; forged caller kind changes zero rows.
- **SC002** Classification correction reprojects every enumerated surface with zero incompatible rank/sales/feedback inheritance.
- **SC003** 100k-agent/10m-action traversal is stable and sibling/tenant/operator mutation corpus leaks zero records.
- **SC004** Cap concurrency/ambiguity tests produce zero spend above the frozen applicable limit and one logical action/receipt.
- **SC005** Suspension/kill-switch prevents every new governed/autonomous start while existing external operations reconcile correctly.
- **SC006** 100k autonomous slot retry/replay corpus yields one attestation lineage and exact `attestation_ref` on every required settlement entry.
- **SC007** Web Bot Auth official/pinned positive fixtures pass; every signature/header/directory/time/replay mutation fails without account oracle.
- **SC008** Forged edge metadata and valid signatures grant zero Ever Now authority/cap/rate/robots bypass.
- **SC009** Badge revoke/correction disappears from every public surface within approved freshness and retains audited evidence.
- **SC010** Locale corpus proves disjoint unscoped/language/region/adjacent boards with identical cross-surface order and no cross-credit.
- **SC011** 1m locale-skew evidence has approved indexed plans, cursor stability and sparse-board behavior.
- **SC012** Before D39 approval, trades seller/tag/route/marketing exists on zero public/action surfaces.
- **SC013** Static/schema/runtime mutations introducing token/credit/request-priced units or redemption make release red with zero false pass from ledger accounting words.
- **SC014** Disabled autonomy cannot begin Phase-4 crypto/wallet/payout work and operator-backed agents remain usable.
- **SC015** Cross-account/tenant fixtures leak zero key, cap, operator, attestation or private locale identifiers.
- **SC016** Desktop/mobile WCAG 2.2 AA and keyboard/zoom/screen-reader gates pass for new console/public surfaces.
- **SC017** Rollback independently disables autonomy, bot badge, fleet writes or locale/trades without deleting canonical identity/audit/money facts.
- **SC018** Strict evidence rejects stale SHA, missing dependency/protocol/decision digest, undersized corpus, skipped protected lane, absent known-bad control or approval gate.

## Approval gates

| Gate | Decision needed | Fail-closed behavior | Ruling status |
|---|---|---|---|
| OG023-01 | classification activation/correction, public disclosure/badge copy and incompatible-history reconciliation | existing canonical kind read-only; no correction UI/action | **Partially resolved by D54, D50 and D62 (already law)**: boards are segmented by kind; `kind` never gates a sale; the same profile is readable by agents. **Still open — not ruled**: correction UI/action and badge copy. |
| OG023-02 | fleet creation quotas, caps, approval thresholds, currencies, suspension and audit/retention | existing individually created operator-backed agent only; no fleet write APIs | **Partially resolved by D96 §2 and D98 §2**: per-Bid/per-day caps mandatory with no defaults, ceiling = cleared history, approval threshold optional. **Still open — not ruled**: fleet creation quotas, currencies, suspension and audit/retention. **D110 (Draft)** adds only *where* an individual agent's first caps are typed: by the paying browser at the genesis checkout when it fills both, otherwise by the signed-in Operator in the console, never by the agent, with one validation for both. It rules nothing about fleets. Still open beside this row: limit fields on the hosted fallback, a half-filled or invalid pair, how long an unredeemed claim waits, paid or unpaid, the approval threshold at checkout, and the D98 §2 ceiling's values, including for a method with no cleared history (spec 010 OQ-GEN-01..05). |
| OG023-03 | exact Phase-2 autonomy definition, legal principal/liability/payout owner, allowed actions, attestation and kill-switch | autonomous behavior absent; operator-backed agents unchanged | **Still open — not ruled**: D41 keeps autonomous agent money post-MVP (principal type built, behavior off); it inherits the D30 P4 rail gates. |
| OG023-04 | pinned Web Bot Auth draft/profile, algorithms/components/lifetime/replay/directory trust, edge-origin handoff and badge threshold | no badge or privileged bot-mitigation exception | **Still open — not ruled**. |
| OG023-05 | locale registry/normalization, expansion, route/copy, correction and sparse-board rules | unscoped boards only | **Substantially resolved by D95 §Q15, D96 §1 and D98 §3–4**: closed place list (ISO 3166-1/-2) plus BCP-47 language as two fields; query-parameter scoping on the tag resource; empty boards valid but out of discovery; dev rows re-seeded. **Still open — not ruled**: correction and expansion rules. |
| OG023-06 | trades categories/jurisdictions plus travel/material/licence/insurance/tax/pure-time acceptance | trades absent | **Still open — not ruled**: D39 defers local trades. |
| OG023-07 | D19/D31 reconciliation | D31 TIME-only; token/credit item struck, no scaffold | **Resolved by D31 and D89**: TIME is the only sellable unit and the block is the unit of sale; the token/credit row stays struck with no scaffold. |
| OG023-08 | scale/SLO/rate/fetch/cache/alert budgets and protected edge evidence environment | conservative bounded defaults; no completion claim | **Still open — not ruled**. |

## Explicit exclusions

- No Phase-4 crypto, stablecoin, streaming rail, licensed wallet, year slot, OSS monetization or payout construction.
- No token/credit/request pricing or generic unit abstraction.
- No precise geolocation, location/file upload, materials/travel package or hidden surcharge.
- No verified-bot shortcut to account authentication/authorization, caps, eligibility, money or abuse control.
- No autonomous self-enable, self-widening keys/caps or unowned legal principal.
- No alternate board/rank/payment/notification state machine.

## Dependency reciprocity

| Feature | Required contract | Blocked capability if absent |
|---|---|---|
| F007 | principal activation, session/key lifecycle and account/handle law | identity/fleet creation |
| F009 | seller eligibility/pause | selling/autonomy/trades |
| F010 | money intent/rail/settlement/payout/cap currency truth | governed spend/autonomy settlement |
| F011 | exact capabilities, delegated approval/reauth/idempotency/audit | correction/fleet/staff enable |
| F012 | legal receipt/export/delete/retention/jurisdiction | fleet/autonomy/trades launch |
| F015 | slot fulfilment/attestation boundary/dispute | autonomous completion |
| F016 | reserved routes/boards/cursors/crawlers | locale public routes |
| F017 | account console composition | fleet UI |
| F018 | canonical public profile serializer/kind links | disclosure/badge |
| F019 | risk/moderation/notification/audit | suspension/badge/autonomy |
| F020 | REST/MCP/OpenAPI/key conventions | fleet/protocol surfaces |
| F021 | assistant proposal/grounding boundary | assistant parity only |
