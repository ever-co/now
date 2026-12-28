# Feature 018: Public Profile, Availability, Attribution, and Sharing

**Status**: Specification draft — reconciled against rulings D77–D100: none of GATE-018-001/-002/-005/-006/-007 is fully closed (each is partly covered by earlier law — D45/D58/D52/D33/D74 §2.14/D5/D10/D57 — with residuals under each) and GATE-018-003 remains unruled. D96 §3, D97 §4 and D99 §3 amendment notes sit beside FR-015 and FR-022

## Evidence labels

- **CONFIRMED**: behavior exists at the pinned baseline and is supported by source or tests.
- **PRODUCT LAW**: a current ruling or derived product document requires the behavior.
- **PROPOSED**: this package's implementation shape; it does not become product law.
- **APPROVAL GATE**: implementation remains disabled or fail-closed until it is decided.

These labels are normative. A confirmed shortcut does not override product law, and a proposal does not close an approval gate.

## Problem statement

Ever Now already serves a root-handle page, profile card, Markdown alias and negotiation, REST profile, OG PNG, SVG badge, dashboard editor, and `/out/{id}` redirect. Those surfaces currently assemble different subsets independently. The profile plugin stores only basic card fields and seven link kinds; the editable `kind` is not yet authoritative seller kind; links are minimally checked; the Markdown renderer bypasses `/out`; OG and SVG look up their own market/profile mix; there is no schedule model, link proof lifecycle, profile ETag, versioned snapshot, transactional invalidation, profile sitemap family, or signed attribution. The redirect increments a counter synchronously and redirects to the stored URL without signature or destination normalization.

Feature 018 closes those gaps with one versioned, immutable-at-version `PublicProfileSnapshot` composed at the existing API boundary. HTML, Markdown, REST, MCP, JSON-LD, OG PNG, SVG badge, sitemaps, and share downloads consume that snapshot or a declared subset of it. A separate Feature-018 link-verification plugin implements the ruled provider/domain/agent checks through a narrow port and returns authenticated results to the network-denied profile aggregate. The feature adds no service, shadow writer, booking engine, or payment lifecycle.

## Scope and ownership

### Owned by Feature 018

- Canonical `/@{handle}` publication, `/@{handle}.md`, profile REST projection, MCP projection input, JSON-LD, profile OG PNG, seller badge SVG, and share-kit downloads.
- One versioned public profile serializer with typed optional sections, field provenance, source watermarks, visible freshness, semantic digest, and exact parity rules.
- Profile descriptive fields, typed normalized links, manual weekly availability, date overrides, public schedule presentation, and optimistic-concurrency commands.
- Root-handle canonical behavior as a consumer of Feature 009/017 handle state: reserved-name 404, retired-handle reason-free 410, independent reissue, normalization, and legacy `/t/{handle}` redirects.
- Link normalization, visibility, verification-evidence references, revocation, replay resistance, display semantics, and safe `/out/{id}` attribution/redirect behavior.
- Profile/share cache keys, transactional outbox invalidation, content-hash asset URLs, rollback behavior, and profile sitemap eligibility supplied to Feature 016.
- Privacy-safe profile/share rendering, buyer anonymity, accessibility, no-JavaScript completeness, SEO, instrumentation integration, and profile-scale verification.

### Imported ownership

- Feature 001 owns runtime-free classification mechanics and byte budgets.
- Feature 003 owns listing, price, exact purchasable slot, slot ladder availability, and purchase actions.
- Feature 004 owns outbox transport, SSE delivery, ordering, replay, and coalescing.
- Feature 006 owns tag/rank facts and canonical tag identity.
- Feature 008 owns release-evidence aggregation and the deterministic large corpus.
- Feature 009 owns paid seller activation, authoritative seller kind/operator, handle ownership, and publishability.
- Feature 010 owns checkout, provider, ledger, receipt, and money truth. Under D77, Stripe Connect Express is the sole live outward rail and the facilitated implementation permanently refuses outward calls; Feature 018 exposes neither rail selection nor payout state.
- Feature 011 owns actor/session/delegated authority, the immutable action registry, dispatcher, and `ActionRun` truth for profile mutations. Feature 018 cannot mount a mutation until the exact registry tuple and manifest digest exist.
- Feature 012 owns applicable legal-package references and every exact decision-point disclosure version. A D89-capable purchase action remains absent until Feature 012 republishes the block-sale/no-unused-time-refund act.
- Feature 015 owns fulfilment, sales, review, and reputation facts. Its current package publishes no concrete public track-record schema, so that section stays null until a reciprocal contract exists.
- Feature 016 owns the sitemap index/family manifest, global shell, public error shell, and discovery integration.
- Feature 017 owns dashboard composition; it calls Feature 018 commands and previews Feature 018 output.
- Feature 019 owns analytics/counter meanings, filtering, retention, moderation projection, and aggregate publication. Until its exact contracts exist, canonical click aggregates, public feedback, and `under_review` projection are unavailable rather than locally inferred.
- Feature 020 transports the canonical serializer to MCP/assistant clients; it does not reserialize profile truth.
- Feature 022 owns Google Calendar and external-calendar ingestion. Feature 018 consumes only normalized availability facts after that contract exists.
- Feature 018 owns both sides of the versioned link-verification boundary: the profiles plugin owns link/proof state and a separate connector plugin owns OAuth, DNS, well-known, and signed-agent challenge I/O. The profiles plugin accepts only authenticated, replay-safe results and has no network capability.

### Out of scope

