# Research — Feature 019

This file separates repository facts, binding product law, design decisions and unresolved policy. It is
not launch evidence.

## R1 — The existing notifier is a transactional local fan-out, not end-to-end delivery

**Confirmed:** `crates/plugins/notify` reads `ever_now_outbox`, inserts `p_notify.done` as the concurrency
serialization point and creates `mail_outbox` in the same transaction. It handles only `time.slot_won`
and displaced `auction.bid_leading`. Its own comments correctly distinguish “the page saw it” from “the
person was told”. `crates/contracts/notifier` and `crates/plugins/notifications-novu` are empty scaffolds.

**Decision:** preserve that correct transactional boundary but replace “done” as the complete semantic
model with an explicit catalogue-derived logical intent and append-only delivery attempts. Existing rows
are compatibility evidence, not proof of provider/recipient delivery.

**Rejected:** sending Novu/Resend inside auction/payment transactions. A provider outage must not roll
back or delay money/domain truth.

## R2 — Exactly once means one logical intent, not one network packet

No external provider can guarantee that a recipient observes exactly one message across timeout-after-
accept, provider retry and mailbox delivery. The enforceable property is:

- one logical intent per source/catalogue/audience tuple;
- one stable idempotency identity per intent/channel;
- every outbound attempt and provider evidence appended;
- ambiguity reconciled before redispatch;
- recipient delivery named only when authenticated provider evidence says so.

This definition avoids both false “exactly once delivery” claims and blind duplicate sends.

## R3 — Novu and Resend remain provider sinks behind an Ever Now vocabulary

**Binding:** D13 selects hosted Novu, Resend email and Novu push; self-hosted Novu is a later deployment
choice. D21 requires a swappable plugin boundary.

**Decision:** domain events never carry a Novu workflow id or Resend template. The versioned Ever Now N1–N25
catalogue maps an Ever Now entry/version to provider configuration. The provider adapter validates mapping and
returns typed acceptance/ambiguity/rejection evidence. Provider ids remain private and redacted.

**Rejected:** making the external Novu workflow registry the source of product semantics. It cannot be
transactionally reviewed with source event schemas and makes self-host/provider migration unsafe.

**Current provider constraint:** Novu's official webhook documentation says outbound message-delivery
webhooks are a Team/Enterprise feature and signs them with Svix-compatible `webhook-id`,
`webhook-timestamp` and `webhook-signature` headers. Resend documents at-least-once, unordered webhooks,
deduplicated by `svix-id` and verified over the raw body with `svix-id`, `svix-timestamp` and
`svix-signature`. The protected lane therefore verifies raw bytes and both native header families; the
launch gate must also prove the selected hosted Novu plan exposes required message events. Invented generic
signature headers or provider-dashboard screenshots are not evidence.

## R4 — N1–N25 is one governed catalogue, including disabled entries

The research inventory defines 25 stable ids. Current MVP enablement is N1–N15 except deferred wallet
top-up N12, N17–N22 and N25: 21 workflows. N16, N23, N24 and N12 remain declared and disabled with explicit
prerequisites. Keeping disabled entries in the catalogue allows schema/ownership/drift review without
pretending their source feature exists.

Unruled legal bases, channel mutability, retention, quiet hours and locale fallback are policy gates.
They are required fields with `policy_pending`/disabled launch state, never guessed defaults.

## R5 — Capability grants replace the stale staff principal

**Confirmed:** current `Principal::Staff { account }` and the admin placeholder model a role-like staff
identity. No account role/scope schema exists.

**Binding:** D26 requires a separate admin origin/router and capability separation. D82 forbids any staff
boolean or role tier and defines staff only as holding at least one named current grant.

**Decision:** Feature 011 owns scope identifiers, grants, admission, fingerprints and action audit. Feature
019 imports semantic capabilities and projects only permitted queue fields/actions. Every mutation locks
current session/grant plus target in the global order. This package contains no `is_staff`, staff role or
parallel grant table.

The unresolved step-up/stronger-auth question is a launch gate for dangerous capabilities, not permission
to create a second login system here.

## R6 — Moderation is fail-closed and version-bound

D14's pass/fail/unsure model is safe only if every non-valid answer becomes unsure and every decision is
bound to immutable content/policy/model/prompt/schema versions. The AI plugin therefore produces a typed
decision, not a direct publication write. The owning feature compare-and-set publishes the exact version
only after consuming a current pass. Fail, unsure, timeout, malformed response and provider error all hold.

Human review is also version-bound: a lease/approval of content version A cannot publish edited version B.
Category/rationale codes are private evidence and never enter public oracle responses.

## R7 — Evidence is a separate high-risk data class

