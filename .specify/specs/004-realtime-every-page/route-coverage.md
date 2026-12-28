# Route coverage decision record: what “every page is live” means

This inventory is a design and approval gate, not implementation evidence. It is derived from
the current route source, route runtime manifest, public topic emitters and canonical read APIs. A
generated release manifest must replace manual drift-prone coverage during implementation.

The recommended interpretation of D64 is: every launched route which presents **mutable current
domain state** receives committed live consequences and an honest stale/as-of state. Static,
historical, authentication and legal/documentation routes remain complete without an invented
counter. Authenticated private state never rides the anonymous SSE lane. This interpretation must be approved or
replaced before any implementation task begins.

## Approval matrix

| Route / class | Mutable state shown now | Current public topic and event | Canonical snapshot / recovery source | Required Spec 004 proof | Decision / dependency |
|---|---|---|---|---|---|
| `/`, `/today` current-day state | Today's top-25 global human/agent entries: membership/order, paid, sold, earned, slot/concurrency fields and counts/feed where rendered | `boards//{human|agent}` → `rank.claimed` plus `boards/derived` | `GET /v1/boards/today` with both opaque cursors and UTC scope expiry | Existing-row claim, unknown seller entry, rank movement/eviction, sold/earned/listing change, reconnect and no-write rollover convergence, stream-down as-of and `/today` alias parity | Include: every mutable rendered field, not only paid rank |
| `/?scope=all` | Mutable all-time top-25 membership/order, paid, sold, earned and listing fields | `boards//{human|agent}` → `rank.claimed` plus `boards/derived` | `GET /v1/boards/all` with both opaque cursors; non-expiring `all` scope | Claim and seller-derived changes, unknown seller/top-N eviction, reconnect and stream-down as-of; UTC rollover does not reset this scope but new claims still change it | Explicit mutable route state; current source disables its live wiring |
| `/tag/{slug}` claimed state | Today's tag board membership/order plus `totalClaims`, paid, `slotPreset`, `secondsSold`, `earnedMinor` and `concurrency` | `board/{slug}//{human|agent}` → `rank.claimed` plus `boards/derived` | `GET /v1/tags/{slug}/board` with exact human/agent board cursors plus derived cursor | Existing-row claim, total-count change, unknown seller entry/top-N eviction, sold/earned/listing/slot changes, two-seller coalescing, snapshot watermark and stream-down honesty | Include every mutable rendered field; current patcher ignoring unknown rows is a known-bad control |
| `/tag/{slug}` unclaimed state | Canonical empty human and agent boards which may receive their first claim while loaded | Predictable `board/{slug}//human`, `board/{slug}//agent` plus `boards/derived`; zero rows do not mean no subscription | Same canonical endpoint returns 200 zero-row snapshots and all required cursors | Already-loaded empty route converges on first human and first agent claim without navigation; malformed/reserved slug refuses before topic allocation | Required by mutable-empty-state closure; OG card remains 404 until a claim exists |
| `/{handle}`, legacy `/t/{handle}` listed state | Listing plus buy-now/auction mode, floor, escrow, block, slot, open/lapse/close, leading/minimum bid and public sale state | `seller/{handle}` → existing bid/win/lapse facts plus planned real `auction.opened` and bounded `market.snapshot_changed` | `GET /v1/sellers/{handle}/market` with its exact seller-topic cursor | Every mutator/mode transition, exact projections, snapshot convergence, canonical/alias parity, rollback-none and no buyer/slot join-key disclosure; “refresh to see it” while marked current fails | Required exact producer/invalidation tasks; current missing auction-open producer is not release-ready substrate |
| `/{handle}`, legacy `/t/{handle}` registered/profile-only unlisted state | Public profile plus “not selling right now”; may receive its first listing while loaded | `seller/{handle}` → `market.snapshot_changed` | Same market endpoint returns `mode=unlisted` plus exact cursor rather than treating no listing as no live seller | Already-loaded profile-only route converges on first buy-now/auction listing and alias stays identical | Required live empty-market state |
| `/{handle}`, legacy `/t/{handle}` completely unregistered state | Handle-availability surface only; no seller/profile/market record exists | None in the recommended model; allocating arbitrary seller topics is forbidden | Static server-rendered availability result; navigate after registration | No SSE allocation, complete static rendering and registration/navigation transition proof | Owner must approve recommended static split or explicitly require live registration transition |
| `/stats` | Eight own-DB aggregate counters plus USD currency from existing `/v1/stats` | No current realtime subscription/emitter; planned `stats/global` → `stats.changed` | Existing `/v1/stats` query wrapped with the `public_stats` atomic watermark | Every declared mutator invalidates after commit; bursts/reconnect converge all fields; rollback emits none; stream-down shows as-of | Required implementation dependency; event/effect/resolver tasks are explicit in this package |
| `/tags` | Current tag discovery/list counts | No current realtime subscription/emitter | Existing tag-list read model; no atomic topic watermark exists | Same decision as `/stats`; filters over a static snapshot are not live evidence | A product decision sets whether mutable counts/ordering are launch-live; implementation dependency if yes |
| `/daily` first page | Newest-first UTC archive index including the open day, default 90/max 100 | No mutation event; time-driven boundary | `GET /v1/days?limit=…` with UTC `scope_version`, `valid_until`, `refresh_after_ms`, `next_before`, `has_more` | With no write, 00:00 UTC adds the new day once; suspended-tab resume and duplicate timers converge; exclusive continuation anchor remains stable | `time_scoped_index`, not historical immutable |
| `/daily` older pages/load-more | Permanent traversal of all older UTC days, not a 90-day ceiling | None; selected pages are immutable | `GET /v1/days?before={exclusive-date}&limit=…`, non-expiring scope | More than 90 days traverse with no gap/duplicate; insertion of a new current day cannot perturb anchored older pages; invalid date/limit is 400 with `invalid_date`/`invalid_pagination` | `historical_immutable` index pages |
| `/daily/{date}` past state | Frozen UTC board with paid/sold/earned/listing values captured together | None by design after archive materialization | `GET /v1/boards/{date}` resolves audited `ArchiveScopeHead` and reads its immutable revision/effective-locale rows plus `data_quality`; correction replays frozen source-fact lineage, never current enrichment; proven-empty 404 carries the same stamp | Close remains stable; late/activation/correction/exclusion carry visible revision/provenance/quality; mapped rows reconcile with all-time/tag; absent decision/pending refuses; stale correction CAS cannot replace current; non-UTC/DST cannot alter day | `historical_immutable` only after an enforcing-generation archive exists; compatibility is backlog-only |
| `/daily/{date}` current/open state | Current board rendered as “still open” by existing source | Exact current board topic plus `boards/derived`, then time-driven expiry | `GET /v1/boards/{date}` current-day atomic snapshot with boundary metadata | Receives current-board reconciliation before boundary; at 00:00 UTC with no write becomes stale, refetches once and freezes/disconnects (or follows approved `/today` redirect behavior) | Owner chooses current route vs redirect; loaded open→frozen transition is mandatory either way |
| `/dashboard` and future account routes | Private account/seller state | Anonymous SSE is forbidden; no authenticated private lane is specified here | Authenticated canonical account/dashboard APIs owned by the account/action feature | Public route manifest must classify this as `private_dependency`; anonymous subscription known-bad control fails | Deferred to private action/agent/account spec; D64 does not authorize identity-bearing anonymous topics |
| `/login` | Authentication request state, not public domain state | None | HTTPS response/session flow | Complete and usable with no stream; route manifest classifies `transactional_static` | Exclude from anonymous live-domain requirement |
| `/login/check` | Authentication inbox/check state, not public domain state | None | HTTPS response/session flow | Complete and usable with no stream; no token/identity on anonymous SSE | Exclude from anonymous live-domain requirement |
| `/login/verify` | Authentication verification transaction | None | HTTPS response/session flow | Complete and usable with no stream; return-target/session safety belongs to auth | Exclude from anonymous live-domain requirement |
| `/about` | Current source is static product content; the roadmap additionally requires a public-stats counter strip | No current counter strip/subscription; planned reuse of `stats/global` → `stats.changed` | Published content plus the same `public_stats` atomic snapshot as `/stats` | Static body remains independent; exact approved counter subset patches from canonical snapshot and shows as-of when stream is down | Existing implementation gap; owner may overrule the roadmap counter strip, otherwise it is required |
| `/tos` | Static legal content | None | Published legal document/version | Complete with no stream; no invented counter | Static-content interpretation needs approval; legal publication lifecycle belongs to legal spec |
| `/privacy` | Static legal content | None | Published legal document/version | Complete with no stream; no invented counter | Static-content interpretation needs approval; legal publication lifecycle belongs to legal spec |
| `/docs` | Static documentation index | None | Published document/version | Complete with no stream; no invented counter | Static-content interpretation needs approval |
| `/docs/api` | Static API documentation | None | Published document/version | Complete with no stream; no invented counter | Static-content interpretation needs approval |
| `/docs/how-it-works` | Static product documentation | None | Published document/version | Complete with no stream; no invented counter | Static-content interpretation needs approval |
| `/docs/mcp` | Static integration documentation | None | Published document/version | Complete with no stream; no invented counter | Static-content interpretation needs approval |
| `/llms.txt` | Non-DOM generated resource | None | Generated resource | Exact response/route inventory; browser live-update checks not applicable | Exclude as non-page resource |
| `/sitemap.xml` | Non-DOM generated sitemap index | None | Generated resource | Exact response/route inventory; browser live-update checks not applicable | Exclude as non-page resource |
| `/sitemap-static.xml` | Non-DOM generated static sitemap | None | Generated resource | Exact response/route inventory; browser live-update checks not applicable | Exclude as non-page resource |
| `/sitemap-tags.xml` | Non-DOM generated tag sitemap | None | Generated resource | Exact response/route inventory; browser live-update checks not applicable | Exclude as non-page resource |
| `/robots.txt` | Static public resource from `apps/web/public` | None | Published resource | Exact response/route inventory; browser live-update checks not applicable | Exclude as non-page resource |
| `/og/{name}`, `/og/tag/{name}` | One-shot PNG generated from current seller/profile/market or tag-board data | No SSE DOM; request-time canonical read with explicit bounded cache staleness | Existing OG handlers and canonical read models | Exact `.png` 200/404 grammar, PNG/content type, cache policy/TTL, seller/tag state freshness after expiry, reserved/unclaimed behavior and no private fields | `non_page_resource`; cache TTL/data freshness threshold remains an owner evidence bound |
| `/out/{id}` | Counted click side effect followed by seller-configured stored destination | No stream; one accepted request is one non-idempotent click | Atomic stored-link lookup/increment then 302 `Location`, `Cache-Control: no-store` | Exact known/unknown id, validated destination binding, no arbitrary query redirect, one increment per issued request, no automatic retry/prefetch/follow in proof, privacy-safe logs and bounded latency | `transactional_redirect`; repeated HTTP requests intentionally count repeatedly |
| Framework 404/not-found route state | Error/fallback content only | None | Server-rendered error response | No stream dependency; generated state manifest and browser 404 proof | `static_content`; must not inject a live counter |
| Framework 500/error route state | Error/fallback content only | None | Server-rendered error response | No stream dependency; controlled known-bad route proof with secret-safe response | `static_content`; must not hide error behind realtime |
| Checkout/claim routes not present in the current route manifest | Absent | None | None | Must not be represented as built or tested; adding a route reopens the generated coverage gate | Owning feature dependency |