- A profile, availability, redirect, share, connector, crawler, or analytics service.
- A duplicate seller, rank, auction, slot, payment, fulfilment, feedback, legal, or notification writer.
- Google Calendar runtime or calendar OAuth token storage (Feature 022), and unrelated provider webhooks/polling.
- A payout balance, payout rail selector, outward-money control, metered settlement, `pricing_mode`, or any partial-refund state.
- Public buyer identity before the explicit buyer-publicity approval gate closes.
- A 410 policy, typed-link registry, schedule default, attribution retention, or abuse threshold invented by implementation.

## User scenarios and acceptance examples

### User Story 1 — Read one seller everywhere (Priority: P1)

A signed-out buyer, crawler, or agent reads the same seller identity, kind, links, market, availability, rank, reputation, disclosure, and freshness through every supported representation.

1. Given profile version `pv_42`, when HTML, Markdown, REST, MCP, JSON-LD, OG-input, SVG-input, and share-kit projections are captured, then every field owned by the declared projection appears with the same value and provenance.
2. Given an optional owner feature is unavailable, when the profile is composed, then that section is explicitly unavailable or absent under the schema rule; zero, empty text, or inferred facts are not substituted.
3. Given JavaScript and the live stream are unavailable, when `/@{handle}` loads, then the complete server-rendered profile, disclosures, links, current snapshot version, and visible `as of` state remain usable.
4. Given seller text contains Markdown headings, HTML, bidirectional controls, or prompt-like instructions, when any representation renders it, then it remains seller-authored data and cannot create trusted Ever Now fields, markup, script, or instructions.

### User Story 2 — Publish a canonical, safe identity (Priority: P1)

An authorized seller edits a profile without changing seller kind, losing concurrent changes, or publishing partially invalid data.

1. Given two tabs edit version 12, when tab A commits and tab B submits `If-Match` for version 12, then B receives `412 profile_version_conflict` and no field, cache, or event changes.
2. Given a profile command contains a different kind/operator/handle than Feature 009 authority, when validated, then it is refused before storage; those values are never accepted as editable profile data.
3. Given a valid mutation, when it commits, then profile rows, link rows, version, audit reference, and one outbox invalidation commit atomically; a failed transaction exposes neither the new profile nor an invalidation.
4. Given the server restarts after commit but before event dispatch, when the worker resumes, then the committed invalidation is delivered idempotently and all representations converge on the same version.

### User Story 3 — Show honest availability (Priority: P1)

A buyer sees when the seller generally works and the exact next purchasable slot without mistaking Ever Now for a calendar-booking product.

1. Given weekly ranges, an IANA zone, and date overrides spanning a DST gap or fold, when saved and projected, then the deterministic resolution policy produces valid instants or a field-specific refusal, never a guessed local time.
2. Given lead time exceeds the purchasable block, when saved, then the command is refused because D36 caps lead time at one block.
3. Given no schedule exists, when the profile renders, then the schedule section is absent; no default working hours are invented while the schedule-default approval gate is open.
4. Given Feature 003 publishes a current offer, when every buying-capable representation renders, then it carries the same concrete start/end instants and slot ladder eligibility; Feature 018 does not recompute them.

### User Story 4 — Verify and revoke typed links (Priority: P1)

A seller publishes a normalized link, optionally verifies control through the correct provider seam, and loses the badge immediately when proof is revoked or stale.

1. Given an HTTP URL with credentials, an unsafe scheme, malformed host, private/loopback/literal IP destination, Unicode spoof, redirect-to-private chain, or forbidden port, when submitted or verified, then it is rejected without a network fetch from the profile process.
2. Given an allowed link, when normalized, then raw input, canonical destination, display handle/host, type-registry version, and destination fingerprint have deterministic meanings.
3. Given the Feature-018 link-verifier returns an authenticated result with the wrong challenge, audience, link id, destination fingerprint, subject binding, nonce, version, or expiry, when applied, then no badge or evidence changes and the replay is audit-visible.
4. Given a verified GitHub username is renamed but immutable subject control remains valid, when re-derived, then the evidence follows the immutable subject; a new holder of the old username does not inherit verification.
5. Given revocation or destination change, when committed, then the verified badge disappears in all representations at the same new profile version while the public link remains visible unless moderation separately changes visibility.

### User Story 5 — Leave Ever Now safely and privately (Priority: P1)

A visitor follows `/out/{id}` to a seller-selected destination with signed public attribution, no open redirect, no buyer tracking, and imperceptible latency.

1. Given a valid signed context bound to the link id, destination fingerprint, profile version, surface, expiry, and key id, when `/out/{id}` is requested, then the server resolves the current eligible link, appends the versioned `ever_now_*` set, returns 302 with `no-store` and `X-Robots-Tag: noindex`, and never accepts a caller-supplied destination.
2. Given a changed/revoked/deleted link, bad signature, unknown key/version, expired context, replay outside policy, unsafe re-normalized destination, or unknown id, when requested, then no redirect and no public count occur.
3. Given a valid human click, when instrumentation is accepted, then Feature 019 receives only approved aggregate dimensions; buyer account, session, email, IP, raw user agent, provider id, credential, and stable cross-day visitor id never enter the public event.
4. Given a known bot, preview fetch, prefetch, duplicate, or blocked measurement, when the route executes, then navigation behavior remains correct and the public count follows Feature 019 rules without delaying the 302.

### User Story 6 — Share without leaking a buyer (Priority: P1)

A seller shares a profile card, badge, or downloadable kit whose visible claims match a pinned profile version.