D78 seller evidence may contain call recordings, transcripts, delivery proof and third-party personal
data. Treating it as a generic report note or public object URL would collapse malware, retention, privacy
and capability boundaries.

**Decision:** store content-addressed encrypted objects through the existing storage boundary; persist
hash, size, declared/detected type, scan/quarantine state and opaque storage reference. Issue short-lived
authenticated streams only after current “review seller evidence” admission, and audit every view. Never
put object URLs/provider ids in notifications or browser history.

Retention remains `policy_pending` per D78; no scheduled purge exists until counsel or a ruling settles it.

## R8 — Integrity changes are compensating adjustments, not source rewrites

D10/D74 require proven wash trades to disappear even from frozen public archives, while fees remain and
audit truth must survive. D57 also requires false-positive appeal restoration.

**Decision:** retain immutable source sale/payment/archive records and append versioned integrity-credit
adjustments. Current public serializers join a correction projection keyed by source fact and definition
version. Expungement subtracts eligible board/review/public credit; restoration compensates it. Money,
fees and fulfilment are untouched. Rebuilds are deterministic from source plus ordered adjustments.

**Rejected:** deleting or updating source sale rows, mutating ledger entries, or patching archived HTML
without a durable correction watermark.

## R9 — Risk observation, decision and remedy must remain separate

Signals such as payment linkage, device, refusal rate and seller evidence verdict are observations. A
versioned policy may produce a decision. Only a separately admitted typed action may apply a remedy.

D78 explicitly starts with the suspension threshold unset, so refusal-rate decisions are observe-only.
Device/IP/domain alone never establish D57 linkage. This separation prevents a model-score or missing
threshold from silently suspending users.

## R10 — Honest analytics needs definitions and corrections, not another source of truth

The current `/stats` and `/about` counters correctly read product tables. Feature 019 adds governance,
not an analytics mirror: a versioned dictionary defines source facts, dimensions, distinctness, bot/
insider/integrity policy, correction and public precision. Projection tables may accelerate reads but must
carry source/correction watermarks and be reproducible.

D74 selects first-party cookieless analytics. No third-party browser analytics script, cross-site id or
consent-banner-triggering fingerprint is needed. Click/attribution source facts remain owned by Feature 018.

## R11 — Queue and worker scale uses bounded leases plus unique claims

The existing notify concurrency fix demonstrates why a `LEFT JOIN ... IS NULL` snapshot plus row lock is
not a unique claim. Feature 019 uses both bounded `FOR UPDATE SKIP LOCKED` selection and a database unique
claim/idempotency key. Leases use DB time and persisted eligibility; one poison/hot tenant cannot starve
other partitions.

The protected corpus must contain at least 100k each for intents, attempts, cases, reports, risk
observations and analytics facts, with hot source topics and duplicate/reorder storms. Tiny real tables
beside large unrelated seed tables are not scale evidence.

## R12 — Public/admin bundle isolation is testable

Separate DNS alone is not isolation. CI must build both applications and prove:

- no public route or manifest contains an admin path/chunk/import;
- admin uses distinct cookie names/origin/CSP/CORS/CSRF policy;
- robots and response headers deny indexing/caching;
- browser tests cannot send admin credentials to the public origin;
- a public XSS fixture cannot read the admin session by cookie or CORS.

The stale `apps/admin/src/index.ts` comment is a required repair, but changing that comment alone is not
implementation of D26/D82.

## R13 — Provider evidence is protected and secret-safe

A local fake proves transitions but cannot prove Novu/Resend configuration, authentication, template
mapping, inbox delivery or bounce reconciliation. Protected acceptance uses only owner-controlled
synthetic recipient addresses and records redacted ids/digests/timestamps. Missing credential, skipped
test, pending reconciliation or absent artifact is failure. No real mailbox bearer or provider secret is
printed or uploaded.

## Open research/policy gates

1. notification legal basis, mandatory channels, retention and preference exceptions per entry;
2. locale fallback, quiet hours and digest policy;
3. moderation categories/model/prompt governance and human response windows;
4. evidence upload and retention policy;
5. staff session/step-up and two-person remedy rules;
6. refusal rolling window and suspension threshold;
7. risk thresholds beyond deterministic D10/D57 rules;
8. analytics retention/public precision/bot and insider governance.
9. hosted Novu commercial-plan support for outbound message webhooks and the exact enabled event set.

## Primary external references

- Novu, [Webhooks overview](https://docs.novu.co/platform/developer/webhooks) — message delivery events,
  signature headers, retries and plan availability.
- Resend, [Verify webhook requests](https://resend.com/docs/webhooks/verify-webhooks-requests) — raw-body
  Svix verification headers.
- Resend, [Managing webhooks](https://resend.com/docs/webhooks/introduction) — at-least-once delivery,
  duplicate `svix-id` handling and unordered events.
