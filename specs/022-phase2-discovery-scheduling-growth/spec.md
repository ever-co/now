# Feature Specification: Phase 2 Discovery, Scheduling and Growth

**Status**: Draft — reconciled against rulings D77–D100: this spec already consumes D95–D98 (additive re-claims, two-dimension locale, query-parameter scoping, TOTP for scope holders); OG022-04 (D74 §2.13) and OG022-06 (D30/D72 §2.1/D47/D66) are partly ruled, OG022-02 stays open by design (D61/D60/D38), OG022-01/-03/-05/-07/-08 remain unruled; implementation remains open
**Input**: Deliver Phase 2 search, private seeded-record claiming, Google Calendar free/busy, Overall ranking, referrals and corridor-safe second-gateway enablement without changing Phase 1 truth.

## Outcome

Ever Now expands discovery and growth while preserving Phase 1 money, identity, rank, profile and time-sale truth. Search is a privacy-filtered versioned projection, not a second profile database. External calendars use bounded Google FreeBusy polling to subtract busy time from canonical schedule guidance without reading or importing Event resources. Seeded real-world records remain completely private until exact D38/D60/D61 activation proof exists. D74 Overall is the seller's best eligible tag rank, stated on the page; it is not a composite score. Referral credit is a reversible Feature-010 accounting fact posted only from an ruled settled trigger. A second payment gateway appears only after Feature 010 owns and proves the complete protected real-rail matrix.

## Scope and ownership

This package owns search projection/indexing/query behavior, seeded-record lifecycle and claim orchestration, the Google Calendar FreeBusy polling adapter, the D74 best-tag-rank Overall read projection, referral attribution orchestration, and Phase-2 gateway/corridor presentation gates.

It does **not** own account/session identity (Feature 007), seller activation (009), money/provider truth (010), authority (011), legal/retention documents (012), purchased-time truth (015), public route/board law (016), profile/manual schedule truth (018), notifications/moderation (019), or REST/MCP/SDK transport (020). It consumes their versioned receipts and fails closed on drift.

## Product laws consumed unchanged

- D24: performance evidence uses a realistic 100k+ corpus; Feature 022 adds 1m search/reindex proof.
- D30: rail plurality is P2 behind one provider-neutral PaymentRail contract; no provider concepts leak.
- D38/D60/D61: Phase-2 seeding is private until activated; identity proof + paid rank make public, KYC gates payout; expiry/suppression and two-email separation bind. Humans are invite-first and public figures are permanently excluded.
- D48/D54/D56/D74: paid-rank daily boards remain default; D74 supersedes D56's proposed composite and defines Overall as the seller's best eligible tag rank, stated on the page.
- D57: linked-account sales pay normally but contribute zero board sales credit unless an audited appeal restores it.
- D64: search/availability changes publish committed projections through canonical realtime/outbox paths.
- D65/D74: every new route consumes the server-rendered assistant shell contract; WCAG 2.2 AA and cookieless/own-DB analytics rules continue.
- D88: retired handles are reason-free 410 and sitemap-omitted; staff release is distinct authority and a later holder inherits no identity, history, rank, sales, feedback or verification.
- D81: legal/versioned notices are repository-controlled. This feature introduces no file upload surface; D109's four upload surfaces (Feature 027) are not among its own.
- D82/D97: no staff boolean may enable, claim, object, delete or activate a seed. Any future staff operation is a separately scoped, audited capability and a scope-holding account requires enrolled TOTP plus the shorter privileged session.
- D95: a paid-rank re-claim charges only its increment. Seed activation consumes one exact settled Feature-006 rank-claim generation; Feature 022 never reconstructs the standing amount, charges a full total, or treats an account-wide “rank paid” flag as proof.
- D96/D98: place and language are independent public coordinates. Canonical filtered tag views use `/t/{tag}?place=<iso-3166>&lang=<bcp47>`; empty combinations remain valid pages but are absent from discovery/sitemaps, while populated combinations carry `rel=canonical` and explicit query-string sitemap entries. 🛑 Route-literal caveat: `/t/{tag}` is D98 §3's literal; D99 §3 places tags at `/tag/{slug}` and 018 FR-018 reserves `/t/{handle}` as a handle 301 — the query-parameter shape is ruled, the `/t/` vs `/tag/` prefix is not.
- D77: Stripe Connect Express is the sole live outward-money rail. The facilitated implementation remains built but permanently refuses every outward call with its named mode; Feature 022 cannot present or enable it.
- D89: every MVP sale is a whole block with no unused-time refund. Feature 022 cannot introduce `pricing_mode`, per-minute/metered settlement or partial-unused refund copy/state.
- D78-D88/D90-D94 provider, refusal, evidence, settlement, payout and scarce-handle laws remain owned by their source features. Seed activation cannot create a provider operation, upload/fetch/preview surface, payout fact or handle exception.

## Actors