1. Given a content-hash OG/SVG/share URL, when profile facts later change, then the old asset remains a historic rendering of its named version and the canonical page references a new URL.
2. Given a sale or review without ruled buyer publicity, when a card or share asset is rendered, then it may show privacy-safe aggregates but no buyer handle, identity, avatar, quote, or stable transaction id.
3. Given rasterization/storage failure, when a current profile is shared, then the response uses the declared safe fallback or explicit failure and never renders mixed-version claims.
4. Given an SVG is embedded with scripts disabled, when inspected by assistive technology, then it has a stable accessible name, fixed geometry, escaped text, no active content, and a canonical profile target outside the SVG data.

### User Story 7 — Preserve route and crawler truth at scale (Priority: P1)

A crawler finds canonical public profiles without learning unpublished identities or being sent to reserved/retired/duplicate names.

1. Given mixed-case, encoded, trailing-slash, reserved, malformed, unclaimed, held, unpublished, retired, reissued, and published inputs, when routed, then each receives the ruled canonical/status outcome with no redirect loop, retirement-reason leak, or lineage inheritance.
2. Given 100,000 eligible public profiles, when profile sitemap chunks are enumerated, then deterministic 10,000-URL chunks cover every eligible canonical URL exactly once and remain within protocol byte/count limits.
3. Given a profile becomes unpublished or retired, when the authoritative transition commits, then it is removed from new sitemap generations and caches through the same versioned invalidation; old sitemap caches do not outlive the configured publication bound.
4. Given a reserved, retired, and staff-released/reissued handle, when each canonical URL is requested, then reserved returns a reason-free 404, retired returns a reason-free 410, and the reissued handle renders only the new holder's independently eligible facts with no inherited history.

## Functional requirements

### Canonical composition and parity

- **FR-001**: The system MUST compose exactly one versioned `PublicProfileSnapshot` at the existing API boundary; no representation may perform an independent authoritative join.
- **FR-002**: Each snapshot MUST carry contract version, profile version, strong semantic digest, conservative source-derived `as_of`, freshness state, canonical handle/URL, and the complete source-watermark vector used for composition; request wall-clock time MUST NOT masquerade as source freshness.
- **FR-003**: Every projected field MUST identify its owning feature and source version through bounded provenance metadata.
- **FR-004**: HTML, Markdown, REST, MCP, JSON-LD, OG input, SVG input, and share-kit input MUST derive from the same snapshot version and MUST declare intentional field exclusions; bounded transport metadata such as signed redirect issue/expiry values MAY differ only under the shared contract and MUST NOT alter semantic facts.
- **FR-005**: REST and MCP MUST expose the same machine object; Feature 020 may transport but MUST NOT rederive or rename semantic fields.
- **FR-006**: OG, SVG, and share downloads MUST accept a pinned snapshot or semantic digest and MUST NOT query live owners while rendering.
- **FR-007**: A torn multi-owner read MUST fail or declare affected sections unavailable; it MUST NOT be presented as one atomic snapshot.
- **FR-008**: Missing optional data MUST be absent or explicitly unavailable according to the schema; it MUST NOT be represented as zero, empty, false, or inferred.
- **FR-009**: Money facts MUST remain integer minor units plus ISO-4217 currency and MUST be formatted without floating-point arithmetic.
- **FR-010**: Durations MUST cross machine boundaries as integer nanosecond strings; instants MUST be UTC RFC 3339 while display zones remain IANA identifiers.
- **FR-011**: Seller-authored text MUST be context-escaped and delimited as data in HTML, Markdown, JSON-LD, SVG, logs, telemetry, and agent/MCP results.
- **FR-012**: Parity tests MUST compare normalized semantic values, section availability, provenance, links, disclosures, and freshness rather than relying only on snapshots or HTTP 200.

### Identity, routes, and publication

- **FR-013**: Public identity, seller kind, operator disclosure, handle ownership, and publication eligibility MUST come from Feature 009, never editable profile fields or a listing row.
- **FR-014**: Human sellers MUST serialize as human and agent sellers as agent on every representation; an agent MUST include its public accountable-operator reference when Feature 009 supplies one.
- **FR-015**: Root-handle resolution MUST apply static routes, the authoritative reserved namespace, Feature 009 handle state, then not-found, with no read-time claim side effect.
  - **Amendment (D99 §3; D97 §4)**: "the authoritative reserved namespace" is D84's HANDLE list only (the tag namespace has a separate, still-unwritten list under D74 §2.15); confusable-handle folding (hyphens, digit-for-letter, Unicode TR39 skeletons) is a claim-time check in Feature 007 and creates no read-time state here.
- **FR-016**: Canonical handles MUST be lowercase ASCII, 3–30 characters, start with a letter, and contain only letters, digits, and single internal hyphens until a ruling changes the regime.
- **FR-017**: A valid non-canonical handle spelling for a published seller MUST issue one server-side 301 to the canonical root URL and preserve no unrecognized query input.
- **FR-018**: `/t/{handle}` and `/t/{handle}.md` MUST remain one-hop 301 compatibility routes to the root equivalents; they MUST NOT render a second profile.
- **FR-019**: Reserved or malformed root paths MUST return true 404, `noindex`, no canonical, and MUST NOT query the profile API.
- **FR-020**: A valid unheld handle MUST return the Feature 016 available-handle 404 surface and MUST NOT expose private reservation or account state.
- **FR-021**: A held but unpublished handle MUST be indistinguishable from the ruled non-public outcome and MUST NOT enter caches, cards, APIs, MCP, shares, or sitemaps.
- **FR-022**: Feature 017's authoritative `retired` handle state MUST return a public 410 with reason-free copy, `noindex`, no canonical, no alternate public representation, and immediate sitemap/cache eviction; reserved handles remain indistinguishable 404s under D84. Retired handles MUST never release automatically. The exact distinct Feature 011 action `identity.handle.release_retired@1`, capability `staff.handle_retired.release`, and Feature 007 compare-and-set port MUST remain unavailable until their reciprocal port and reauthentication gate close; Feature 018 exposes no release route. Any later reissue MUST bind a new identity generation while inheriting no profile, rank, feedback, sale, verification, asset, redirect, cache, or history fact.
  - **Amendment (D96 §3, amending D84 §b)**: a RESERVED slug of D84 category 3 or 4 may be released by staff holding the D88 capability (categories 1 and 2 never); until such a release and a new claim, the public 404 for reserved names is unchanged, and Feature 018 still exposes no release route.