## Generated manifest contract

The implementation must generate one row per launched route pattern with:

- route pattern, aliases and route state variants;
- classification: `mutable_public`, `historical_immutable`, `private_dependency`,
  `transactional_static`, `transactional_redirect`, `static_content`, or `non_page_resource`;
- public topic grammar, current producer event types and state-specific coalescing keys;
- canonical snapshot operation and atomic per-topic opaque `through_cursor`, where mutable public;
- expected live DOM targets plus stale/as-of behavior;
- exact release-built tests and evidence status.

The checked-in table above is the approval record for current launched source patterns and
framework error states. The generated manifest MUST match it exactly and add route state variants;
it may not become a self-approving source of classifications. An unclassified route, public event
without a route/snapshot consumer, mutable public route without a
snapshot watermark, or claimed producer absent from source makes the gate fail. The generated
manifest is reviewed against this approved matrix; it must not silently reclassify a route.

## Known current gaps

- `/stats` and the `/about` counter strip are live requirements in the roadmap and now have a planned
  `stats.changed`/atomic-snapshot contract, but no current producer or client subscription.
- Home/tag snapshots render membership, counts and composed paid/sold/earned/listing fields that
  `rank.claimed` alone cannot prove. Current unknown-row ignore behavior is explicitly not current;
  the planned bounded `boards/derived` invalidation is included in every current-board watermark.
