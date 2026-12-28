# Feature Specification: Embeds, Public Market Data and Portable Surfaces

**Status**: Draft — reconciled against rulings D77–D100: OG024-07 is ruled (D89 — no metered route; the block is the unit); OG024-04 (D74 §2.23) and OG024-06 (D74 §2.14) are partly ruled; OG024-01/-02/-03/-05/-08 remain unruled; implementation remains open
**Input**: Complete the remaining Phase 1–3 portable surfaces: buy-button loader, live ticker, profile card, iframe fallback, extended share delivery, shields badge, Ever Now Index and an explicit D89 withdrawal of the metered-redemption API.

## Outcome

Sellers can place small, accessible, privacy-safe Ever Now surfaces on third-party sites without surrendering checkout/card security or host performance. Public market/share assets derive only from canonical public/settled truth, buyers remain anonymous by default, exactly one route can be framed, and the obsolete metered-redemption promise cannot leak back into code or contracts.

## Scope and ownership

- Owns stable roadmap rows P1-FEAT-037, P2-FEAT-012, P2-FEAT-013, P2-SURF-001, P2-SURF-002, P2-SURF-003 and P3-SURF-002; owns portable delivery for P2-FEAT-009 while F018 owns canonical share-asset content/truth.
- Consumes auction/realtime truth from F003/F004, settlement/ledger from F002/F010/F015, routes/boards/crawlers from F016, public profile/share projection from F018, analytics/moderation/notifications from F019, API/auth/versioning from F020 and canonical action contracts from F011.
- Does not create checkout, payment, auction, profile, share-moment, notification, moderation, identity or analytics truth.
- D89 supersedes the roadmap’s metered status API: no `pricing_mode`, meter drawdown, partial-use refund or redemption route exists. The row is evidenced as `struck_by_D89`.

## Product laws consumed unchanged

1. D17: opaque IDs, `partner_ref`, hosted checkout and one action layer are the embed doors; checkout/card fields remain on Ever Now.
2. D24: 100k real-shape scale and host performance are evidence, not unit-test claims.
3. D35/D50: no quality warranty; verification/settlement badges must not imply endorsement.
4. D52: seller outbound links remain `nofollow sponsored ugc` where applicable.
5. D62/D73: one public profile serializer feeds HTML/Markdown/JSON-LD/REST/MCP/embed/share; no reduced divergent profile truth.
6. D64/D65/D74: realtime with explicit as-of fallback, anonymous buyers by default, mobile/accessibility/CLS requirements.
7. D87/D109: embeds and portable assets take no uploads; assets are generated from canonical text/data and served/downloaded. D109's four upload surfaces (chat attachments, voice, dispute evidence, profile media) do not include them.
8. D89: block is the sale unit, unused time is never refunded, no metered settlement until a later explicitly approved rail/spec.

## Actors

- Seller/integrator, third-party host publisher, visitor/buyer, crawler/social bot, shields.io client.
- Public Ever Now profile/board/auction consumer, market-index reader/publisher.
- CDN/edge, asset renderer, realtime fanout and evidence workers.

## User scenarios and acceptance

### US1 — Safe buy button with no-JS fallback (P0)

A seller pastes an ordinary canonical profile/bid anchor. Without JavaScript it navigates to Ever Now; an optional pinned async loader upgrades it to an accessible popup/new-tab handoff while checkout remains top-level on Ever Now.

**Acceptance**: loader failure/CSP/blocker leaves the anchor usable. No card field, session, buyer identity or money result crosses to the host; return/confirmation uses F010/F020 server truth, never postMessage or URL success text.

### US2 — One shared live ticker connection (P0 for Phase 2)

Multiple `<ever-now-ticker>` instances render stable SSR/no-JS auction state, then one viewport-gated shared EventSource subscribes only to visible public topics and patches leading amount, next minimum, countdown/take-it-now and as-of state without layout shift.

**Acceptance**: 100 instances create at most one shared host/origin connection under approved multiplex policy; hide/show/reconnect/reorder/gap/duplicate events remain correct and buyer identities never appear.