- **FR-023**: A published profile without a listing MUST return 200 and state not selling; a listing without optional descriptive fields MUST still render from authoritative seller and listing facts.
- **FR-024**: An under-review profile MUST follow Feature 019 moderation state, return the ruled neutral/noindex surface, and expose no suppressed content in alternate representations or assets.
- **FR-025**: Every indexable 200 profile MUST emit exactly one absolute canonical; 404, D88 410, and 500 responses MUST emit none.
- **FR-026**: HTML and negotiated Markdown MUST send `Vary: Accept`; `*/*` defaults to HTML, and `.md` MUST be a thin alias with canonical/noindex rules.

### Mutation, concurrency, cache, and events

- **FR-027**: Profile mutations MUST consume Feature 007's exact raw-credential and browser-mutation admission before body parsing, then dispatch only registry-published Feature 011 manifests for the proposed `profile.replace@1`, `profile.link_verification.begin@1`, or `profile.link_verification.revoke@1` actions with `side_effect_class=non_money_write`, registry-derived manifest digest, fixed surface, current actor/authority/selected seller, and F011 idempotency/audit semantics. Because those entries do not exist in the reviewed Feature 011 package, every such route is unmounted or returns `feature_dependency_unavailable`; an extension name is not authority. Deployed `__Host-ever_now_session` is parsed only by the same-origin web server; the API accepts only one canonical bearer or forwarded `x-ever-now-session`; duplicates/both/folded values fail closed; Origin and exact Content-Type are enforced for browser writes; and body-supplied account, kind, operator, handle authority, action/version/manifest/surface, or side-effect class is ignored or rejected. Every private success and error is `private, no-store` or stricter. OAuth callback state may continue only its already-bound action run and never creates or selects an action.
- **FR-028**: The canonical seller-scoped mutation MUST require an expected profile version or `If-Match`; stale writes MUST return 412 with no mutation.
- **FR-029**: Mutation idempotency MUST bind actor, seller, operation, expected version, and normalized payload; conflicting reuse MUST return 409.
- **FR-030**: Profile, links, availability, version/audit evidence, and one outbox invalidation MUST commit in one Postgres transaction or not at all.
- **FR-031**: The existing `/v1/my/profile` route MAY remain only as an additive compatibility adapter when Feature 011 resolves exactly one seller; ambiguity MUST return `seller_selection_required`.
- **FR-032**: Cache keys MUST include contract version, profile version/digest, source-watermark vector or freshness epoch, canonical handle, representation, locale, and asset variant; any cached signed redirect URL MUST expire no later than its context, and authorization or buyer identity MUST never enter a public cache key.
- **FR-033**: Invalidation MUST originate from committed profile/handle/listing/rank/slot/fulfilment/legal/moderation owner events and use compare-and-set watermarks.
- **FR-034**: Duplicate, stale, reordered, gapped, unknown-version, or malformed invalidations MUST dedupe or force an authoritative reread; they MUST NOT overwrite a newer version.
- **FR-035**: A process crash after commit but before dispatch MUST recover from the outbox without duplicate profile versions, counters, assets, or public events.
- **FR-036**: Rollback MUST disable consumers before producers, retain additive data/evidence, purge incompatible cache variants, and preserve old readable contract versions for the compatibility window.

### Availability, timezone, and slot facts

- **FR-037**: Manual availability MUST use one IANA timezone, normalized non-overlapping weekly local-time ranges, and bounded date-specific overrides.
- **FR-038**: Weekly ranges MUST validate start before end, no overlaps after normalization, declared weekday, bounded count, and minute precision; overnight ranges MUST be split deterministically or refused.
- **FR-039**: Date overrides MUST explicitly mark unavailable or replace that date's ranges; contradictory replacement and unavailable states MUST be refused.
- **FR-040**: DST gaps MUST never be silently shifted and folds MUST use an explicit stored resolution; unresolved ambiguous or nonexistent local instants MUST fail validation.
- **FR-041**: No weekly schedule or default hours may be invented while GATE-018-003 is open; absence hides the public schedule section.
- **FR-042**: Lead time MUST be non-negative and no greater than the Feature 003 purchasable block duration, independent of rate denominator or seller kind.
- **FR-043**: The public slot ladder and eligibility reasons MUST be imported from Feature 003; Feature 018 MUST NOT calculate money eligibility or read `kind` to refuse a block.
- **FR-044**: Every buying-capable representation MUST include the same server-issued concrete next-slot start/end instants, commitment version, block duration, and captured block price before a money action, plus D89's plain disclosure that the block is the sale unit and unused time is not refunded; no `pricing_mode`, per-minute settlement, usage meter, or partial-refund branch may appear.
- **FR-045**: Schedule is published guidance, not a booking inventory or bid gate; Google Calendar and external busy ingestion remain entirely Feature 022 owned.
- **FR-046**: Availability changes MUST not silently alter a purchased slot; Feature 015 owns reschedule/recovery and Feature 020 transports any resulting notice.