- **Searcher**: guest or authenticated caller using web/REST/MCP through Feature 020.
- **Seller**: owns the canonical profile/manual schedule and may connect selected calendars.
- **Seeded subject/claimant**: person/entity described by a private imported record exercising claim/delete rights.
- **Referrer/referred principal**: authenticated, non-self-linked participants in an eligible growth program.
- **Operator**: accountable principal authorizing integrations/corridors under Feature 011.
- **Release verifier**: proves privacy, math, scale, provider and browser gates at one exact SHA.

## User scenarios and acceptance

### US1 — Correct, privacy-safe search (P0)

A visitor searches profiles/tags by query, independent optional place and language, market kind and availability. Results contain only public canonical projection fields, stable source/as-of metadata and deterministic order. Deletion, suspension, retired handles and quarantine propagate within the approved freshness budget and cannot remain discoverable.

**Acceptance**

1. Same snapshot/query/filters/cursor returns the same ordered ids and next cursor.
2. Exact filters are applied before pagination; hidden/private/seeded-unactivated fields never reach the index/result/log.
3. A projection correction/revocation produces an indexed tombstone and purges query/cache/suggestion paths.
4. Search backend outage falls back to bounded canonical database search or explicit unavailability, never stale-private leakage.
5. 100k and 1m corpora show bounded indexed plans, cursor stability and measured reindex/deletion lag.

### US2 — Private seeded record claim (P0)

Only after OG022-02, OG022-07 and OG022-08 are approved may an eligible Phase-2 source create a private record. Before then there is no real personal-data import, notice worker, claim/object/delete route or capability issuance. An approved record remains absent from every public surface. A factual Article 14 notice may offer claim/delete/object rights; marketing is a separate message sent only under an approved lawful basis. Claim requires source-appropriate control proof. Public activation occurs only for one seed after exact typed F006/F009/F012 receipts and canonical F007 authority match the same account, subject, proof, rank identity and generation; KYC remains at first payout.

**Acceptance**

1. Unclaimed/partially claimed records are absent from HTML, sitemap, robots-discoverable URLs, search, board, API, MCP, assistant, share/OG and analytics dimensions.
2. Seeded records have no rate, sold/earned/verified/quality/payment claims and cannot reserve a public handle against an organic paid claimant without approved law.
3. Claim/delete/object capabilities and F007 continuations are distinct-purpose, record/recipient/generation-bound, expiring, replay-safe and linked to the immutable source record; login, body identity, staff or another purpose cannot substitute.
4. The earlier of 12 months from creation or 90 days after notice (config values from D60) expires the record and writes a permanent suppression entry.
5. Claim/delete/object notice and optional marketing are separate workflows/templates/legal bases. Retry reuses one dedupe/idempotency identity, provider ambiguity is not delivery, and only a provider-confirmed Article 14 receipt starts the 90-day clock.
6. Activation consumes one exact D95 additive rank-claim generation for one seed, emits one event, and cannot publish every record claimed by an account or synthesize a paid timestamp from caller input.
7. The resulting public projection uses independent canonical place and language coordinates; neither can be inferred from the other's value, and only populated query-parameter combinations enter discovery/sitemaps.

### US3 — Calendar-constrained availability (P0)

A seller connects Google Calendar only when choosing the feature, selects calendars, and grants the narrow approved free/busy scope. Ever Now never calls Events list/watch and stores no event titles, descriptions, attendees or locations. Bounded periodic FreeBusy queries produce busy intervals that overlay Feature 018 manual guidance. Disconnect, revocation, expired polling lease or provider outage yields an explicit stale/lost-connection status and a conservative ruled fallback; purchased-time truth remains Feature 015-owned.

**Acceptance**

1. OAuth state/redirect/granted-scope/account binding is verified; tokens are encrypted/rotatable/revocable and never exposed.
2. Only selected-calendar busy intervals plus minimal provenance/as-of are retained.
3. DST gaps/folds, all-day/multi-day overlaps and calendar union subtraction match canonical timezone/slot rules.
4. Poll generations are idempotent, jittered and bounded by selected calendars/query window; no webhook, watch channel or incremental Event sync token exists.
5. Manual schedule remains usable after disconnect/outage, with visible freshness and no silent overbooking under approved fallback policy.

### US4 — D74 Overall as best tag rank (P0 for Phase 2)

A user selects Overall on a kind/place/language board. Each seller is represented by the best current eligible tag-rank position in that exact kind/place/language/market/day scope. The page states this definition. No sales, hours, earnings, search, click, seeded, staff or editorial input affects Overall.

**Acceptance**

1. Every row names the winning tag, tag-rank claim/snapshot version, rank position and as-of instant.
2. The best position is the minimum eligible rank position; equal positions tie by immutable tag id then immutable public subject id.
3. Retired/released handles, stale/ineligible claims and D88 prior-holder facts cannot carry into the snapshot.
4. Human/agent, independent place, independent language, market and board-day coordinates remain disjoint; `place=de` and `lang=de` cannot collide.
5. Paid rank remains default; Overall is absent until OG022-04 approves placement/disclosure and the exact F006/F016 inputs are available.

### US5 — Referral credit from settled truth (P0)