### US3 — Complete profile card plus explicit iframe fallback (P0)

`<ever-now-card>` renders F018’s complete public projection (avatar/name/kind/rate/free-at/top tag rank/no-warranty/buy link) with one serializer and no hidden tracking. Script-stripping hosts may use `/embed/card/{handle}`; it is the only frameable Ever Now route.

**Acceptance**: card data matches HTML/REST/MCP bytes/versions; fallback link works; every route other than the explicit card responds with effective `frame-ancestors 'none'`, while the card has approved ancestor/sandbox/navigation policy and cannot frame checkout.

### US4 — Truthful portable share and badge assets (P0)

Settled-sale, #1-rank and rate-rise moments from F018/F019 become buyer-anonymous downloadable images; profile/tag/day/stats OG, printable QR and shields JSON derive from the same canonical projection/version. Any renderer failure returns a static truthful fallback.

**Acceptance**: a moment cannot render from bid/provider/redirect/notification acceptance; amount always includes currency; rank/date/locale/kind coordinates are exact; no buyer name/contact/token/evidence URL leaks.

### US5 — Reproducible Ever Now Index edition (P0 for Phase 2)

An approved periodic edition aggregates eligible settled block sales into disclosed time-price statistics, methodology, sample/currency/locale/category windows and correction version. Readers can reconcile aggregates to a privacy-safe signed evidence dataset without bulk personal/profile mirroring.

**Acceptance**: reversed/refunded/wash-linked/ineligible facts contribute zero; currency is never silently converted; low-count cells suppress under approved policy; a correction publishes a new edition/version rather than silently rewriting.

### US6 — D89 block-sale enforcement (P0)

Portable surfaces say the buyer buys a block, pays the captured winning bid once and receives no refund for unused time. No metered-redemption/status row exists in code, schema, route or scaffold (D89).

**Acceptance**: static/schema/runtime mutations adding `pricing_mode`, metered drawdown, consumed-minutes refund or `get_redemption_status` make release red; ordinary total refunds for losing bids/refused slots remain unaffected.

## Functional requirements

### Embed loader and common runtime

- **FR001** Every embed MUST begin as useful semantic HTML/anchor with no JavaScript dependency.
- **FR002** Loader MUST be async/defer, versioned immutable, CDN-cacheable, SRI-compatible and have an approved compressed-size budget.
- **FR003** Loader MUST register versioned custom elements idempotently and coexist with repeated/different-order snippets.
- **FR004** Unsupported/blocked/error loader MUST preserve original link/text/focus and expose no blank control.
- **FR005** Embed configuration MUST use an allowlisted versioned schema, reject duplicate/ambiguous attributes and derive canonical public IDs server-side.
- **FR006** Host HTML/attributes MUST NOT carry session, API key, confirmation token, buyer identity/contact, payment result or evidence URL.
- **FR007** All embed requests MUST be public least-data reads with explicit cache/CORS/version policy; cookies/credentials are omitted.
- **FR008** Loader MUST NOT inspect host DOM beyond its own elements, fingerprint visitors, set cookies/local storage or load analytics/third parties.
- **FR009** First-party aggregate embed analytics require OG024-01 privacy/retention and MUST use non-identifying own-DB counters.
- **FR010** Components MUST use shadow/contained styles without modifying host globals and honor host font/color contrast/reduced motion.
- **FR011** Error/status/live regions and names MUST be accessible; keyboard/focus/zoom behavior matches WCAG 2.2 AA.
- **FR012** Multiple loader versions MUST negotiate one compatible runtime or fail to no-JS fallback, never double-register/stream/action.
- **FR013** Security/integrity/version documentation MUST give copy-paste snippets with pinned URL and SRI digest where compatible.
- **FR014** Public moderation/suspension/tombstone MUST replace active controls with reason-safe unavailable/fallback state.
- **FR015** Every component/asset MUST expose public-as-of and projection/version coordinates for parity evidence.

### Buy button