### Typed links and verification

- **FR-047**: Each link MUST have an immutable public id, registry type, canonical destination, optional display label/handle, visibility, order, destination fingerprint, and verification state.
- **FR-048**: The typed-link provider registry, per-type metadata, per-kind vocabulary, and caps MUST remain disabled behind GATE-018-001 except for the confirmed compatibility set.
- **FR-049**: Link order MUST remain seller-chosen; verification MUST NOT reorder, hide, or negatively label an otherwise publishable link.
- **FR-050**: Every public machine representation MUST expose both the raw canonical destination and the instrumented `/out` URL; human HTML MUST visibly disclose the destination domain or handle.
- **FR-051**: All seller-controlled outbound HTML links MUST carry `rel="nofollow sponsored ugc"`; verified identity links MAY additionally carry `me` without removing any required token.
- **FR-052**: URL normalization MUST accept only approved HTTP(S) forms, lowercase/punycode the host, normalize default ports and dot segments, remove credentials/fragments, and reject control/bidi/whitespace ambiguity.
- **FR-053**: Submission and verification MUST reject unsafe schemes, loopback, link-local, private/reserved IP literals, ambiguous numeric IPs, forbidden ports, and hostnames that resolve or redirect to prohibited address space.
- **FR-054**: The profile plugin MUST NOT fetch a destination. All third-party calls, DNS checks, OAuth, well-known challenges, redirects, and ephemeral provider-token use MUST occur in the separately registered Feature-018 link-verifier plugin through a versioned port; provider tokens MUST be discarded after the bound subject/result is derived and MUST never enter profile state, events, logs, or evidence.
- **FR-055**: An approved Connect-to-verify attempt MUST begin with a verification intent that binds seller, link id, canonical destination fingerprint, method, audience, nonce, expiry, registry version, and one-time challenge.
- **FR-056**: Applied verification results MUST be authenticated as Feature-018 link-verifier output and bind intent, immutable provider subject where available, destination fingerprint, verifier key id, proof version, issued time, and evidence reference.
- **FR-057**: A verification result with mismatched binding, expired nonce, duplicate provider event, unsupported version/key, or replay MUST be refused idempotently before badge publication.
- **FR-058**: Editing a link's canonical destination MUST create a new verification binding; order or safe label edits MUST preserve identity/evidence under explicit compare-and-set rules.
- **FR-059**: Revocation, provider disconnect, failed recheck, moderation, or proof expiry MUST remove the public verified state atomically and retain restricted historic evidence.
- **FR-060**: Public surfaces MUST display a positive verified mark only for current valid evidence and absolutely no negative badge, warning, color, or reordering for unverified links.
- **FR-061**: Public contracts MUST exclude OAuth tokens, provider access tokens, raw challenges, immutable provider subject ids, DNS answers, IPs, and verification secrets. The profile command, link, verification and share contracts MUST carry **no** file, blob, presigned-upload, attachment, storage or scanning field (`contracts/examples/profile-command.invalid-upload.json` fails); generated content-addressed share assets are product outputs, never seller uploads.
  - **D109**: item 5 allows avatar and profile images uploaded directly and through the assistant, and names the existing `PUT /v1/my/avatar` as an allowed lane. Picture bytes enter only through that dedicated avatar route, whose storage, disarm and scan seam are specified in Feature 027. The avatar lane has no virus scan today and D109 constraint 5 requires one; which scanner is open. Profile media beyond the avatar and whether new pictures wait for moderation are open.

### Outbound attribution and instrumentation

- **FR-062**: `/out/{id}` MUST resolve destination only from the current eligible link row; no request parameter, header, referrer, or body may supply or override the destination.
- **FR-063**: Every redirect context MUST be versioned and signed over canonical `ever_now_*` fields, link id, destination fingerprint, profile version, semantic digest, exact Feature 003 slot commitment version, surface/tag context, issue/expiry time, and key id.
- **FR-064**: Signature verification, version/key acceptance, expiry, link eligibility, destination re-normalization, and redirect policy MUST complete before count publication or redirect.
- **FR-065**: The redirected destination MUST preserve seller query parameters while replacing conflicting `ever_now_*` keys with the server-issued set; fragments MUST never carry attribution.
- **FR-066**: The versioned attribution set MUST contain public market facts only and MUST never contain buyer identity, account/session/credential ids, email, IP, raw user agent, payment/provider ids, or a stable visitor id.
- **FR-067**: `/out/{id}` success MUST be 302 with `Cache-Control: no-store`, `Pragma: no-cache`, `X-Robots-Tag: noindex, nofollow`, and a validated HTTPS/approved HTTP Location.
- **FR-068**: After bounded syntax validation, invalid, expired, revoked, stale, unknown, unsafe, or nonexistent redirect contexts MUST produce the same generic non-redirect class without disclosing link existence and with zero public click effect.
- **FR-069**: Redirect latency MUST be measured on the real route at p50/p95/p99, with p95 below 50 ms under the deterministic corpus; the response MUST NOT await analytics transport.
- **FR-070**: Click classification, bot/prefetch filtering, deduplication, approved dimensions, rate controls, and retention MUST come from Feature 019 plus GATE-018-005 and fail closed when absent.
- **FR-071**: Raw security telemetry and public aggregate counters MUST be separate; sellers MUST never receive per-buyer or stable per-visitor click records. The confirmed legacy owner `clicks` field MAY remain as explicitly labelled unfiltered compatibility data, but the canonical owner aggregate MUST be null until Feature 019 and GATE-018-005 define it and no public surface may treat the legacy number as governed analytics truth.

