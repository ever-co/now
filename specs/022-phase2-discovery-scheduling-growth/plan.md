# Implementation Plan: Phase 2 Discovery, Scheduling and Growth

## Technical context and seams

- Existing Rust/axum/SQLx/Postgres/plugin/outbox architecture; SolidStart web/dashboard/admin clients composed by the TypeScript plugin host.
- Search begins as a Postgres projection with generated `tsvector`/trigram indexes and stable cursor, not a new service.
- Calendar uses a new provider-neutral free/busy contract plus Google adapter plugin.
- Seed/referral orchestration are plugins that consume identity/money/legal receipts; they do not own those domains.
- D74 Overall extends the ranks read projection with best eligible tag rank only; second-gateway enablement is read-only Feature 010 capability consumption.

## Delivery slices

1. **Contracts/gates first**: strict search, seed activation, exact-purpose seed rights continuation, confirmed notice delivery, calendar, D74 Overall, referral, opaque rail-option and release-evidence schemas; exact reciprocal semantic-version/digest checks, one F020 manifest per Rust/TypeScript plugin pair and disabled-by-default route/worker/config registration.
2. **Search**: public projection/tombstones, Postgres index, stable cursors, atomic generation rebuild/catch-up, shared serializer and 1m evidence.
3. **Calendar seam**: provider-neutral interval/status model, OAuth/token vault and bounded Google CalendarList/FreeBusy polling adapter; no Event/watch/sync-token path; source-versioned guidance overlay and outage UI.
4. **Overall**: D74 minimum eligible tag-rank selection, frozen pagination and exact disclosure; keep route absent until gate and exact F006/F016 inputs.
5. **Seeded-private lifecycle**: import/suppression/notices/claim/delete/activation behind legal/source gates; exhaustive nonexistence matrix.
6. **Referrals**: scanner-safe first-party attribution, F010-owned settled-trigger ledger/reversal, abuse holds and dashboard state behind value/tax gate.
7. **Rail plurality UI**: read opaque enabled options from F010; Feature 022 owns no provider registry, frozen intent or evidence writer; Phase-1 default remains.
8. **Release**: exact known-bad controls, D65 browser/accessibility, self-host/fault/restart/soak and per-relation D24 100k/1m evidence at one SHA.

## Search design

An append-only canonical event consumer builds `search_documents` containing only the public projection and source version. One active generation is selected atomically. Rebuild captures a high-water event coordinate, scans canonical public truth, replays later events, validates counts/digests, then swaps generation. Tombstones outrank stale updates. Query cursor signs/binds normalized query, filters, rank version, generation and last score/id.

## Calendar design

`FreeBusyProvider` accepts an account integration, selected opaque calendar refs and bounded UTC window, returning `[start,end)` busy intervals plus adapter/version/as-of/error. Google OAuth is incremental and server-side; encrypted refresh tokens use versioned envelope keys. A DB-time fenced poll lease binds selection version, exact request window and generation. Only CalendarList (transient private selection) and FreeBusy are called. Events list/watch, webhooks and sync tokens are planted forbidden-operation controls. The normalized busy overlay never edits Feature 018 manual guidance and never outranks Feature 015 purchased/current-offer truth.

## Seed design

Seed records live in a private table with immutable source/version/field/provenance/legal coordinates and no FK/serializer path to public profiles before activation. OG022-02/07/08 gate import, notice, capability, route and worker registration; D61 still requires invite-first humans and rejects public figures before insert. A private active/prior-key suppression service is checked before every insert/notice. Article 14 and marketing use distinct logical workflow/dedupe/attempt ledgers; queued, accepted, timed-out and ambiguous outcomes do not start retention, and only an exact confirmed F019 receipt does. Claim/delete/object use separate capabilities and exact-purpose F007 operations, non-consuming clean GET and same-origin empty-form POST through F011/F020; neutral failures reveal no existence. Activation locks one seed, byte-matches typed F006 paid-rank, F009 eligibility and F012 legal/audit receipts plus claim proof, consumes one D95 rank-claim generation, writes one immutable activation receipt/event atomically, and cannot publish by account fan-out. Feature-016 projects independent D96 place/language coordinates through D98 `place`/`lang` query parameters; only populated combinations enter discovery/sitemaps.

## D74 Overall design