An authenticated referrer shares a signed referral. Attribution is captured without third-party cookies. Credit is posted once only after the approved settled trigger, then reversed/expired according to canonical refund/chargeback/legal/accounting truth. Self/linked/ring abuse never creates credit.

**Acceptance**

1. Referral codes contain no PII and bind program/version/referrer with rotation/revocation/expiry.
2. Attribution survives the approved window and records source/version without becoming identity authority.
3. Concurrent retries for one eligible trigger produce one canonical Feature-010 ledger receipt.
4. Refund/chargeback/reversal cannot leave spendable phantom credit; ambiguous providers reconcile before retry.
5. Referrer/referred dashboards show pending/earned/reversed/expired with currency/tax/legal status and no stored-value overclaim.

### US6 — Corridor-safe second gateway (P0 gate)

A buyer in an approved corridor sees only gateways/currencies with current Feature 010 protected-real-rail acceptance. Routing is canonical server policy and freezes the chosen rail/corridor/version into the money intent. An unavailable/unproven gateway cannot appear through web, assistant, REST or MCP.

**Acceptance**

1. The public capability is opaque and provider-neutral; provider/config/corridor internals never leave Feature 010.
2. Enablement requires exact real SetupIntent/MIT/3DS/SCA, onboarding/standing, authorize/capture/release/refund, signed notification/re-read, transfer, payout and ambiguity/rollback evidence at the same release SHA/config digest.
3. Client/body/model cannot select an ineligible rail; server returns only opaque enabled options.
4. Retry/failover after external start never switches rails blindly; canonical operation receipt resolves ambiguity.
5. Disabling a corridor returns users to Phase 1 without deleting intents/receipts or misreporting provider state.

## Functional requirements

### Search projection and query

- **FR001** Search MUST index a versioned projection derived only from canonical public Feature 016/018 data.
- **FR002** Search documents MUST carry projection id/version, source event/version, indexed-at, public-as-of and deletion/quarantine state.
- **FR003** Search documents/results MUST exclude private contacts, account/operator ids, seeded-private data, evidence URLs, calendar ids/tokens and buyer identity.
- **FR004** Query MUST support normalized text plus exact market, independent optional closed ISO-3166 place and CLDR-validated BCP-47 language filters named `place` and `lang`, human/agent kind, tags and availability filters approved by OG022-01. Omission of either dimension is that dimension's canonical unscoped coordinate, never a roll-up; values MUST NOT be inferred between dimensions.
- **FR005** Query parsing MUST be length/complexity bounded and safe from wildcard/regex/tsquery resource attacks.
- **FR006** Ranking MUST be versioned, disclosed at a product-meaning level and contain no hidden editorial boost.
- **FR007** Equal ranking inputs MUST tie-break by immutable public profile/tag id, never insertion/random order.
- **FR008** Pagination MUST use opaque snapshot/cursor coordinates and MUST NOT use public offset pagination.
- **FR009** Cursor MUST bind query, filters, ranking version and snapshot; mismatch/expiry returns a typed restart requirement.
- **FR010** Corrections/deletions/suspensions/quarantines/retired handles MUST tombstone all query, suggestion, cache and export paths.
- **FR011** Indexing MUST be idempotent under duplicate/reordered events and reject stale source versions.
- **FR012** Full rebuild MUST use a high-water mark plus catch-up so commits during reindex are not lost.
- **FR013** Index generation switch MUST be atomic and rollbackable; old generation is never merged with new results.
- **FR014** Search outage MUST use a bounded canonical fallback or typed unavailable result under one policy, never an unbounded query.
- **FR015** Search analytics MUST remain off until OG022-01/07 approve exact purpose, fields and retention and an exact reviewed Feature-019 metric-set/version adapter is available; then Feature 022 MAY emit cookieless allowlisted events to Feature 019 but MUST create no counter/analytics table or raw-query store. OG022-08 owns only measured SLO/cap values.
- **FR016** HTML, REST, MCP and assistant search MUST use one query contract/result serializer and exact action registry version.
- **FR017** Result highlights MUST be safe text spans derived from indexed public content, never raw markup.
- **FR018** Suggestions MUST obey the same public/tombstone/filter law as full results.
- **FR019** Search freshness/deletion lag/SLO MUST be operator-configured and measured from canonical commit to every read surface.
- **FR020** No external search service is assumed; Postgres indexed search is the baseline until 1m evidence crosses an approved threshold.

### Seeded-private record lifecycle