### Sharing, privacy, SEO, and accessibility

- **FR-072**: Share-kit, OG PNG, and SVG inputs MUST contain only public, settled, non-ambiguous snapshot facts and the applicable Feature 012 disclosure reference.
- **FR-073**: OG, SVG, and share-manifest URLs MUST include the semantic content digest of the complete imported-owner snapshot; a profile-version token MAY accompany it but MUST NOT replace it, and caches MUST never serve bytes whose embedded facts do not match the URL digest.
- **FR-074**: Historic asset verification MUST reproduce or verify the named snapshot, renderer version, digest, and source evidence without reading current profile state.
- **FR-075**: Public sales and feedback MUST remain buyer-anonymous until GATE-018-006 closes; no representation may expose buyer identity merely because Feature 015 stores it.
- **FR-076**: Public feedback aggregation MUST remain absent until GATE-018-007 defines eligibility, weighting, suppression, and display; invented averages are forbidden.
- **FR-077**: Profile HTML, Markdown, JSON-LD, OG, SVG, shares, sitemaps, events, caches, logs, and telemetry MUST apply explicit public-field allowlists and negative buyer/secret fixtures.
- **FR-078**: The profile page MUST satisfy WCAG 2.2 AA, keyboard and screen-reader operation, 320 CSS-pixel layout, 400% zoom, reduced motion, target size, visible focus, semantic headings, and zero layout shift from live patches.
- **FR-079**: The root profile MUST remain explicitly classified runtime-free: with JavaScript disabled, HTML MUST include complete identity, links, disclosures, availability, price/slot facts, canonical, alternate Markdown link, and honest freshness; a bounded plain live/control script MAY progressively enhance it, but framework hydration MUST NOT be required.
- **FR-080**: JSON-LD MUST derive from the snapshot, use verified eligible identity links only for `sameAs`, omit paid-only expertise claims, and never imply Ever Now warrants quality.
- **FR-081**: Feature 018 MUST supply Feature 016 only canonical, indexable, public profile URLs and source-derived `lastmod`; aliases, errors, unpublished/retired states, old identity lineages, and private variants are ineligible.
- **FR-082**: At 100,000 eligible profiles, deterministic profile sitemap chunks MUST contain at most 10,000 URLs, cover each eligible canonical exactly once, and remain under protocol count and byte limits.
- **FR-083**: Scale verification MUST cover profile composition/query plans, eight-link profiles, schedule overrides, sitemap enumeration, cold/warm caches, stampede, invalidation fanout, redirect throughput, renderer CPU, restart, rolling restart, and soak; the deterministic corpus MUST be isolated from public production reads and no `seed_*` provenance may satisfy publication or sitemap eligibility.
- **FR-084**: Release evidence MUST fail for skipped, pending, retried-only, wrong-SHA, wrong-corpus, missing negative control, stale owner contract, or missing real-Postgres/real-route results.
- **FR-085**: Tag-rank entries MUST be imported unchanged from Feature 006 with canonical tag identity, period/day, human-or-agent board, unscoped-or-locale scope, one-based position, paid-rank amount/currency, source version, and `as_of`; Feature 018 MUST NOT rerank or infer missing dimensions.
- **FR-086**: Every profile mutation response MUST be the exact Feature 011 `ActionRun` projection, with any profile result only inside its `safe_result`; Feature 018 MUST NOT return a second mutation status, collapse continuation/provider/application dimensions, or claim success before the dispatcher commits.
- **FR-087**: Release and route activation MUST consume a machine-readable dependency lock for Features 003, 006, 007, 009, 010, 011, 012, 015, 016, 017, 019, 020, and 024 containing package/contract digests and compatibility state. Missing, stale, mixed-generation, or incompatible dependencies MUST disable only the affected section or route and fail release evidence; F010 is explicitly `not_applicable` to payout/profile state because Feature 018 exposes no outward-money surface.
- **FR-088**: `track_record` MUST remain null until Feature 015 publishes an exact reciprocal public aggregate schema and Feature 019/GATE-018-007 publish display eligibility. Feature 018 MUST NOT invent `sold_duration`, `earned`, buyer-cohort, rating, basis, or payout-like fields from ledger/provider/history rows.
- **FR-089**: Feature 024 MUST consume `public-profile.v1` without renaming, reducing, recomputing, or adding semantic fields. Its reviewed divergent `profile-card.schema.json` MUST fail the dependency lock and keep the portable profile card disabled until it is replaced by an exact serializer projection or a machine-declared pure subset.
- **FR-090**: Under D77, public/profile/share schemas MUST expose no payout rail, external account, available balance, payout status, withdrawal action, or facilitated-rail control. Historic earned/sold facts, once reciprocally published, MUST be labelled settled non-reversed aggregates and MUST NOT imply funds held by Ever Now or available for payout.
- **FR-091**: A purchase action MUST be null unless the same snapshot imports the exact Feature 003 slot start/end/commitment/block price, exact registered Feature 011 action/version/manifest digest, and exact Feature 012 applicable package plus all required acts including D89. Its machine contract MUST state `sale_unit=block` and `unused_time_refund=none`; no metered or partial-refund field may exist.
- **FR-092**: OAuth start/callback MUST use a strict versioned state/PKCE contract binding intent, existing Feature 011 action run, seller, link/version/destination fingerprint, provider, exact redirect origin/path, audience, nonce, PKCE S256 challenge, issue/expiry, and one-time state digest. Callback query accepts exactly one of `code` or `error`, consumes state once, cannot accept a caller destination, and returns `private, no-store` on every success/error.
- **FR-093**: After bounded syntax parsing, every unknown, invalid-signature, expired, revoked, stale-destination, ineligible, or unsafe `/out` context MUST return the same status/body/header class. Rate limiting and dependency outage MUST not become a link-existence oracle, and a redirect `Location` MUST be HTTPS unless a separately approved HTTP compatibility policy is present in the dependency lock.
- **FR-094**: Strict contract validation MUST enforce paired availability instants/commitment, exact ordered seven-rung Feature 003 ladder/durations, section/provenance consistency, content-addressed share URLs, and null purchase action whenever any required owner contract is unavailable. Semantic checks not expressible in JSON Schema MUST run in the contract verifier with known-bad controls.
- **FR-095**: The release manifest MUST be strictly schema-valid and semantically bind one repository, exact implementation SHA, package fingerprint, dependency-lock digest, decision digest, corpus digest/count, tool versions, commands, artifacts, and required successful lanes in one run. Known-bad fixtures for wrong SHA, skipped/pending lane, stale dependency, enabled unresolved gate, missing negative control, and undersized corpus MUST each make the verifier fail.

