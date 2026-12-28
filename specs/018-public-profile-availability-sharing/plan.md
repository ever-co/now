# Implementation Plan: Feature 018 Public Profile, Availability, Attribution, and Sharing

**Specification**: [spec.md](spec.md)

## Summary

Replace the current independently assembled profile surfaces with one versioned `PublicProfileSnapshot` composed in the existing Rust API. Keep current public routes and add compatibility-safe fields/commands. Persist profile version, normalized links, manual availability, verification references, and a minimal outbox invalidation in the profiles plugin transaction. Render HTML, Markdown, REST, MCP transport input, JSON-LD, OG PNG, SVG badge, and share downloads as pure consumers. A separate Feature-018 link-verifier plugin performs bounded third-party work through a T1 port; Feature 022 owns calendars, Feature 020 transports, Feature 024 owns portable embeds/assets, and Feature 019 defines counters.

## Technical context

- Rust/Axum/SQLx/Postgres backend; SolidStart/TypeScript web.
- Existing plugin seams: `crates/plugins/profiles`, `crates/plugins/share`, `crates/api`, `crates/realtime`, `apps/web`.
- No new process, queue, database, cache requirement, or external runtime.
- Public reads remain usable with app plus Postgres. Optional cache/object storage/provider integrations degrade without changing truth.
- Contract versioning is additive under `/v1`; breaking wire changes require a new major contract or explicit compatibility window.

## Constitution and scope gates

| Gate | Plan response |
|---|---|
| Everything is a plugin | Profiles owns aggregate data; share owns pure rendering; all other owners meet through contracts/events. |
| No plugin-to-plugin dependency | Shared public types/events live in `crates/contracts/profile`; API composition imports plugin contracts at the composition root. |
| No new service/shadow state | Existing API composes; outbox invalidates; caches are disposable. |
| Performance | Real 100k profiles/800k links; bounded keyset sitemap/profile reads; sub-50ms `/out` p95. |
| Real time | SSR complete; Feature 004 events invalidate/re-read; explicit `as_of` degradation. |
| Money | Profile never calculates or mutates money; Feature 003/010 values are imported as minor+currency. |
| Self-host | Postgres is sufficient; provider/calendar/image-store integrations are optional. |
| Spec/docs/tests | All requirements trace to implementation task and executable evidence. |

## Architecture

```text
Feature 009 identity/handle ----\
Feature 003 offer/slot ----------\
Feature 006 rank -----------------\
Feature 015 track record ----------> existing API composition -> PublicProfileSnapshot v1
Feature 012 disclosure -----------/                   |          |        |
profiles aggregate --------------/                    |          |        +-> OG/SVG/share pure input
                                                     |          +----------> HTML/Markdown/JSON-LD
                                                     +---------------------> REST -> F020 MCP transport

profile command -> profiles transaction -> profile/version/evidence + outbox event
                                                        |
                                                        +-> F004 delivery -> CAS invalidation/re-read

F018 link-verifier plugin -> authenticated result -> profiles transaction
F022 calendar runtime ------> normalized busy facts -> F003 availability composition
F019 analytics definitions <--- async redirect/instrumentation event
```

## Contract strategy

- `contracts/public-profile.schema.json` is the canonical public snapshot and the REST/MCP object.
- `contracts/profile-command.schema.json` defines optimistic-concurrency commands and authenticated Feature-018 link-verifier results.
- `contracts/outbound-attribution.schema.json` defines signed `ever_now_v=2` destination parameters.
- `contracts/profile-event.schema.json` defines the minimal invalidation event.
- `contracts/oauth-continuation.schema.json` defines the restricted one-time state/PKCE/action-run binding; callback query values are never authority.
- `contracts/feature011-action-run.schema.json` is the exact consumer projection of F011 run truth; profile results live only inside `safe_result`.
- `contracts/dependency-lock.schema.json` makes reciprocal compatibility executable and keeps F011/F012/F015/F019/F024 mismatches fail-closed.
- `contracts/feature018-evidence.schema.json` plus `contracts/verify-release-evidence.mjs` reject same-run/SHA/corpus/dependency/control false passes.
- `contracts/openapi.yaml` documents current reads/redirect plus additive seller-scoped commands and the legacy adapter.
- Positive and negative fixtures are strict-AJV inputs with their expected validity recorded in `contracts/README.md`; OpenAPI composes the same schemas by relative reference.