- **FR021** Real personal-data seed import, notice dispatch, capability issuance and claim/delete/object route registration MUST all be absent until OG022-02, OG022-07 and OG022-08 approve respectively the allowed source/cohort proof shape, legal basis/notice/retention and operational caps. A runtime boolean, environment variable, staff scope or compiled-but-reachable route is not approval. D61's human invite-first and permanent public-figure exclusion are fixed inputs, not approval gates.
- **FR022** A seeded record MUST be a separate private entity and MUST NOT create an account, profile, seller, handle claim, listing or board row.
- **FR023** Seed source MUST record immutable source class, opaque source id, source version, collected-at DB time, exact permissible-field set, provenance digest, legal-policy id/version/digest, scope id and synthetic marker without file uploads, remote fetch, preview, storage, scan or verification behavior.
- **FR024** Public serializers/queries/routes MUST default-deny any seeded record lacking a canonical activation receipt.
- **FR025** Pre-activation seeded records MUST have no rate, verified badge, paid/sold/earned/feedback rank, availability or public link projection.
- **FR026** Article 14 notice and optional marketing MUST use distinct event/workflow/template ids, legal bases, dedupe/idempotency keys, provider operation/attempt receipts and ambiguity ledgers. A retry MUST reuse the logical notice identity; queued, accepted, timed-out or ambiguous delivery MUST NOT set `notice_sent_at` or start retention, and only an exact provider-confirmed `F019-NOTIFICATION-DELIVERY-RECEIPT-v1` may do so.
- **FR027** The notice MAY include claim/delete rights URLs and MUST contain no promotional copy.
- **FR028** Marketing MUST NOT send unless a separately approved lawful-basis fact exists.
- **FR029** Claim/delete/object URLs MUST be high-entropy, hashed at rest, redacted from access/application logs, purpose/record/recipient/generation-bound, expiring, single-use and scanner-safe: clean GET is non-consuming and `no-store`/`no-referrer`/`noindex`; only same-origin explicit POST with current exact-purpose `F007-SEED-RIGHTS-CONTINUATION-v1` authority may consume. `resolveSeedClaimContinuation`, `resolveSeedDeleteContinuation` and `resolveSeedObjectContinuation` are non-interchangeable; a capability or continuation for one purpose MUST fail neutrally for the others.
- **FR030** Claim proof type MUST match the seeded subject (mailbox, OAuth identity, DNS/well-known/domain/repository control), carry an immutable typed proof receipt, and be approved; body identity, staff/operator assertion and a login token alone never substitute.
- **FR031** Identity proof MUST NOT be treated as KYC; KYC remains Feature 010 payout eligibility.
- **FR032** Public activation MUST require byte-matching exact-version/digest `F006-PAID-RANK-ACTIVATION-RECEIPT-v1`, `F009-SEED-PUBLIC-ACTIVATION-ELIGIBILITY-v1` and `F012-SEED-LEGAL-RIGHTS-v1` receipts plus the consumed claim proof/continuation. The receipts MUST bind the same seed, account, public subject and identity generation; the F006 receipt additionally binds one stable rank-claim id, D95 additive claim generation, settled increment receipt, tag, board day, kind, market, independent ISO-3166 place and CLDR-validated BCP-47 language coordinates. Missing, replayed, mismatched, account-wide or boolean/timestamp substitutes fail before mutation.
- **FR033** Activation MUST lock one seed and its exact idempotency/receipt tuple, create one immutable activation receipt, transition that seed once and emit one canonical event in the same transaction. It MUST NOT update by account id or publish multiple seeds from one paid-rank receipt; index/profile/board consumers derive from the event through Feature 016.
- **FR034** Partial claim/identity/payment/KYC/staff-review states MUST remain entirely private.
- **FR035** Seed expiry MUST be the earlier configured D60 deadlines and MUST be computed from DB time.
- **FR036** Expiry/delete/objection MUST write a permanent minimal versioned keyed subject digest preventing reseeding across source classes; normalization/key rotation MUST compare active and prior keys without revealing membership.
- **FR037** Suppression lookup MUST be privacy-preserving, access-controlled and applied before any new seed write/notice.
- **FR038** Seed claim/delete/object/activation races MUST resolve once under exact-purpose `F007-SEED-RIGHTS-CONTINUATION-v1`; organic seller/handle/confusable and public projection laws remain owned by Features 007/009/016 and cannot be shadowed here. Until the reciprocal private port and exact F011/F020 action projections exist, every confirmation route is absent.
- **FR039** Seed export/delete/objection/retention/audit MUST consume exact `F012-SEED-LEGAL-RIGHTS-v1`, expose no public existence oracle, return the same bounded neutral body/header/timing class for unknown, expired, wrong-purpose, wrong-recipient, replayed and unauthorized capability states, and provide scanner-safe clean-GET/explicit-POST rights flows independent of marketing. Feature 022 erases its private payload and appends the correlated rights outcome; it cannot fabricate or rewrite Feature-012 legal/audit receipts.
- **FR040** Synthetic D24 performance rows MUST be structurally marked and provably unable to enter production seed/public pipelines.

### Google Calendar free/busy

