# Feature 022 Security and Privacy Model

## Trust boundaries

- Public clients, MCP clients and the assistant are untrusted requesters. They can request only server-derived eligible filters/actions/rails.
- Canonical Features 006/007/009/010/012/016/018 are upstream domain truth; Feature 019 owns optional first-party metrics/counters. Feature 022 projections cannot grant identity, authority, money truth, eligibility or analytics truth.
- Google and payment gateways are external asynchronous systems. OAuth callback or FreeBusy response acceptance is not availability or business completion.
- Seed source data and calendar credentials are high-risk private data. They never cross a public serializer, search projection, log, metric label or analytics event.

## Threat controls

| Threat | Required control | Failure proof |
|---|---|---|
| Search injection/resource exhaustion | bounded grammar, normalized parameters, indexed plans, timeout/cost caps | adversarial query corpus cannot trigger regex/tsquery/wildcard explosion |
| Stale/private search leakage | allowlisted public projection, version/tombstone dominance, generation switch | correction/delete during rebuild disappears from every surface |
| Cursor tampering | authenticated opaque cursor bound to query/filter/version/snapshot/expiry | modified/cross-query/cross-generation cursor returns typed restart |
| Seed existence oracle | default-deny public routes/serializers, uniform private errors | enumerated route/cache/share/search probe shows no distinction |
| Claim-token theft/scanners | high entropy, hash at rest, purpose/seed/recipient/generation binding, three non-interchangeable F007 operations, non-consuming GET and same-origin empty-form POST | preview/scanner/replay/account-switch/wrong-purpose/login/body/staff authority cannot consume or activate; all invalid states stay in one neutral class |
| Unlawful notice/marketing blend | separate workflow/legal/template/dedupe namespaces, one logical notice identity, append-only attempts and exact confirmed F019 receipt | retry/acceptance/timeout/ambiguity cannot duplicate notice, start retention or enable marketing |
| Suppression bypass | private constant-shape canonical cross-source normalization plus versioned active/prior keyed digest checked before import/notice | alternate source/case/Unicode/key version cannot recreate an objected/expired subject; raw/unkeyed values never leave the role |
| Rank/eligibility substitution | byte-match one F006 rank claim/generation, F009 subject/identity eligibility and F012 legal receipt to one seed/account under lock | boolean/timestamp, wrong account/seed/rank, replay and account-wide update produce zero public rows or money effects |
| Place/language collision | separate ISO-3166 place and CLDR-validated BCP-47 language columns/parameters/cursor bindings | equal text across dimensions, inferred namespace or empty-combination sitemap mutation turns release red |
| OAuth login/link CSRF | state + redirect + current session/account binding, single use | replay/wrong account/redirect/partial scope cannot link |
| Excess calendar collection | CalendarList transient selection + FreeBusy-only retained model and structural denylist | Events list/watch/sync-token/webhook invocation or forbidden field turns release red |
| Poll race/lease theft | DB-time fenced lease and generation/selection/request-fingerprint recheck | duplicate/out-of-order response or post-expiry worker cannot replace newer intervals |
| Token disclosure | encrypted versioned envelope, secret manager, redaction, revoke/delete | secret scans and runtime logs contain no credential material |
| Overall manipulation | minimum eligible canonical tag-rank only, immutable ties, D88 identity generation | sales/hours/earnings/seed/click/editorial facts contribute zero; reissue inherits nothing |
| Referral fraud | linked-principal/self/cycle checks before F010 canonical ledger call | 100k race/ring corpus yields no duplicate/ineligible credit or shadow ledger |
| Double charge/payout | opaque F010 capability consumer; Feature 010 freezes/reconciles rail | forged provider/config option or ambiguous cross-rail transition is rejected |
| Authority substitution | exact F007/F011/F012/F020 semantic-version/digest, current principal, exact purpose, Origin/CSRF and idempotency | token/body/login/operator/assistant/cross-purpose substitution fails before capability lookup/mutation |
| Evidence spoofing | strict schema, exact SHA/digests, protected lane cannot skip/simulate | stale/missing/simulated artifact fails release gate |

## Data minimization

- Search: store allowlisted public projection; raw-query analytics are off pending policy and the reviewed Feature-019 adapter, with no local counter/analytics writer.
- Seeds: immutable provenance and permissible claim inputs stay private; permanent suppression is an access-controlled versioned keyed digest, not an unkeyed e-mail hash or source record. Activation stores opaque typed receipt identities/correlations, never provider/card/amount/config facts.
- Calendar: store selected opaque references and busy intervals only. Calendar labels are transient private no-store response fields. Never store/log Event resources, titles, descriptions, attendees, locations, conference links or attachments.
- Referrals: show reason-safe state and amount from an opaque F010 receipt, never trigger fingerprint or counterparty contact/payment identity.
- Rail: expose only opaque enabled option/currency/action/copy version; provider, corridor, config and evidence never enter Feature 022 public storage or schemas.

## Authorization

Account/tenant scope is derived from a Feature 007 current session or valid bearer normalized by Feature 020, never request fields. Cookie mutations require exact canonical Origin and CSRF token and return private `no-store`, `no-referrer`, `noindex` on success/error. Seed confirmation additionally consumes only the matching operation from `F007-SEED-RIGHTS-CONTINUATION-v1`; claim, delete and object grants/actions cannot substitute for one another. Unknown, expired, replayed, wrong-purpose, wrong-recipient and unauthorized capabilities share one bounded neutral body/header/timing class after authentication posture is resolved. Staff/operator/login/general continuation tokens do not substitute for seed subject proof or post-purchase authority; D82 staff actions would also require D97 TOTP and audit but no staff bypass action exists here. Feature 011 owns the exact F022 action manifest; absent/drifted actions make the route absent. All ledger/provider operations remain Feature 010 actions with its reauthentication/idempotency/receipt contract.

## Abuse and availability

Per-principal/IP/global limits are operator-configured; query complexity, calendar windows and poll fan-out are bounded. Provider breakers expose explicit stale/lost state. Backoff is jittered and capped. No fallback may widen data access, silently overbook, turn guidance into a booking gate, select an unproven rail or create a second external operation.

## Security verification

Run SAST/dependency/secret scans, authorization and tenant mutation tests, schema fuzzing, SSRF/redirect/callback tests, cursor tamper tests, privacy log scans, poll fence/reordering, D88 reissue, concurrency/ambiguity tests and protected real-rail evidence. Seed-specific controls cover route/worker gate bypass; scanner/no-JS flow; claim/delete/object substitution; neutral error timing; duplicate/ambiguous/lost notice receipts; unkeyed digest/offline dictionary and active/prior rotation; forged, replayed, wrong-account and account-wide rank activation; Feature-012 export/delete/object/audit correlation; and D96/D98 equal-value/empty-board/canonical/sitemap behavior. Private success and every 4xx/5xx response assert `Cache-Control: private, no-store`, `Referrer-Policy: no-referrer` and `X-Robots-Tag: noindex, nofollow`; public bounded search has explicit cache/as-of/canonical policy. The release artifact maps every exact known-bad control to command, expected nonzero exit and artifact.