## Success criteria

- **SC-001**: For 1,000 deterministic mutations, all eight declared representations resolve to one profile version/digest with zero unexplained semantic mismatch.
- **SC-002**: Concurrency tests produce exactly one successful commit for the same expected version and return 412 for every stale competitor, with zero partial rows or orphan invalidations.
- **SC-003**: Crash/restart tests converge every cache and representation on the committed version with zero duplicate profile versions, assets, or public click increments.
- **SC-004**: Route matrices return the exact expected status/canonical/indexing result for every reserved, malformed, mixed-case, encoded, alias, unheld, unpublished, published, moderated, retired, released, and independently reissued fixture, with zero retirement-reason or prior-lineage fact leakage.
- **SC-005**: DST gap/fold, leap-day, zone-change, override, overlap, and lead-cap suites accept every valid fixture and reject every invalid fixture without guessed instants.
- **SC-006**: URL and verification suites reject 100% of malicious-scheme, credential, bidi, control, private-address, DNS-rebinding, redirect-chain, nonce-replay, subject-swap, destination-swap, key/version, and expiry fixtures while valid controls pass.
- **SC-007**: Redirect tests prove every successful `Location` is bound to the stored destination and signed public context, every failure has zero public count effect, and p95 latency is below 50 ms at scale.
- **SC-008**: Public-field scans find zero buyer identity, account/session/credential, provider token, private verification subject, IP, raw user agent, payment id, or stable visitor id across every representation and evidence fixture.
- **SC-009**: Content-hash tests prove old OG/SVG/share URLs remain verifiable for their named snapshot and current pages never reference stale-version bytes.
- **SC-010**: No-JavaScript tests find complete meaningful content and ordinary-link navigation for every public state, while live loss produces a visible accurate `as of` state.
- **SC-011**: Automated and manual accessibility checks report zero WCAG 2.2 AA violations across desktop/mobile, zoom, keyboard, screen reader, and reduced-motion matrices.
- **SC-012**: The 100,000-profile corpus produces exactly ten full 10,000-entry profile sitemap chunks at the boundary, with zero duplicates, omissions, ineligible URLs, or protocol-limit breaches.
- **SC-013**: `EXPLAIN (ANALYZE, BUFFERS)` evidence shows bounded indexed plans for profile, links, schedule, proof lookup, sitemap enumeration, and redirect lookup on the exact release corpus.
- **SC-014**: Cache stampede/fanout/soak evidence shows no cross-handle, cross-version, cross-representation, or stale-overwrite contamination under approved budgets.
- **SC-015**: HTML, Markdown, REST, and MCP link destination sets are equal; OG/SVG/share intentional subsets are machine-declared and contain no extra fact.
- **SC-016**: Every money-capable representation carries the same Feature 003 concrete slot start/end, block duration/price, D89 no-unused-time-refund copy, and Feature 012 disclosure version before an action link, with no metering or partial-refund field.
- **SC-017**: Strict AJV accepts every positive fixture and rejects every paired negative fixture; Redocly reports zero errors and zero warnings.
- **SC-018**: Compatibility tests prove current public reads and `/t` aliases remain usable during additive rollout, ambiguous legacy owner writes fail closed, and rollback preserves evidence/data.
- **SC-019**: Self-host verification passes with app plus Postgres and without proprietary cache, analytics, provider verification, calendar, object storage, MCP, or image CDN dependencies.
- **SC-020**: Aggregate release verification rejects skipped, pending, stale, wrong-SHA, wrong-approval-gate, or missing-control evidence and accepts only the pinned implementation revision.
- **SC-021**: For every deterministic Feature 006 mutation, HTML, Markdown, REST, MCP, and JSON-LD expose the same ordered tag-rank facts and provenance, while OG/SVG/share manifests declare any intentional exclusion and no profile code recomputes a position.
- **SC-022**: Before reciprocal Feature 011 registration, every profile mutation and OAuth continuation is unmounted or returns `feature_dependency_unavailable`; after registration, 100% of responses validate as exact `ActionRun` projections and no local success state exists.
- **SC-023**: Dependency-lock tests accept the exact compatible set and reject missing F019, current divergent F024 profile-card shape, an invented F015 aggregate, a stale F012 package without D89, and every digest or generation substitution.
- **SC-024**: OAuth tests reject 100% of state swaps, action-run/seller/link/provider/origin/audience/nonce/PKCE mismatches, duplicate code+error, reuse, expiry, and caller-controlled destinations while valid GitHub and Google controls complete once.
- **SC-025**: Static/schema/API/MCP/HTML/share scans find zero upload surfaces, `pricing_mode`, meter state, partial-refund branch, buyer identity, payout rail/control/balance, or provider secret; each deliberately injected forbidden field turns the gate red.
  - **D109**: the upload scan allows exactly the avatar route (`PUT /v1/my/avatar`) and any Feature 027 route once approved, and finds zero upload fields in profile, link, verification and share inputs; an injected upload field in the profile command turns the gate red.
