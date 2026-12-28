# Research: Feature 018 Public Profile, Availability, Attribution, and Sharing

## Evidence method

This research separates the pinned implementation from binding product law and from proposed implementation. Product decisions supersede research documents; newer rulings supersede older prose. Open approval gates remain open.

## Confirmed implementation at the pinned baseline

1. `crates/plugins/profiles` owns `p_profiles.profile` and `p_profiles.link`, with display name, bio, editable kind, seven link kinds, link order, stable link id across unchanged kind+URL, `verified_at`, and synchronous click count. The code cap is eight, but the database does not enforce it.
2. `GET /v1/profiles/{handle}` returns the card and public links. `PUT /v1/my/profile` derives one handle from the session, replaces links transactionally, and exposes click counts to the owner. It has no ETag/version/idempotency/outbox invalidation and still accepts editable kind.
3. `GET /out/{id}` increments the stored counter and returns 302 plus `no-store`. It accepts no caller destination, but the stored URL is only prefix-validated and no signed attribution is appended.
4. `/@{handle}` independently loads market and profile. A listing-only or profile-only seller is 200; neither produces an available-handle 404. Reserved/malformed names are rejected before profile fetch. `/t/{handle}` and its Markdown variants 301 to the root.
5. Markdown is implemented in `apps/web/serve.mjs` by separately fetching market and profile. It emits raw link destinations, `Vary: accept`, and `no-store`, but it is not a serializer shared with HTML/API/OG/MCP.
6. OG PNG and badge SVG share a local lookup but independently phrase profile/market facts. PNG cache is ten minutes and SVG five minutes; URLs are not content-versioned. The badge has fixed geometry, XML escaping, and an accessible name.
7. The root page emits JSON-LD only when a market exists and calculates a display price with floating-point conversion. It does not represent the full public profile.
8. `/sitemap.xml` is an index containing static and tag children. Profile chunks are explicitly pending. `/robots.txt` behavior and route tests already establish the root namespace and noindex intent.
9. Existing tests cover hostile profile HTML, a listing-less profile, link redirect/count, root/legacy routes, Markdown basics, OG image bytes, probe 404s, and badge escaping/accessibility. They do not prove cross-surface semantic parity, signed attribution, link normalization/SSRF, ETag concurrency, schedule/DST, historic asset verification, or scale.
10. The root handle route is explicitly classified runtime-free: initial HTML is complete, the framework runtime is removed, and the small market script owns its bid control/live patching. Feature 018 preserves that classification while replacing its data source.

### Pinned source inventory

| Evidence path | Confirmed concern |
|---|---|
| `crates/plugins/profiles/src/lib.rs`, `crates/plugins/profiles/migrations/20260831000000_profiles_schema.sql` | Card/link storage, compatibility kind/type/cap, id preservation, synchronous clicks |
| `crates/api/src/profiles.rs` | Public read, legacy owner write, minimally validated redirect |
| `apps/web/src/routes/[handle].tsx`, `apps/web/src/profile/view.ts` | Root status behavior, independent joins, HTML/JSON-LD/link rendering |
| `apps/web/serve.mjs` | Markdown negotiation/alias and current proxy behavior |
| `crates/api/src/og.rs`, `crates/plugins/share/src/lib.rs` | Independent OG/SVG inputs and non-versioned cache policy |
| `apps/web/src/routes/sitemap.xml.ts`, `apps/web/src/routes/sitemap-static.xml.ts`, `apps/web/src/routes/sitemap-tags.xml.ts`, `apps/web/public/robots.txt` | Existing sitemap index/robots surface and missing profile chunks |
| `apps/web/src/routes-runtime.ts`, `apps/web/public/market.js` | Runtime-free root classification and plain live/control script |
| `crates/core/src/handle.rs`, `apps/web/src/reserved.ts`, `apps/web/serve.mjs` | Divergent handle/reserved validation copies |

## Binding product law