- **FR016** Buy button no-JS anchor MUST point to canonical F016/F018 bid route using opaque public seller/listing context.
- **FR017** Enhancement MAY open a popup/new tab but MUST preserve a user gesture, accessible name and same canonical target.
- **FR018** Checkout/card fields MUST always run top-level on a ruled Ever Now origin and MUST NOT be embedded/relayed into host DOM.
- **FR019** `success_url`, `partner_ref` and clickthrough context MUST use F020/F018 signed/allowlisted contracts; open redirects are forbidden.
- **FR020** postMessage/navigation callbacks MUST be hints only, exact-origin/source/version validated and MUST NOT establish payment/application success.
- **FR021** Host confirmation MUST use F020 token exchange/server truth bound to F010/F011/F012, not browser return or popup close.
- **FR022** Popup blocked/closed/timeout/reload MUST leave recoverable canonical navigation/status with no duplicate money action.
- **FR023** Bid/fee/block/currency/no-unused-time-refund copy MUST derive from frozen F003/F010/F012/D89 truth.
- **FR024** Caller/model/host fields cannot choose payer, authority, price, currency, rail, legal package or idempotency truth.
- **FR025** Buy button tests MUST cover no-JS, CSP, blocker, popup, mobile, back/refresh, forged postMessage and ambiguous payment return.

### Live ticker

- **FR026** Ticker SSR/no-JS payload MUST include seller/listing, frozen auction version, leading amount/currency, next minimum, state/end and public-as-of.
- **FR027** Public ticker MUST never expose bidder/buyer/account/operator/key/contact or internal payment identifiers.
- **FR028** Live transport MUST consume F004’s redacted public event projection, not internal notification/money events.
- **FR029** One runtime MUST multiplex visible ticker topics over at most the approved connection count per origin/page.
- **FR030** Intersection visibility MUST subscribe/unsubscribe with hysteresis and preserve explicit as-of during pauses.
- **FR031** Event cursor MUST bind public topic, projection version and generation; gaps/expiry cause bounded snapshot reconciliation.
- **FR032** Duplicate/reordered/stale events MUST be idempotent and unable to regress auction version/state.
- **FR033** Countdown MUST derive from server time/offset and frozen end; background throttling reconciles on visibility/focus.
- **FR034** Soft-close extension MUST update end/countdown from canonical event with no buyer identity.
- **FR035** Settled/closed/cancelled/suspended states MUST stop action countdown and show canonical reason-safe outcome.
- **FR036** Reconnect/backoff/jitter/breaker values require configuration; synchronized reconnect storms are forbidden.
- **FR037** DOM patching MUST preserve dimensions/focus and produce zero CLS; no reordering under pointer/focus.
- **FR038** 100 components/page and 100k topics/corpus MUST prove connection, fanout, memory, event lag and host performance budgets.
- **FR039** Static fallback polling, if approved, MUST be bounded/ETag-aware and use the same serializer.
- **FR040** Ticker action link MUST remain canonical no-JS buy anchor and obey every Buy Button authority/money rule.

### Profile card and iframe isolation

- **FR041** Card MUST consume the exact F018 public profile serializer/version; no embed-only summary truth.
- **FR042** Card MUST include public name/avatar/kind/rate+currency+block/free-at/top tag rank coordinate/no-warranty/buy link and ruled typed links.
- **FR043** Outbound seller links MUST use F018 clickthrough and D52 relationship policy; direct arbitrary HTML/URL is forbidden.
- **FR044** Seller-authored text/URLs MUST be rendered as delimited untrusted data with safe escaping/protocol allowlist.
- **FR045** Public handle retired/deleted/suspended semantics MUST match F007/F016/F018 including D88 reason-free 410 and sitemap absence.
- **FR046** `/embed/card/{handle}` MUST be the only iframe-embeddable Ever Now document route.
- **FR047** Every other HTML/checkout/auth/dashboard/admin/API response MUST have effective `frame-ancestors 'none'`; default-src is not a substitute.
- **FR048** Iframe card ancestor allowlist/wildcard, sandbox, referrer, permissions, navigation and popup policy require OG024-03.
- **FR049** Card MUST contain no credentialed forms, payment fields, session-dependent data or top-navigation without explicit user activation.
- **FR050** Iframe postMessage, if present, MUST be versioned, schema-bound, exact-origin/source-checked and limited to sizing/navigation hints.
- **FR051** Iframe height/responsive behavior MUST avoid loops/overflow and remain usable without postMessage.
- **FR052** Embed/card cache keys MUST bind projection/content hash and tombstone events must purge every CDN/runtime variant.
- **FR053** Cross-origin isolation/CSP/CORS/COEP policies MUST be tested on representative script-stripping/site-builder hosts.
- **FR054** Component and iframe MUST meet the same accessibility/content/parity assertions.
- **FR055** Browser framing tests MUST enumerate every route class and prove only explicit card is allowed.