- `/tags` presents current-looking aggregates and still needs a D64 classification.
- `auction.opened` is handled by the market client/projection but has no current producer; the market
  invalidation/producer tasks must close it and every listing/mode/price/escrow/block/slot transition.
- Historical daily routes are deliberately frozen and need an explicit governance ruling under the
  literal wording of D64. The current/open dated state and `/daily` index are time-scoped instead;
  both require deterministic no-write UTC rollover behavior.
- Current historical queries are not actually frozen: they combine day-scoped rank rows with current
  lifetime sold/earned/listing values. The archive table/day-close capture and honest legacy
  activation-backfill provenance are required before `historical_immutable` can pass.
- Exact day-close also requires every relevant writer to participate in the shared/exclusive
  cutover barrier; an archive-only advisory lock does not exclude post-midnight enrichment writes.
- Locale-shaped input is currently open ended. The finite launched-locale registry and per-day
  scope catalog are required before zero-row archive completeness is decidable.
- Current tag and seller scripts attach only after non-empty market/board state. Unclaimed tags and
  registered/profile-only unlisted sellers need predictable subscriptions before their first row.
- `/daily` currently caps its source at 90 rows. Exclusive cursor pagination is required before the
  UI can claim permanent access to every historical day.
- `/dashboard` requires an authenticated private update design owned elsewhere; the anonymous lane
  cannot be widened to satisfy it.