- **FR041** Calendar integration MUST be a provider plugin behind a provider-neutral free/busy contract, not logic embedded in profiles.
- **FR042** Connect MUST be user-initiated with OAuth state, exact redirect, current session/account binding and incremental least privilege.
- **FR043** Granted scopes MUST be compared to requested scopes; missing/extra-disallowed scopes disable the integration fail closed.
- **FR044** Only owner-selected calendars MAY be queried; selection changes are versioned and trigger reconciliation.
- **FR045** Ever Now MUST retain only busy `[start,end)` intervals, selected-calendar opaque refs, poll generation/window provenance, timezone and freshness/errors.
- **FR046** Event titles, descriptions, attendees, locations, conference links and attachments MUST never be stored, logged, indexed or exposed.
- **FR047** OAuth client secrets/tokens MUST be server-side, encrypted at rest with key version, rotatable, redacted and revocable/deleted on disconnect.
- **FR048** OAuth callbacks MUST reject state replay, account switch, wrong redirect, provider error and partial grant without linking.
- **FR049** Free/busy requests MUST use RFC3339 bounded windows and approved narrow scope.
- **FR050** Busy intervals from selected calendars MUST be unioned then subtracted from Feature 018 manual availability without changing that source schedule.
- **FR051** Slot calculation MUST use canonical timezone/DST rules and treat interval end as exclusive.
- **FR052** Google ingestion MUST call only CalendarList for transient owner selection and FreeBusy for bounded selected-calendar windows; Events list/watch, push channels and sync tokens are forbidden and a planted invocation fails release.
- **FR053** Each poll generation MUST bind connection, selection version, exact RFC3339 window and request fingerprint; stale/duplicate responses cannot replace a newer generation.
- **FR054** Calendar names may appear only transiently in a private no-store selection response and MUST NOT persist; retained selection uses opaque refs only.
- **FR055** Poll leases use DB time, one owner per connection/window and fenced completion; crash/restart, duplicate and out-of-order responses are idempotent.
- **FR056** Quota/transient failures MUST use approval-gated bounded jittered backoff and avoid synchronized polling spikes.
- **FR057** Disconnect/revocation/token expiry MUST stop future polling, revoke/delete tokens, mark lost connection and retain minimal policy audit only.
- **FR058** Stale/outage fallback (manual schedule optimistic or conservative busy) MUST be approved, visible and identical on every purchase surface.
- **FR059** Calendar data retention/deletion/freshness windows MUST be Feature 012/approved policy; defaults are not copied from provider examples.
- **FR060** Calendar browser/REST/MCP surfaces MUST expose status/freshness/errors, never raw calendar/provider identifiers.

### D74 Overall ranking

- **FR061** Overall MUST be a versioned read projection selecting each seller's best current eligible Feature-006 tag-rank position and MUST NOT become default.
- **FR062** Overall MUST be absent until OG022-04 approves placement/copy, exact `F006-BEST-TAG-RANK-v1` plus `F016-PUBLIC-DISCOVERY-D88-v1` inputs exist, all Rust/web/server root-reservation registries agree, and activation proves no existing `overall` account/profile handle would be shadowed or reassigned.
- **FR063** “Best” MUST mean the lowest numeric eligible rank position in exact kind, independent place, independent language, market and Feature-006 midnight-UTC board-day coordinates; each dimension's unscoped coordinate is distinct and no request timezone may reclassify a source row.
- **FR064** Equal best positions MUST tie by immutable tag id and then immutable public subject id; insertion, search/click activity and randomness are forbidden.
- **FR065** Human/agent, place, language, market and board-day coordinates MUST remain disjoint. A place code equal to a language code MUST still select a distinct namespace.
- **FR066** Each row MUST carry canonical public handle/display name and identity version, winning tag id/slug, rank position, rank claim/snapshot version, source generation and public as-of without an unversioned identity lookup.
- **FR067** Overall MUST consume no hours, earnings, sales, feedback, linked-account, seed, calendar, referral, staff or editorial input.
- **FR068** Feature-006 correction/expiry/replacement MUST recompute affected rows from the corrected canonical tag-rank generation and preserve provenance.
- **FR069** D88 retired-handle release MUST tombstone the prior holder and a reissued handle MUST inherit no prior Overall row or rank input.
- **FR070** Public output MUST state exactly “Overall is each seller's best tag rank” and carry projection version/source versions/as-of.
- **FR071** Overall list pagination MUST freeze one projection generation so page order cannot drift mid-traversal.
- **FR072** Overall MUST be identical in HTML/REST/MCP/assistant and independently recomputable from a literal best-position fixture.
- **FR073** Projection-rule changes MUST publish a new version/generation and never rewrite archived rows except under explicit correction law.
- **FR074** Overall MUST contain no manual override and MUST fail closed when an input lacks exact eligibility or D88 identity generation.
- **FR075** Property/mutation tests MUST prove minimum-position selection, deterministic ties, coordinate isolation, correction and zero-inheritance on retired release/reissue.

### Referrals