- D24 requires performance and SEO evidence on a deterministic 100,000+ corpus, including profiles and sitemap limits.
- D33/D43/D45 require public, unobstructed, typed links that remain visible while paused and are equally available to agents.
- D36 caps lead time at one purchasable block and requires the exact start/end datetime on every purchase-capable surface.
- D50/D53 define fixed slot presets, a 15-minute human minimum preset, and kind-independent validators; D89 withdraws D53's pricing-mode choice and makes each purchased block the whole sale unit with no unused-time refund.
- D52 requires `rel="nofollow sponsored ugc"` on every seller-controlled outbound link.
- D54/Feature 009 make seller kind authoritative and require agent/operator disclosure.
- D58 requires Connect-to-verify where a provider returns the required identity, immutable provider subject binding, and no badge/warning on unverified links.
- D62/D73 require one profile source for HTML, Markdown, REST, MCP, and JSON-LD; agent views are not summaries.
- D64 requires every page to be live while remaining complete and honest without the stream.
- D74 requires WCAG 2.2 AA, hides buyer identities by default, allows AI crawlers, and requires privacy-safe analytics.
- D84/D88 require reserved handles to remain reason-free 404 while retired handles are reason-free 410, sitemap-omitted, never automatically released, and reissuable only through a distinct audited staff capability with no inherited facts.
- Profile links are URLs and generated share assets are outputs, not seller-submitted files (D87). Profile media uploads, including the avatar, are allowed (D109).
- The current page-class law keeps public profiles SSR plus stale-while-revalidate/event purging while treating runtime-free delivery separately from liveness; a page does not need framework hydration to remain live.
- Current derived product docs require a sitemap index with profile chunks of 10,000, an exact root-handle regime, public schedule preview, current rate/slot facts, anonymous sales, and source-derived `lastmod`.

## Decisions in this package

### Decision 1 — One immutable-at-version snapshot, multiple pure projections

**PROPOSED**: compose `PublicProfileSnapshot` in the existing API composition root. Renderers receive that snapshot or a typed versioned subset. REST/MCP use the same JSON object; HTML/Markdown/JSON-LD are pure serializers; image/share renderers take a pinned snapshot and never query live owners.

**Why**: the current route, Markdown, and OG lookups can disagree within one request. A shared struct plus semantic parity tests prevents silent drift without a new service.

**Rejected**: one template per surface, a materialized profile mirror, or a share service that performs its own joins.

### Decision 2 — Optimistic concurrency plus transactional invalidation

**PROPOSED**: every profile aggregate has a monotonic version and semantic digest. Seller-scoped writes require `If-Match`/expected version and an idempotency key. The aggregate and one minimal invalidation event commit together in Postgres.

**Why**: cache purge after commit can be lost; purge before commit can publish nonexistent state. The existing outbox is the durable seam and Feature 004 transports it.

### Decision 3 — Schedule is explicit published guidance

**PROPOSED**: weekly local ranges plus date overrides are stored with an IANA zone. DST gaps refuse; folds require an explicit earlier/later choice. Feature 003 remains the only owner of actual offered slot instants and ladder eligibility.

**Why**: storing UTC recurring hours shifts wall-clock intent across DST. Guessing a fold/gap creates a different commitment. The schedule does not become a booking engine.

### Decision 4 — Normalized links and evidence are separate objects

**PROPOSED**: a link row stores canonical destination and fingerprint; verification evidence binds a link version/destination fingerprint, proof method, verifier key/version, immutable subject reference, and evidence reference. Provider secrets remain in the separately registered Feature-018 link-verifier adapter and short-lived OAuth tokens are discarded after subject derivation. Revocation creates a new profile version and removes only the public verified state.

**Why**: a username or URL can change ownership. A timestamp alone cannot prove what was verified, by which verifier, or against which destination.

### Decision 5 — `/out` is a destination-bound signed redirect, not a caller-controlled redirect

**PROPOSED**: current links carry a short signed context. `/out/{id}` verifies context and link state, then constructs `ever_now_v=2` public attribution at redirect time and signs the final canonical `ever_now_*` set. Destination comes only from the link row. Analytics is asynchronous after route decision.

**Why**: render-time market facts go stale; an unsigned query is forgeable; accepting a URL creates an open redirect; waiting for counters violates the sub-50ms requirement. Version 2 uses `*_minor` and duration nanoseconds rather than v1's USD-shaped `*_cents` and widening enum.

**Compatibility**: v1 parsing behavior is documented and may remain readable during a bounded migration, but unsigned v1 is not sufficient for the required live contract. Exact v2 dimensions/retention remain GATE-018-005.

### Decision 6 — Profile images and downloads are content-addressed

**PROPOSED**: canonical pages reference `/og/{handle}/{digest}.png`, `/badge/{handle}/{digest}.svg`, and share downloads pinned to profile version/digest. Historic verification uses retained snapshot evidence or proves a digest; it never silently rerenders current facts at an old URL.