Mutation operations are dormant until F011 publishes exact profile action registry entries and manifest digests. Once compatible, every mutation response is F011 `ActionRun`; there is no Feature-018 status/result state beside its safe result. Purchase links are independently dormant until exact F003 slot truth and a republished F012 package containing the D89 act are locked. The current F015 track-record proposal, missing F019 aggregation/moderation contract, and divergent F024 profile-card shape remain disabled dependency states rather than approximate mappings.

## Phased delivery

### Phase 0 — Gate and compatibility inventory

Record the current route/status/header/field matrix, synchronize handle/reserved definitions through one generated contract, and add tests that hold current `/t`, listing-only, profile-only, and available-handle behavior. No new data is public in this phase.

### Phase 1 — Canonical contract and aggregate version

Add the shared profile contract, additive migration for aggregate versions and audit metadata, authoritative Feature 009 identity adapter, and one API composer. Preserve current JSON fields during compatibility while adding the versioned envelope.

### Phase 2 — Normalized links and safe commands

Normalize/bind destinations, preserve the confirmed eight-link compatibility cap, change the registry/cap only after GATE-018-001, introduce seller-scoped versioned writes, keep `/v1/my/profile` as an unambiguous adapter, and apply idempotency/412 behavior. Existing unsafe values are quarantined by migration classification rather than silently rewritten.

### Phase 3 — Schedule and offer composition

Persist explicit manual schedule and overrides, validate DST/lead invariants, and import exact ladder/slot facts from Feature 003. Do not integrate Google Calendar.

### Phase 4 — Verification seam

Create one-time intents and an authenticated result application path. The separate Feature-018 link-verifier plugin owns every network/provider action through a versioned contract; the profiles plugin is network-denied. OAuth uses exact same-origin redirect inventory, one-time state, nonce, audience, action-run binding, and PKCE S256. Publish positive verification only after bound evidence commits; revoke through a versioned state change. Provider lifecycle behaviors still under GATE-018-002 stay disabled.

### Phase 5 — Serializer conversion

Convert REST/MCP, HTML, Markdown, JSON-LD, OG, SVG, and share kit to the snapshot. Public purchase actions carry exact Feature 003 slot/block values and every exact Feature 012 decision-point act, including D89, before a URL exists; none gains a `pricing_mode` or meter. Track record, moderation, counters, and portable card stay unavailable behind their reciprocal locks. Add semantic parity manifests/tests and seller-text injection protections. Content-address images/assets.

### Phase 6 — Signed `/out` and instrumentation

Implement version-2 canonical attribution, destination binding, key rotation seam, early failure ordering, no-store headers, and asynchronous Feature 019 event handoff. Retain unsigned compatibility only as explicitly bounded read migration; never treat it as the required production contract.

### Phase 7 — Cache, realtime, sitemap, and scale

Commit minimal invalidation events, CAS cache watermarks, profile sitemap enumeration for Feature 016, 100k corpus/query plans, load/fault/restart/soak, accessibility/no-JS, and exact release evidence.

## Data migration and compatibility

1. Add columns/tables without deleting current profile/link data.
2. Classify existing URLs through the new normalizer. Safe canonical matches keep link ids/click history; ambiguous/unsafe rows become restricted migration exceptions and are not redirected until seller confirmation.
3. Derive authoritative kind/operator from Feature 009. Disagreement is audit-visible; the editable legacy kind is not serialized.
4. Seed aggregate version/digest deterministically from current eligible rows; do not generate public events for backfill.
5. Keep `GET /v1/profiles/{handle}`, `PUT /v1/my/profile`, `/out/{id}`, root/Markdown, `/t`, OG, and badge routes. Add fields/headers and adapters rather than replacing routes.
   The legacy owner response retains its current unfiltered `clicks` field as labelled compatibility data; the seller-scoped result separates public snapshot from private editor links and leaves the canonical click aggregate null until Feature 019/GATE-018-005 close.
6. Deploy producers before consumers; consumers accept old and new during the bounded compatibility window. Rollback disables new consumers and purges their cache variants without dropping additive data/evidence.

## Failure ordering

### Profile mutation

`authenticate -> authorize seller -> resolve legal/approval gates -> parse/normalize -> compare version -> idempotency check -> validate all sections -> transaction rows/version/audit/outbox -> commit -> response -> async delivery`

No cache/event is published before commit. No provider/domain/ledger action exists in this feature.

### Verification result

`parse bounded callback -> lock one-time state -> authenticate F018 verifier issuer/version/key -> verify fixed origin/path + action-run/seller/link/provider/audience/nonce/PKCE/expiry -> consume state -> provider exchange in connector -> compare immutable subject/link/version/fingerprint -> idempotency -> transaction evidence/state/version/outbox -> commit -> resume exact F011 run`