- **FR076** Referral program/credit creation MUST be disabled until OG022-05 approves value, currency, expiry, trigger, tax/accounting and legal copy.
- **FR077** Referral code MUST be opaque/non-PII, hashed or signed, program/version/referrer-bound, rotatable, revocable and expiring.
- **FR078** Attribution MUST be first-party/cookieless and MUST NOT authenticate, authorize or override canonical buyer/seller identity.
- **FR079** Attribution window/source/last-vs-first-touch policy MUST be versioned configuration and frozen before the eligible action.
- **FR080** Self-referral and narrowly linked principals (shared payment/verified identity/operator per D57) MUST be ineligible.
- **FR081** Ring/cycle/multi-account risk signals MAY hold for review but unruled thresholds MUST remain observe-only.
- **FR082** Credit MUST post only from one exact approved canonical settled event/receipt, never checkout/provider acceptance/reservation.
- **FR083** Credit post MUST call `F010-REFERRAL-LEDGER-v1` with a unique trigger fingerprint/idempotency key; ledger/reserve/spend/reverse and accounting/outbox atomicity remain wholly Feature 010-owned.
- **FR084** Provider ambiguity/timeout MUST reconcile the canonical trigger/credit receipt before retry.
- **FR085** Refund, chargeback, reversal or eligibility correction MUST transition credit through explicit pending/earned/reversed/expired states.
- **FR086** Referral credit MUST NOT become unregulated Ever Now-held stored value; redemption/use/reversal requires Feature 010's canonical ledger port and one shared lock order, otherwise the program is absent.
- **FR087** Each amount MUST carry currency, tax/accounting classification and program version; bare points/tokens are forbidden.
- **FR088** Referrer/referred cursor pages MUST show exact state/as-of/reason-safe copy without exposing trigger fingerprints, counterparty payment/contact data or provider/config identifiers.
- **FR089** Referral notifications MUST consume the committed canonical event through the notification subsystem's existing outbox/adapter and MUST NOT establish credit truth, trigger eligibility or settlement.
- **FR090** 100k referral/ring/refund/retry tests MUST prove indexed pagination, one logical credit and reversible correction.

### Second gateway/corridor enablement

- **FR091** Phase-2 rail presentation MUST consume `F010-PAYMENT-RAIL-CAPABILITY-v2`; no Feature-022 provider registry, money table, routing writer or second state machine is allowed.
- **FR092** Public rail options MUST be opaque, enabled-only and provider-neutral across UI/REST/MCP/assistant; provider/corridor/config digest and disabled/testing/degraded states are private Feature-010 facts. Under D77, a facilitated outward rail MUST never be enabled or presented and its implementation MUST continue to return the permanent mode-naming refusal.
- **FR093** A provider corridor MUST remain absent until protected real-rail SetupIntent/MIT/3DS/SCA, onboarding/standing, authorize/capture/release/refund, signed notification/re-read, transfer, payout and ambiguity evidence is successful.
- **FR094** Evidence MUST bind provider config digest, exact git SHA, environment and non-simulated operation receipts.
- **FR095** Server MUST derive eligible rails from corridor/currency/action/risk; client/model/body rail choice is only a preference within that set.
- **FR096** Frozen money intent MUST record chosen rail/corridor/capability-registry version before external start.
- **FR097** After any external start/ambiguity, retry MUST stay on or reconcile the same rail; failover never creates a second charge/payout.
- **FR098** Disabled/degraded corridor MUST preserve existing operation/receipt reconciliation and offer eligible Phase-1 fallback only before external start.
- **FR099** Gateway availability/status copy MUST map exact Feature 010 states and MUST NOT claim success from provider acceptance alone.
- **FR100** Rollback to Phase 1 MUST be additive/config-driven with zero deletion or migration of canonical money facts. Under D89, Feature 022 MUST expose no `pricing_mode`, per-minute/metered settlement, partial-use accounting or unused-time refund; rail presentation preserves the whole-block sale and no-unused-refund truth from its owning feature.

### Verification and evidence

- **FR101** Release evidence MUST bind exact SHA, package fingerprint, per-feature dependency contract/version/digest, schema/config/approval digests and complete run metadata (environment, tool/DB/provider versions, command, start/end, exit and artifact digests).
- **FR102** Required lanes MUST include contracts, unit, DB, search-100k, search-1m, seed-100k, calendar-100k, Overall-100k, referral-100k, privacy/security, FreeBusy-provider, protected-real-rail, browser, accessibility, self-host and fault/restart/soak.
- **FR103** Scale evidence MUST carry per-named-relation counts/digests/distributions; search additionally requires query plans, reindex catch-up, sitemap/SEO at 100k+ URLs, browser pages from that corpus and deletion-lag artifacts.
- **FR104** Provider lanes MUST fail when skipped/simulated where protected external evidence is required.
- **FR105** Browser evidence MUST cover search/filter/cursor with independent `place`/`lang`, canonical populated sitemap views and empty-board discovery absence; private-seed nonexistence; scanner/non-consuming GET; no-JS explicit claim/delete/object POST; neutral errors; calendar connect/select/revoke/outage; D74 Overall disclosure; referral issuance/landing/attribution/states; corridor availability; and D65 shell/LCP/no-keystroke-loss at desktop/mobile.
- **FR106** Exact unique known-bad controls MUST make gates red for private-seed leak, personal-seed gate bypass, public-figure import, seed-purpose substitution, ambiguous/duplicate notice delivery, suppression-key rotation bypass, forged/account-wide paid-rank activation, seed-rights existence-oracle/Feature-012-audit bypass, place/language collision or empty-locale discovery, stale/D88 tombstone inheritance, cursor drift, OAuth state replay, Event API invocation/content storage, wrong best-tag selection, referral duplicate/self-link, authority substitution, no-store leak, forged rail, cross-rail retry, facilitated-rail outward call and metered/unused-refund state.
- **FR107** Approval gates may be approved only with decision id + value/config digest; blocked capabilities must have fail-closed proof.
- **FR108** Roadmap status MUST derive only from same-SHA validated evidence and distinguish each subsystem rather than marking Feature 022 wholesale complete.