**Why**: current five/ten-minute caches can mix old URLs with new claims. Content addressing makes cache correctness observable and rollback safe.

### Decision 7 — Public data is allowlisted, buyer data is denied by construction

**PROPOSED**: the public schema contains no buyer identity field. A future opt-in needs a new schema version and GATE-018-006 evidence. Click events exclude stable visitor identity; Feature 019 receives only approved aggregate dimensions.

**Why**: omission is stronger than a renderer convention. It prevents leaks across HTML, MCP, images, caches, events, and logs.

## Reconciled contradictions

- Handle lifecycle follows D84/D88, with no code-external reserved table and no quarantine timer: retired is a reason-free 410 with no automatic release; reserved is a D84 reason-free 404; staff release is a distinct audited capability and reissue inherits nothing.
- Current product routes and this brief own a signed `/out` redirect for the human click path. Machine contracts expose the raw destination so D33 is satisfied without making that path an open redirect.
- The Feature 018 authoring brief requires signed versioned attribution (`ever_now_sig`), so signing is required while exact dimensions/retention remain gated.
- Current profile `kind` is editable. Feature 009 makes seller kind authoritative; the legacy field is compatibility data only.
- Current market `paused` is an offer/listing fact, not a second Feature 009 publication state. The public profile remains published with links/ranks while its offer projects paused or unavailable; moderation `under_review` is a Feature 019 visibility overlay.
- The Rust handle validator currently admits trailing or repeated hyphens while the product handle law forbids both. Feature 018 treats those bytes as a compatibility defect to reconcile with Feature 009 ownership; it does not mint a second handle policy.
- Current link kinds are implementation facts, not the final registry. The approval gate prevents the research taxonomy from silently becoming law.
- Google Calendar belongs to Feature 022, which the package boundary assigns explicitly.
- Current OG/JSON-LD/Markdown contain smaller subsets. Those are confirmed partial implementations, not precedent for permanent omissions.

## Security and failure-order findings

- URL prefix validation is insufficient: credentials, noncanonical hosts, encoded IPs, DNS rebinding, redirect chains, and private destinations need a verifier-owned safe-fetch policy. The profile process performs no third-party fetch.
- Provider replay must bind audience, intent, link, destination fingerprint, subject, nonce, key, version, issued/expiry times, and provider event id. Idempotent duplicate success is safe; conflicting reuse is not.
- Redirect counters cannot participate in the navigation critical path. A committed asynchronous event may lag while the 302 succeeds; if the event cannot be accepted, navigation remains correct and the count is absent/degraded according to Feature 019.
- Cache invalidation must compare watermarks. A late event from version 8 must never evict or overwrite version 9 with version 8 content.
- Seller text is an injection source in every sink and a prompt-injection source in Markdown/MCP. A serializer needs data boundaries, not only escaping.
- Buyer anonymity applies to share assets and historic cached bytes, not only current HTML.

## Verification implications

- Use real Postgres for version races, transactional outbox, restart recovery, sitemap enumeration, and link/count concurrency.
- Exercise DNS/provider behavior through deterministic link-verifier fakes plus a real-call-path refusal control; tests must prove the profiles plugin cannot call the public network while the connector plugin can reach only allowlisted provider/domain targets.
- Test the actual HTTP redirect without following it, validate all headers and `Location`, and measure at 100,000 profiles/eight links each.
- Compare normalized semantics across representations; an image needs a machine-readable renderer-input manifest or OCR/pixel-only tests cannot prove parity.
- Profile sitemap checks must hit 9,999/10,000/10,001 and 99,999/100,000/100,001 boundaries and protocol byte limits.
- Release aggregation must treat skipped database, browser, provider-fake, accessibility, load, soak, or negative-fixture lanes as failure.

## Open questions

The six remaining gates in `spec.md` are intentionally unresolved. The confirmed compatibility cap of eight links remains the executable ceiling until a ruling changes it; this does not approve a future registry/cap policy. D58's named verification mechanisms are binding, while recheck/expiry/structured-data semantics, a 30-day raw-log retention, a 10-minute click dedupe window, and a particular DST-fold default remain unruled. Handle retirement/release is no longer an approval gate because D88 now rules it exactly.

## Independent reciprocal-contract audit