No public badge changes before all bindings pass.

### `/out`

`bounded syntax -> version/key/signature/expiry -> link/profile/version/fingerprint -> destination re-normalization/eligibility -> one generic semantic-failure class OR safe HTTPS Location -> return 302 -> enqueue privacy-safe instrumentation`

Every semantic failure after bounded syntax has the same status/body/headers and zero public count effect, including unknown id and invalid signature. Instrumentation failure never changes a correct redirect.

## Test strategy

- Unit/property: canonical serialization, digest, Unicode/control/bidi escaping, URL normalization, signed-field framing, DST gaps/folds, schedule range normalization, Markdown delimiting, JSON-LD mapping, SVG/OG escaping.
- Real Postgres: migrations, cap/invariants, version races, conflicting idempotency, link preservation/replacement, proof replay/revocation, transactional outbox, crash/restart.
- HTTP: raw statuses/headers/canonicals/media negotiation, redirect-follow disabled, no-store/noindex, conditional GET, 412/409/422/429/503.
- Browser: logged-out, no-JS, mobile/zoom, keyboard/screen-reader/axe, hostile content, current/degraded live state, share download.
- Parity: mutation-driven semantic equality for HTML/Markdown/REST/MCP and declared OG/SVG/share subsets at exact profile version.
- Scale: 100k profiles, 800k links, schedule overrides, 10k sitemap chunks, hot profiles, cold/warm caches, stampede, fanout, redirect p50/p95/p99, rolling restart and soak.
- Security/privacy: SSRF/open redirect/DNS rebinding/provider replay/signature/key rotation; public-field scans and negative fixtures.
- Reciprocity: exact dependency-lock digests, consumer/source schema comparison, blocked-route inventory, and deliberate stale/mixed-generation controls for F007/F011/F012/F015/F017/F019/F020/F024.
- Product-law absence: D77 payout fields/actions/rails, upload fields in profile, link, verification and share inputs (D87; the avatar route and approved Feature 027 routes are allowed surfaces under D109), D89 `pricing_mode`/meter/partial refund, buyer identity, and provider secrets each have an injection control.
- Evidence: skipped/pending/wrong-SHA/wrong-corpus/missing-control lanes fail aggregate release.

## Observability

- Metrics: composition duration/result by section availability, cache hit/version, invalidation lag/gap, renderer duration/failure, `/out` decision/latency by non-sensitive reason, verification intent/result/replay, sitemap enumeration/chunk size.
- Logs: correlation id, public seller/link ids where necessary, contract/profile versions, reason code, and hashed evidence reference; never seller destinations in routine redirect logs, buyer identity, IP, raw UA, tokens, challenges, or provider subjects.
- Traces: existing request/outbox spans with feature/version attributes; no payload capture.
- Alerts and numeric thresholds remain GATE-018-005/Feature 019 where product/abuse meaning is involved.

## Rollout and rollback

1. Land schemas/migrations dormant and validate existing rows.
2. Dual-read new composer against current outputs without serving it; compare semantics.
3. Serve versioned JSON/headers, then HTML/Markdown, then image/share projections.
4. Enable seller-scoped writes after 412/idempotency/recovery evidence.
5. Enable only D58-ruled methods with registered Feature-018 link-verifier issuer keys; GATE-018-002 gates lifecycle/structured-data semantics, not the settled provider-mechanism mapping.
6. Enable signed `/out` after key rotation, negative security, latency, and privacy evidence; keep explicit bounded compatibility metrics.
7. Add profile sitemap chunks to Feature 016 only after publication eligibility and 100k boundary proof.
8. Roll back consumer-first; stop new representation/redirect variants, purge cache by contract version, preserve data/evidence, and keep old routes readable. No destructive migration rollback.

## Approval-gate stop points

- GATE-018-001 blocks unruled link types/caps; GATE-018-002 blocks unruled lifecycle/structured-data behavior while D58's named mechanisms remain binding.
- GATE-018-003 blocks default schedule values, not explicit schedule validation.
- GATE-018-005 blocks final attribution dimensions/retention/public counters and abuse settings.
- GATE-018-006/007 block buyer naming and public feedback aggregates.
- F011 profile action registration, F012 D89 act, F015 public aggregate, F019 moderation/analytics, and F024 exact serializer composition are reciprocal contract gates; no product choice is inferred from their current absence.

No implementation milestone may replace these gates with a convenient constant.