### Share, OG, QR and shields assets

- **FR056** F018 owns share/moment semantic contract; Feature 024 MUST consume it and cannot infer moments from raw provider/notification/browser events.
- **FR057** Sold moment requires canonical eligible settled sale; #1 requires exact paid-rank coordinate; rate-rise requires canonical completed sale/floor update.
- **FR058** Reversed/refunded/expunged/wash-linked/ineligible facts MUST tombstone or correct assets under F019 policy.
- **FR059** Buyer identity is absent by default from image/text/metadata/URL/cache/log; naming requires an exact ruled opt-in receipt.
- **FR060** Every money value includes ISO currency and canonical rounded/displayed amount; no conversion unless edition/config explicitly rules it.
- **FR061** Asset URL MUST be content-hash/versioned and CDN-cacheable; mutable unversioned URL redirects/serves current safely.
- **FR062** Renderer MUST use bounded allowlisted text/layout/fonts/images with safe fetch/no external arbitrary URL.
- **FR063** Rendering failure MUST return a valid static brand/profile fallback and explicit internal error evidence, never broken media.
- **FR064** Profile/tag/day/stats OG assets MUST derive from the same public projection/as-of/coordinate as their page.
- **FR065** Printable QR MUST encode only canonical signed/allowlisted Ever Now URL and include human-readable fallback/copy.
- **FR066** shields JSON MUST follow the pinned endpoint schema/content-type/cache and expose label/message/color/schemaVersion only as ruled.
- **FR067** shields badge message MUST be rate/availability/rank evidence with explicit units/coordinate; never quality/verification endorsement.
- **FR068** Assets MUST be accessible for contrast/text alternative/download naming and usable on mobile/print.
- **FR069** 100k asset generation/cache invalidation corpus MUST prove deterministic bytes, bounded render resources and no stale tombstones.
- **FR070** Asset download/share telemetry MUST be cookieless/non-identifying and approval-gated.

### Ever Now Index

- **FR071** Index editions MUST derive only from canonical eligible settled block-sale/ledger facts and versioned correction events.
- **FR072** Losing bids, authorize-only/pending/ambiguous, refunded/refused/reversed, D57 linked, expunged and synthetic facts contribute zero.
- **FR073** Methodology MUST version exact inclusion, time window, block-duration normalization, currency, locale/category/kind coordinates, statistic/rounding and suppression.
- **FR074** Currencies MUST remain separate unless an approved FX source/time/version is disclosed; silent conversion is forbidden.
- **FR075** Human/agent and locale/category/time-window cells MUST remain disjoint unless an explicitly disclosed aggregate is computed from eligible children.
- **FR076** Low-count/privacy suppression threshold and anti-reidentification rules require OG024-05 and apply before publication/export.
- **FR077** Published editions MUST include edition/methodology/data-as-of/correction versions, sample counts and reason-safe limitations/no-warranty.
- **FR078** Public evidence dataset MUST contain only privacy-safe aggregate cells and digests, not buyer/profile/account IDs or row-level transaction mirroring.
- **FR079** Attribution/republishing/API/bulk-mirroring license and limits require product/legal approval and machine-readable metadata.
- **FR080** Edition build MUST freeze high-water event, catch up corrections, produce deterministic digest and publish atomically.
- **FR081** Late correction MUST publish an append-only corrected edition/version and link the superseded edition; no silent rewrite.
- **FR082** Edition page/API/CSV or other ruled formats MUST use one serializer and byte-reconcilable aggregates.
- **FR083** Index title/copy MUST not claim completeness, quality, investment advice or market universality beyond sample/methodology.
- **FR084** 100k/1m sale corpora MUST prove indexed aggregation plans, deterministic rebuild/correction and privacy suppression.
- **FR085** Rollback/unpublish MUST preserve evidence/audit and serve reason-safe unavailable/superseded status.