For each exact kind/place/language/market/Feature-006 midnight-UTC board-day coordinate, select the seller's lowest eligible tag-rank position; each dimension's unscoped sentinel remains distinct and request timezone never reclassifies a row. Equal positions tie by immutable tag id then public subject id. Persist winning tag/rank/source/D88 identity generation and freeze one projection generation plus independent place/language values in the cursor. No formula, score, normalization, sales, hours, earnings, linked-account or editorial field exists. D88 release tombstones the old identity generation before any later holder projects from its own claims.

## Referral design

First-party scanner-safe attribution freezes program/referrer/window before an eligible action. One ruled settled receipt calls `F010-REFERRAL-LEDGER-v1`; Feature 022 stores only an opaque caller-safe link/state. Refund/chargeback/correction transitions and reserve/spend/reverse locking remain in Feature 010; no separate wallet or accounting outbox exists here. Linked/self/cycle rules act before the ledger call, with unruled risk thresholds hold-only.

## Second-rail design

Feature 010 publishes `F010-PAYMENT-RAIL-CAPABILITY-v2` and owns the signed/config-digested matrix, provider evidence, routing, frozen intent and ambiguity reconciliation. Feature 022 presents only its opaque enabled options identically across surfaces. An absent reciprocal contract yields Phase-1-only UI. The public contract cannot represent provider/config/corridor or disabled/testing/degraded facts.

## Reciprocal dependency lock

The runtime dependency manifest matches exact semantic version and package digest; a broad feature claim or similarly named interface is unavailable. Search consumes `F016-PUBLIC-DISCOVERY-D88-v1`, `F018-NORMALIZED-BUSY-CONSUMER-v1` and `F020-ACTION-SURFACE-REGISTRY-v1`. Seeds consume `F006-PAID-RANK-ACTIVATION-RECEIPT-v1`, `F007-SEED-RIGHTS-CONTINUATION-v1`, `F009-SEED-PUBLIC-ACTIVATION-ELIGIBILITY-v1`, `F011-F022-ACTIONS-v1`, `F012-SEED-LEGAL-RIGHTS-v1`, `F016-PUBLIC-DISCOVERY-D88-v1`, `F019-NOTIFICATION-DELIVERY-RECEIPT-v1` and F020. Calendar consumes F011, `F015-PURCHASED-TIME-v1`, F018 and F020; Overall consumes `F006-BEST-TAG-RANK-v1`, F016 and F020; referrals consume `F010-REFERRAL-LEDGER-v1`, F011 and F020; rail presentation consumes `F010-PAYMENT-RAIL-CAPABILITY-v2` and F020. Missing or drifted input keeps only its owning subsystem absent; no local compatibility shim can mark it enabled. The new seed contract names are consumer requirements until their owning packages publish reciprocal artifacts.

## Verification strategy

- Strict schemas with paired known-good/one-mutation-known-bad fixtures and zero-warning OpenAPI, including purpose mismatch, ambiguous notice delivery and typed F006/F009/F012 receipt substitution.
- Property tests for cursor/order, event reorder/tombstones/D88 release, interval/DST/poll fences, D74 best-position selection and referral idempotency.
- Postgres integration/query-plan gates with >=100k rows per named high-cardinality relation and 1m search, plus sitemap/SSR/fan-out/fault/restart/soak.
- Provider fake controls plus real Google test project and protected real second rail only when selected.
- Browser/no-JS/accessibility/mobile journeys and public-seed nonexistence matrix.
- Known-bad mutations for each core invariant and exact-SHA evidence validator, including route/worker gate bypass, claim/delete/object substitution, duplicate/ambiguous notice, suppression-key rotation, account-wide/forged rank activation and D96/D98 dimension/discovery collision.

## Rollout/rollback

All tables/routes/config are additive and disabled by default. Search generation swaps and provider/action flags are reversible. Calendar disconnect removes the overlay and returns to manual guidance. Overall removal returns to ruled sorts without changing rank truth. Referral disabling stops new attribution while Feature 010 reconciles existing ledger facts. Rail disabling is performed by Feature 010 and preserves prior operations. No data deletion or schema rollback is used as a kill switch.

## Definition of done

Every FR/SC maps to exact-path tasks and executable evidence; reciprocal dependency digests match; each enabled subsystem's gate is closed; private/disabled capabilities are objectively absent; all required lanes succeed at one exact SHA; known-bad controls prove the gates can fail; roadmap imports validated per-subsystem truth only.