## Success criteria

- **SC001** Search parity returns identical ordered ids/fields across HTML, REST, MCP and assistant for 100% of conformance fixtures.
- **SC002** Private/partial seeded records have zero public discoverability across the enumerated route/index/cache/share surfaces.
- **SC003** 1m-search corpus shows stable cursor traversal with no duplicate/gap and approved indexed query/reindex/deletion-lag budgets.
- **SC004** Duplicate/reordered/out-of-date projection events produce exactly the newest public search document or tombstone.
- **SC005** Seed claim race yields at most one activation for one seed and one exact receipt tuple; wrong-purpose continuations, account-wide publication, ambiguous notice delivery and replay produce zero activation, every partial state remains private, and expired/objection records are never reseeded across source/key versions.
- **SC006** Calendar contract tests show zero retained/logged event titles, descriptions, attendees, locations, conference URLs or attachments.
- **SC007** DST gap/fold/all-day/multi-calendar union fixtures produce the same availability on profile, checkout, REST and MCP.
- **SC008** Revoked/expired-poll/provider-outage calendar matrix exposes freshness/lost state and cannot silently overbook under approved policy; an Events/watch/sync-token invocation fails.
- **SC009** Overall selects the minimum eligible tag-rank position for every generated board and never reads sales/hours/earnings/seed/click inputs.
- **SC010** Overall rows/ties/versions are byte-identical across surfaces, independently recomputable, and inherit zero prior-holder state after D88 release/reissue.
- **SC011** 100k referral concurrency/ring/refund corpus produces one logical credit per eligible trigger and no self/linked credit.
- **SC012** Every referral reversal/expiry/accounting state reconciles without phantom spendable value.
- **SC013** Disabled/unproven rail appears on zero surfaces and cannot be selected by forged client/model input.
- **SC014** Protected real-rail ambiguity/cross-rail mutation produces zero duplicate charge/payout and fails the gate when skipped/simulated.
- **SC015** Phase-2 rollback leaves Phase-1 search fallback/manual schedule/paid-rank/default rail and all canonical records usable.
- **SC016** Cross-account/tenant fixtures leak zero calendar, referral, seed or corridor-private identifiers.
- **SC017** WCAG 2.2 AA and mobile keyboard/zoom/screen-reader browser gates pass for every new user surface.
- **SC018** Strict evidence rejects stale SHA, missing per-feature dependency/config/decision digest, wrong blocked/absent/enabled state, undersized named relation, missing self-host/fault run, skipped provider lane or omitted/duplicated known-bad control.

## Approval gates

| Gate | Decision needed | Fail-closed behavior | Ruling status |
|---|---|---|---|
| OG022-01 | Search ranking/filter/moderation, query analytics/retention, freshness/SLO and backend-upgrade threshold | bounded public exact/prefix fallback only; no raw-query retention | **Still open — not ruled**. |
| OG022-02 | Post-MVP allowed non-public-figure source classes/fields, proof type, organic-collision integration/fail-closed handling under F007/009/016 law and invite-first cohort mechanics | no real seed import/notice/claim route; D61 invite-first/public-figure-off and upstream identity/handle laws remain fixed | **Open by design (D61, D60, D38)**: MVP seeds tags/boards only; if seeding returns, records stay private until claimed, carry no rate, humans are invite-first and public figures are excluded permanently. **Still open — not ruled**: post-MVP source classes and proof shape. |
| OG022-03 | Google OAuth verification timing, exact scope(s), selected-calendar defaults, outage policy and freshness | manual schedule only; integration absent | **Still open — not ruled**. |
| OG022-04 | D74 best-tag-rank Overall placement, exact explanatory copy and projection version | paid-rank/other ruled sorts only; Overall absent; no formula decision exists | **Partially resolved by D74 §2.13 (already law)**: "Overall" is the seller's best tag rank, stated on the page. **Still open — not ruled**: placement, copy, projection version. (Adjacent: D95 §Q16 makes re-claims additive, overruling D74 §2.12.) |
| OG022-05 | Referral value/currency/expiry/attribution/settled trigger/tax/accounting/legal terms | no referral issuance/credit | **Still open — not ruled**. |
| OG022-06 | Second provider, corridors/currencies/actions/routing/risk and protected real-rail acceptance matrix | Phase-1 rail only | **Partially resolved by D30, D72 §2.1, D47 and D66 (already law)**: rail ladder Stripe → own → crypto with x402 first in phase two; rails are plugins; MoR may vary by entity. **Still open — not ruled**: provider, corridors, risk matrix, acceptance evidence. |
| OG022-07 | Calendar/referral/seed/search retention/deletion/legal bases and D60 notice/marketing policy | no personal-data Phase-2 integration/import; minimal public search logs | **Still open — not ruled**. |
| OG022-08 | Search/calendar/referral external provider SLO, quota/cap/backoff alert values | conservative breaker/defaults with no completion claim | **Still open — not ruled**. |