### D89 block-sale and no metered route

- **FR086** Portable purchase/status/copy MUST state a sold block is paid at the captured winning bid and unused time receives no refund.
- **FR087** Fee/receipt/share/index calculations MUST use captured block amount once; no consumed-time recomputation.
- **FR088** `pricing_mode`, per-minute drawdown, remaining balance, consumed-minute refund and metered settlement MUST NOT exist in Phase 1–3 contracts/source/schema/routes.
- **FR089** `get_redemption_status` and any metered-redemption endpoint/tool/SDK method MUST be absent, not a placeholder/501/Soon route.
- **FR090** Roadmap stable row P2-SURF-002 MUST be `struck_by_D89` with decision digest and absence evidence.
- **FR091** Losing-bid and post-slot-refusal total refunds remain F003/F010/F015 truth and MUST NOT be blocked by no-unused-time-refund copy.
- **FR092** Ledger `debit|credit` accounting polarity, referral promotional credit and ordinary API rate limiting MUST be excluded from metering false positives precisely.
- **FR093** Static/schema/OpenAPI/MCP/SDK/runtime mutation gates MUST detect forbidden metered concepts and prove controls can fail.

### Verification and evidence

- **FR094** Evidence MUST bind exact SHA, package/dependency/asset/runtime/methodology/config/decision digests and commands/artifacts.
- **FR095** Required lanes MUST include contracts, browser no-JS/CSP/framing, host performance, realtime 100k, asset 100k, Index 100k/1m, privacy, D89 absence/static mutation and accessibility.
- **FR096** Known-bad controls MUST turn red for unusable no-JS, forged postMessage/payment, extra stream connection, bidder leak, stale event/tombstone, divergent card, frameable checkout, buyer-named asset, unsettled Index fact and metered route.
- **FR097** Browser matrix MUST use representative third-party origins/builders, desktop/mobile, JS disabled/blocked and real browser framing/security headers.
- **FR098** Host Lighthouse/web-vital evidence MUST measure before/after at realistic embeds and cannot pass from Ever Now page score alone.
- **FR099** Approval gates require decision id + value/config/methodology digest and disabled/fallback proof.
- **FR100** Roadmap evidence MUST report eight owned/consumed stable rows independently; P2-SURF-002 completes only as struck-by-decision with absence proof.

## Success criteria

- **SC001** With JS absent/blocked/failed, 100% of buy/ticker/card snippets retain meaningful data/link and keyboard usability.
- **SC002** Forged popup/postMessage/return/host fields create zero payment/application truth or authority.
- **SC003** 100 tickers use the approved maximum shared connections and survive gaps/reorder/reconnect with byte-identical canonical state.
- **SC004** Ticker/share/embed corpora leak zero buyer/account/operator/key/payment internal identifiers.
- **SC005** Card component/iframe/HTML/REST/MCP fixtures match public projection/version/fields 100%.
- **SC006** Browser framing matrix permits only `/embed/card/{handle}` and blocks checkout/auth/dashboard/admin/public routes.
- **SC007** Host before/after web-vital/Lighthouse budgets pass at realistic component counts with CLS exactly zero.
- **SC008** 100k share/OG/QR/shields generation yields deterministic bytes/fallbacks and no stale corrected/tombstoned asset.
- **SC009** Every moment/index money field has currency and every buyer identity is absent without a valid opt-in fixture.
- **SC010** 100k/1m Index editions recompute identical aggregates/digests and exclude all ineligible facts.
- **SC011** Low-count and cross-cell mutation corpus leaks zero suppressed or row-level identities.
- **SC012** Corrected Index edition is append-only, linked and byte-reconcilable; prior digest remains auditable.
- **SC013** Metered/pricing-mode/redemption mutations make release red while valid total-refund/accounting/rate-limit controls remain green.
- **SC014** Runtime/source/API/MCP/SDK inventories contain zero `get_redemption_status` or metered state machine.
- **SC015** Cross-tenant/profile/host fixtures leak zero private embed config, analytics or asset data.
- **SC016** Desktop/mobile WCAG 2.2 AA, zoom, screen-reader, keyboard and reduced-motion gates pass for all components/assets/pages.
- **SC017** Independent rollback disables JS/live/index/asset enhancements while canonical anchors/profile/pages/payment/audit remain usable.
- **SC018** Strict evidence rejects stale SHA, missing methodology/decision/dependency digest, undersized corpus, simulated browser/framing, skipped known-bad or missing host-before baseline.