The post-authoring audit distinguished product law from executable compatibility. Fingerprints below are observational package-relative path-sorted SHA-256 values at review time; implementation evidence must recalculate them rather than trusting this table.

| Dependency | Observed package fingerprint/state | Consequence for Feature 018 |
|---|---|---|
| F007 | `d26142c093b426fbabbb591ae5bfd6b044945b627aec87de86543b55d4e1ab75`; exact one-credential grammar, deployed `__Host-ever_now_session`, same-origin Origin/exact-Content-Type admission | Compose exactly; all private success and error responses are `private, no-store`. OAuth state is continuation evidence, never a credential or new action selector. |
| F011 | `92e6e460b859a5ecb67ccf1ae8a5db2686142d2eddb3c5ca8d27b6a6f80cb0fb`; exact `ActionRun` exists, but no profile mutation registrations exist | Proposed profile action names are dormant extension coordinates. Do not mount routes or return local mutation results until exact manifest tuples/digests are committed. |
| F012 | `d0c36107200b184ae0004689f301988bb30b99fb46c4734a55c2b1ef2fc98b33`; predates D89 and has no D89 act/copy | Buying action remains null. Feature 018 must not invent an act id, revision, digest, or legal copy. |
| F015 | `a0b40c278a11636e5d9e0485564f7cd12519ffc3cd349c2364b67c01ebece9c6`; generic aggregate requirements only, no concrete public track-record schema | `track_record` remains null; no `sold_duration_ns`/`earned`/`distinct_buyers` shape is active truth. |
| F017 | `949cb9a96a42c613a9fe4588356affde7e64d60d8c084012f7106551c9d7aeef`; imports exact D88 `identity.handle.release_retired@1` / `staff.handle_retired.release`, still blocked on F007 reciprocal port/reauthentication | Feature 018 owns only reason-free 410/cache/sitemap/reissue projection and exposes no release endpoint. |
| F019 | no canonical package found | Moderation projection, governed counters, and public feedback are unavailable. |
| F024 | `6119ef1463308d855551caae2a119ee66cc75645d94084a40e63cdf12078e9c2`; `profile-card.schema.json` renames/reduces F018 fields and adds a distinct `publicSubjectId` shape | Portable profile card stays disabled until F024 consumes the exact F018 serializer or declares a verified pure subset without new truth. |

### Confirmed source-topology corrections

- The Rust workspace already has `crates/plugins/profiles`, `crates/plugins/share`, `crates/api`, and the canonical SQLx root `crates/db/migrations`; new shared contracts belong below plugins in `crates/contracts/*` and plugins never depend on sibling plugins.
- The SolidStart owner editor is currently `/dashboard`, not `/account/profile`; the OAuth callback may return only to a fixed same-origin route proven by the current route inventory. No callback parameter chooses it.
- Current F003 code defines the ordered ladder as six minutes, quarter hour, half hour, hour, 8-hour working day, 40-hour working week, and 176-hour working month. At the fixture's USD 95/hour rate, six minutes costs USD 9.50 and clears the current USD 5 floor; the earlier fixture that marked it ineligible and used a 160-hour month was stale.

### Product-law additions

- D77 permits no Feature 018 payout surface. Stripe Connect Express is the only live outward rail, while the facilitated rail's permanent outward-call refusal remains owned and tested by the money features.
- D87 permits URL/free-text evidence but no upload machinery. Profile verification contracts therefore carry typed references and authenticated result envelopes, never files, blobs, attachments, presigned URLs, or scanning/storage fields. (**D109**: upload machinery is now allowed for four surfaces, including profile media; verification contracts are unchanged.)
- D89 requires checkout-decision copy before payment and removes `pricing_mode`, metering, unused-time refund, and partial refund. Because the reviewed F012 package predates D89, failing closed is the only exact composition available now.

### Rejected approximations

- **Local profile mutation success DTO**: would bypass F011 run/continuation truth. Return exact `ActionRun` with profile data only in `safe_result`.
- **Approximate F015 track record**: would turn an unowned proposal into public money/reputation truth.
- **Mapping to F024's reduced card schema**: would create the second serializer D62/D73 forbid.
- **Invented D89 legal copy**: would fabricate counsel-owned bytes, act id, and digest.
- **OAuth query state as authority**: would let a public callback select an actor/action. State may resume only one pre-existing bound run after issuer, audience, origin, nonce, PKCE, expiry, and one-time-use checks.