- **SC-026**: The executable release verifier accepts one complete same-SHA 100,000-profile evidence bundle and rejects every declared false-pass mutation independently.

## Approval gates

- **GATE-018-001 — Typed-link registry and caps**: approve link types, seller-kind vocabularies, per-type metadata, allowed schemes/ports, and whether the confirmed cap of eight remains. Until then, compatibility types remain readable but new unapproved types are not writable.
  - **Partially covered by D45, D58 and D52 (earlier law)**: typed link entities with a capped count, connect-to-verify, immutable provider ids, `nofollow`. **Still open — not ruled**: the exact registry, schemes/ports and whether the cap stays at eight.
- **GATE-018-002 — Verification proof lifecycle**: D45/D58 already settle GitHub OAuth, Google/YouTube OAuth, own-domain link-back/well-known/DNS, signed agent challenge, LinkedIn as unverifiable, immutable provider ids, and positive-only display. Still to be approved: recheck cadence, proof expiry, provider-disconnect semantics, and which successful proof methods may earn `me`/structured-data identity assertion; Facebook/X and every additional provider stay absent until separately ruled.
  - **Partially covered by D58 and D45 (earlier law)** as stated. **Still open — not ruled**: recheck cadence, proof expiry, disconnect semantics, `me` eligibility, Facebook/X.
- **GATE-018-003 — Schedule defaults**: approve default zone/ranges, whether overnight ranges are split or refused, DST-fold choice UX, and override/count caps. Until then, no schedule is defaulted and explicit valid schedules only are published.
  - **Still open — not ruled**.
- **GATE-018-005 — Attribution dimensions, retention, and abuse policy**: approve exact signed `ever_now_v=2` public fields, signature/expiry/key-overlap policy, raw-security and aggregate retention, geo/ASN granularity, seller-visible dimensions, rate limits, bot/prefetch classification, replay/dedup window, and alert thresholds. Unapproved fields and public counts are absent; the implementation may fail closed without inventing a threshold.
  - **Partially covered by D52, D33, D45 and D74 §2.22 (earlier law)**: outbound clicks are instrumented, never obstructed, `nofollow`, cookieless. **Still open — not ruled**: signed fields, retention, geo/ASN granularity, thresholds.
- **GATE-018-006 — Buyer publicity opt-in**: approve consent scope, evidence/version, revocation effect, historic behavior, and surfaces. Until then, every buyer is anonymous publicly.
  - **Partially covered by D74 §2.14 (earlier law)**: bidder identities are hidden and an opt-in to be named exists later. **Still open — not ruled**: consent scope, evidence, revocation, surfaces.
- **GATE-018-007 — Public feedback aggregation**: approve eligible states, weighting, linked-account exclusion, minimum cohort, moderation/appeal effect, and display copy. Until then, no aggregate rating is serialized.
  - **Partially covered by D5, D10 and D57 (earlier law)**: transaction-gated, double-blind, linked-party exclusion. **Still open — not ruled**: weighting, minimum cohort, moderation/appeal effect, copy.

## Assumptions and dependencies

- Feature 009 will expose one authoritative public seller/handle state; until it does, the current profile/listing existence union is confirmed compatibility behavior, not target authority.
- Feature 017 owns retirement/reissue state and the private account-holder notice; Feature 011 owns the distinct audited staff release authority. Feature 018 consumes those results and owns only the public route, representation, cache, and sitemap consequences.
- Current Feature 011 has no reciprocal `profile.replace`, `profile.link_verification.begin`, or `profile.link_verification.revoke` registry entries. All Feature-018 mutation adapters therefore remain `feature_dependency_unavailable` until F011 publishes the exact action/version/manifest/side-effect tuples; Feature 018 MUST NOT create a local authorizer or dispatcher to bypass that gate.
- Current Feature 012 predates D89 and therefore does not publish the exact block-sale/no-unused-time-refund act. A profile may show non-actionable offer facts, but a purchase link remains null until that reciprocal legal contract is republished.
- Current Feature 015 describes public aggregates only generically and publishes no concrete track-record schema. Current Feature 024 publishes a reduced renamed profile-card schema instead of consuming `public-profile.v1`. Both mismatches are explicit dependency-lock failures, not permission to copy or map an approximate shape.
- No canonical Feature 019 package exists at this review point. Public moderation, click aggregates, and feedback aggregates therefore stay unavailable.
- Feature 003 will expose exact slot and ladder facts rather than requiring profile code to recalculate them.
- Feature 019 and its approval gates must exist before public click counts or analytics dimensions can be declared complete.
- Feature-018 link-verifier results are authenticated internal inputs; provider credentials live only in its secret-backed adapter configuration, and short-lived user/provider tokens are never retained after bound identity derivation.
- The attribution v2 field names and signing construction in the machine contract are a **PROPOSED** technical replacement for unsigned v1; GATE-018-005 may change the dimensions without permitting unsigned production redirects.
