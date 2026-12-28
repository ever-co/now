# Research: Phase 2 Discovery, Scheduling and Growth

Decisions outrank this file.

## Confirmed repository/product state

- No dedicated search/calendar/referral plugin exists at the base SHA; profile/tag plugins are scaffolds and ranks/payments contain the current Phase-1 engines.
- D61 prohibits real profile seeding at MVP but preserves D38/D60 for post-MVP. Feature 022 is the scheduled post-MVP package, not permission to publish before the gates.
- D74 supersedes D56's earlier proposed composite and defines Overall as each seller's best tag rank, stated on the page. D57 still governs ordinary board sales credit but supplies no Overall input.
- D30 permits Phase-2 rail plurality only behind the provider-neutral Feature 010 contract.
- D95 makes paid-rank re-claims additive by increment. D96 splits locale into independent closed ISO-3166 place and CLDR-validated BCP-47 language dimensions; D98 fixes `place`/`lang` query parameters, canonical links and populated-only sitemap discovery.
- Current Feature-006/007/009/012/019 packages do not publish the exact typed paid-rank activation, seed-rights continuation, public-activation eligibility, seed legal-rights/audit or confirmed-delivery reciprocal contracts Feature 022 requires. A local same-named interface would not close that dependency.

## Search baseline

PostgreSQL's current full-text search supports document/query parsing, ranking, highlighting and indexed search. This makes Postgres the least-assumption baseline because Ever Now already depends on it; a new search service needs measured justification. Source: [PostgreSQL 18 full-text-search documentation](https://www.postgresql.org/docs/current/textsearch.html).

Decision: public projection in Postgres, strict source version/tombstone, snapshot cursor, atomic generation rebuild/catch-up. Search ranking/filter/analytics policies remain approval gates. The 1m plan determines whether a later external engine is justified.

## Google Calendar minimal data shape

Google's FreeBusy endpoint returns inclusive-start/exclusive-end busy ranges for specified calendars, accepts RFC3339 time bounds, and documents a maximum `calendarExpansionMax` of 50; this is sufficient for Ever Now's use and avoids event content. Source: [Google Calendar Freebusy query](https://developers.google.com/workspace/calendar/api/v3/reference/freebusy/query).

Decision: use selected-calendar free/busy only, cap one selected/request set at the provider's documented 50-calendar maximum, and split/reject only under the approved quota policy. Never ingest event title/description/attendees/location. Union `[start,end)` intervals and subtract them from Feature 018 manual schedule.

Google incremental sync tokens and HTTP 410 recovery belong to `events.list`, not FreeBusy. Google push notifications support Events and other listed resources, not FreeBusy. Those APIs would require an Event-resource ingestion posture that conflicts with the selected minimal-data design. Sources: [Google Calendar incremental synchronization](https://developers.google.com/workspace/calendar/api/guides/sync), [Google Calendar push notifications](https://developers.google.com/workspace/calendar/api/guides/push).

Decision: use bounded, randomized FreeBusy polling only. CalendarList is used transiently for private selection; no label is retained. Events list/watch, push channel, webhook, message number and sync token are forbidden operations and known-bad controls.

Google recommends incremental authorization, comparing granted scopes, secure encrypted token storage, revocation/deletion when no longer needed and handling refresh-token invalidation. Sources: [Google OAuth 2.0 overview](https://developers.google.com/identity/protocols/oauth2), [OAuth policies](https://developers.google.com/identity/protocols/oauth2/policies), and [OAuth best practices](https://developers.google.com/identity/protocols/oauth2/resources/best-practices).

Decision: request the approved narrow free/busy/read-only scope only on connect; bind state/session/account; encrypt/rotate/revoke/delete tokens; no browser token.

Current Calendar quota guidance recommends jittered backoff and randomized schedules rather than synchronized polling. Source: [Google Calendar usage limits](https://developers.google.com/workspace/calendar/api/guides/quota).

Decision: bounded jitter and renewal scheduling; no midnight/full-fleet sync herd. Exact quotas/backoff/SLO remain configuration.

## Seeded records

D38/D60/D61 are sufficient product law: separate private record, identity proof at claim, paid rank for public activation, KYC at payout, notice/marketing split, earlier configured expiry and permanent suppression. Holding personal data still creates legal obligations; “private” is not “outside privacy law.”

Decision: no real import, notice, capability, rights route/worker or public profile/handle/account entity before OG022-02/07/08 and the exact reciprocals close. Preserve immutable provenance; use versioned keyed cross-source suppression before insert/notice; separate claim/delete/object purposes through F007; treat queue/acceptance/ambiguity as not delivered; and consume exact F006 rank-claim generation, F009 eligibility and F012 legal/audit receipts for one seed in one activation transaction. Feature 016 alone projects the activated entity into independent D96/D98 place/language coordinates. Public nonexistence, neutral rights errors, no account-wide activation and 100k privacy/accounting races are release-critical. Source classes/legal basis remain product/counsel gates.

## D74 Overall

D74 is later controlling law: Overall means each seller's best tag rank. The earlier D56 Bayesian composite proposal is not an implementation option.

Decision: select the lowest eligible position from exact Feature-006 board coordinates; tie by immutable tag id then subject id; publish the D74 definition; freeze source/identity generation; test D88 release/reissue zero inheritance. No formula parameters or score schema remain.

## Referrals

No ruling currently fixes credit value, expiry, eligible trigger, tax/accounting or attribution policy. Research prose cannot select them.

Decision: specify state/idempotency/abuse/reversal seams, but disable issuance and credit until OG022-05. The trigger must be the one selected canonical settled receipt accepted by `F010-REFERRAL-LEDGER-v1`; Feature 022 cannot infer settlement from delivery, notification or provider acceptance.

## Rail plurality

D30 establishes a second gateway as Phase 2 but does not choose the provider/corridors. Feature 010 owns provider facts and protected real-rail evidence.

Decision: Feature 022 owns presentation of opaque enabled options only. Feature 010 owns the capability matrix, provider/corridor/config/evidence, routing and frozen intent. No provider name, corridor or state appears in the public schema; current Feature 010 has no P2 rail, so this subsystem is absent.

## Rejected alternatives

| Alternative | Reason |
|---|---|
| New search service immediately | unsupported service; Postgres baseline must be measured first |
| Offset pagination | drifts under live correction/reindex |
| Index private seed then filter query-time | one missed filter leaks personal data |
| Public “claim this profile” page | violates D38/D61 public nonexistence |
| Treat identity proof as KYC | contradicts D60 and adds wrong friction |
| Import calendar events | unnecessary personal data; free/busy is sufficient |
| Events incremental sync/watch/webhook | not part of FreeBusy; would ingest Event-resource semantics and expand privacy scope |
| Edit manual schedule from calendar | creates two writers and destroys fallback |
| Bayesian/composite Overall | directly contradicts later D74 best-tag-rank definition |
| Referral credit at checkout/provider acceptance | not settled truth; duplicates/reversals become money bugs |
| Gateway chosen by client/model | allows ineligible corridor/rail bypass |
| Cross-rail retry on timeout | can duplicate charge/payout after ambiguity |