## Explicit exclusions

- No public seeded record before canonical activation; humans are invite-first and public figures are permanently excluded.
- No Event list/watch/sync token, event-content import, calendar write or Ever Now event creation; bounded FreeBusy polling only.
- No change to paid-rank default or existing Phase-1 board truth.
- No Overall composite/formula/score, hidden editorial boost, sales/hours/earnings input or date switch.
- No referral points/token vocabulary or shadow wallet.
- No second gateway chosen or enabled by research recommendation alone.
- No external search service until measured threshold and approval.
- No file upload surface (out of this feature's scope; D109 allows uploads only on other features' surfaces).

## Dependency reciprocity

| Feature | Required contract | Blocked subsystem if absent |
|---|---|---|
| 006 | `F006-BEST-TAG-RANK-v1` for Overall; distinct `F006-PAID-RANK-ACTIVATION-RECEIPT-v1` for one settled D95 additive rank-claim id/generation and exact tag/day/kind/market/place/language identity | seeded activation and Overall absent independently |
| 007 | `F007-SEED-RIGHTS-CONTINUATION-v1`: private exact-purpose `resolveSeedClaimContinuation`, `resolveSeedDeleteContinuation` and `resolveSeedObjectContinuation` bind current principal, purpose, seed, recipient digest, capability generation, proof receipt and continuation; no token/body/operator/login substitution | matching seed confirmation absent |
| 009 | `F009-SEED-PUBLIC-ACTIVATION-ELIGIBILITY-v1`: typed eligible receipt binds seed/account/public-subject/identity/handle generation and D97 confusable-safe organic activation policy | seeded activation absent |
| 010 | `F010-REFERRAL-LEDGER-v1` and `F010-PAYMENT-RAIL-CAPABILITY-v2`, including the complete protected real matrix and canonical correction receipts | referral credit/redemption and second rail absent |
| 011 | `F011-F022-ACTIONS-v1` manifest for contract version `1` of `growth.seed.claim.confirm`, `growth.seed.delete.confirm`, `growth.seed.object.confirm`, `growth.calendar.connect.start`, `growth.calendar.selection.replace`, `growth.calendar.disconnect`, `growth.referral.code.issue`, and `growth.referral.attribution.confirm`, with actor/scope/target/idempotency/posture | all writes/connect/claim/attribution absent |
| 012 | `F012-SEED-LEGAL-RIGHTS-v1`: exact legal package/notice/retention/export/delete/object/audit receipts and correlation rules; Feature 022 remains the private seed payload owner | seed import/notice/rights/activation absent |
| 015 | `F015-PURCHASED-TIME-v1`: purchased/rescheduled/cancelled slot generation and immutable start/end truth | calendar overlay cannot affect buying surfaces |
| 016 | `F016-PUBLIC-DISCOVERY-D88-v1`: public projection/tombstone plus retired-release/new-holder identity generation with zero inherited facts | search and Overall release/reissue handling absent |
| 018 | `F018-NORMALIZED-BUSY-CONSUMER-v1`: source-versioned busy overlay consumer; manual guidance remains canonical and never a booking gate | calendar overlay publication absent |
| 019 | `F019-NOTIFICATION-DELIVERY-RECEIPT-v1`: idempotent logical workflow/attempt plus provider-confirmed, ambiguous or failed delivery receipt; acceptance/queueing is not delivery | seed notice dispatch/retention clock and other delivery/alerts absent |
| 020 | `F020-ACTION-SURFACE-REGISTRY-v1`: generated REST/MCP/assistant contracts for the exact F011 manifest, session/bearer normalization, RFC 9457, cursor and no-store parity | connect/claim/referral writes and transported APIs absent |

Each reciprocal contract requires exact semantic version plus package digest in release evidence. A similarly named method, broad prose reference or local mock is unavailable. The identifiers above are Feature-022's required consumer shapes, not proof that the owning feature publishes them: current product packages do not yet publish the exact F006 paid-rank, F007 seed-rights, F009 seed-eligibility, F010, F011, F012 seed-rights, F015, F016, F019 delivery or F020 contracts; F018 has only a broad consumer statement, not the versioned port. No Feature-022 implementation may create a compatibility shim or local producer. Those subsystems remain `absent` or `blocked`, never green. Each subsystem may ship independently only when its own dependencies and approval gates are closed; the package is not an all-or-nothing excuse for false completion.