## Approval gates

| Gate | Decision needed | Fail-closed behavior | Ruling status |
|---|---|---|---|
| OG024-01 | loader/component versions, size, CORS/cache/SRI, analytics/retention and host performance budgets | no-JS anchors/server HTML only | **Still open — not ruled**. |
| OG024-02 | ticker public fields/topics, connection/fallback/reconnect/SLO values | frozen SSR/as-of state only | **Still open — not ruled**. |
| OG024-03 | iframe allowed ancestors/sandbox/referrer/permissions/navigation/postMessage policy | iframe route absent; all routes frame-ancestors none | **Still open — not ruled**. |
| OG024-04 | share/moment/OG/QR/shields templates/copy/coordinates/cache/download policy | canonical F018 launch assets only; extended delivery absent | **Partially resolved by D74 §2.23 (already law)**: republish with attribution, no bulk mirroring. **Still open — not ruled**: templates, copy, coordinates, cache/download policy. |
| OG024-05 | Index methodology/cadence/cells/statistics/FX/suppression/formats/correction/licence/limits | no Index edition/API/export | **Still open — not ruled**. |
| OG024-06 | buyer naming opt-in receipt/copy and public aggregation privacy/retention | buyer always anonymous; minimum aggregate data | **Partially resolved by D74 §2.14 (already law)**: bidder identities hidden; a later opt-in to be named exists. **Still open — not ruled**: receipt/copy and aggregation privacy/retention. |
| OG024-07 | D89 roadmap reconciliation | no metered route; row struck by D89 | **Resolved by D89**: no metered settlement, no `pricing_mode`, no unused-time refund; the metered-redemption row is struck. |
| OG024-08 | 100k/1m/host/browser/CDN/render/fanout SLOs and alerts | conservative bounded fallback; no completion claim | **Still open — not ruled**. |

## Explicit exclusions

- No iframe checkout/card fields/auth/dashboard/admin; only explicit profile-card fallback may frame.
- No new payment confirmation, auction, realtime, profile, share-moment or moderation truth.
- No buyer identity by default, tracking cookie/fingerprint, arbitrary third-party script/URL or upload.
- No metered settlement, `pricing_mode`, partial-use refund or redemption status surface.
- No bulk row-level sale/profile mirror or undisclosed FX/index methodology.
- No Phase-4 embeddable marketplace/OAuth/white-label/multitenant/revenue-share scaffolding.

## Dependency reciprocity

| Feature | Required contract | Blocked surface if absent |
|---|---|---|
| F002/F010 | ledger/settlement/payment confirmation/currency truth | buy confirmation, moment/Index amounts |
| F003/F004 | auction snapshot + redacted realtime projection | ticker |
| F007 | handle active/retired/deleted law | card/assets |
| F011 | one action registry/authority | buy action parity |
| F012 | legal package/checkout copy/privacy | buy/index/embed launch |
| F015 | fulfilment/refusal/correction | settled moment/Index/D89 copy |
| F016 | canonical routes/reserved/framing inventory/boards | buy/card/locale/share routes |
| F018 | public profile/share/moment/clickthrough serializer | card/assets |
| F019 | risk/moderation/notification/analytics | tombstones/moments/counters |
| F020 | API/MCP/key/version/confirmation transport | shields/Index/embed APIs |
