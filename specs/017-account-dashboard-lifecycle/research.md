# Research — Feature 017

## Method

This package separates current repository evidence from binding product law and proposed work. Exact
dependency HEAD/path/digest evidence is machine-readable in `contracts/dependency-pins.json`; concurrent
BUILD work is not silently treated as settled until it is committed, clean, pinned and re-audited.

Read set:

- the roadmap;
- `docs/product/pages-and-ia.md`, `money-and-fees.md`, `personas-and-flows.md`,
  `trust-and-safety.md`, and `agents-on-ever-now.md`;
- the decision log and referenced D2/D3/D4/D5/D10/D44/D47/D55/D57/D72/D74 records;
- current `/dashboard`, `server/my.ts`, API `my.rs`/`wallet.rs`, profiles/ranks/auction/wallet stores and
  migrations;
- Features 007, 009, 010, 011, 012, 015, 018 and 019 contracts at the exact pins in this package;
- rulings D77, D87 and D88, which take precedence over any proposal they answer.

## R1 — Compose at the existing API boundary

**Confirmed:** The web already calls `GET /v1/my/overview` and `GET /v1/my/wallet`. The API has owner
reads for profile, listing, positions, sales and purchases. There is no evidence that another service is
needed.

**Decision:** Extend the existing API process with a versioned private composition envelope. Preserve
owner-feature stores and commands. The web may use one overview read plus independently failure-contained
money/lifecycle reads where freshness and blast radius differ.

**Rejected:** A dashboard database or event-fed materialized truth. It would duplicate state, introduce
lag/finality disputes and make cross-account privacy dependent on another writer.

## R2 — A live event invalidates; it does not settle

**Confirmed:** The repository has outbox-backed SSE. Current dashboard behavior revalidates after actions.

**Decision:** Private events contain only account-scoped invalidation kinds and opaque source watermarks.
The browser refetches canonical state. Provider, ledger, deadline or authority state is never accepted
from a client-applied event payload.

**Reason:** An event may be delayed, replayed, observed out of order or redacted. Canonical refetch makes
one rule work for multi-tab, reconnect and event-schema evolution.

## R3 — Preserve independent money dimensions

**Confirmed:** Current and held branches demonstrate that a ledger posting, provider dispatch and actual
movement can diverge. A real defect labelled a recorded refund as returned before any rail call.

**Decision:** Every money row imports the complete pinned Feature 010 `PaymentOperation`, including all
required and optional fields and exact nullability. Fulfilment, notification, ledger/reconciliation and
human-copy projections remain separately owner-labelled instead of being invented inside the payment
object. No subset, shadow lifecycle, renamed public provider field, `paid: boolean` or `refunded: boolean`
is accepted.

**Rejected:** Inferring provider success from a zero/posted internal balance or from an outbox job.

## R4 — Wallet is earn-and-withdraw, not stored value

**Binding law:** D2 says no Ever Now-held spendable stored value and no buyer top-up at MVP. The wallet is a UI
over seller earnings and the payout rail.

**Binding ruling:** D77 settles the payout rail without amending D2. Stripe Connect Express is the only rail that may
move money outward. The facilitated implementation remains behind its parameter, but every outward call
must terminate with a permanent error naming that mode before provider dispatch.

**Decision:** The contract presents provider and ledger facts without calling them a reusable balance.
Feature 017 exposes only Connect Express as a potentially enabled withdrawal capability. A corridor stays
unavailable until Feature 010 plus the remaining commercial/legal gates supply its policy. The facilitated
mode may be selected only by tests/operations to prove its specified refusal; it is never a usable UI
choice. Release evidence pairs that negative with a known-good protected Connect Express control so a
globally broken dispatcher cannot masquerade as compliance.

## R5 — Settings are capabilities, not a form schema

**Confirmed:** Current `/dashboard` has direct listing/profile/claim/slot forms. Some API rules reject
changes but the UI has no complete field-level ownership/lock/version matrix.

**Decision:** A settings field is a projection:

`field + current value/version + owner feature + capability + lock reason + effective time + policy`.

Each field names one exact owner method/path/operation id and controlled-seller target where applicable.
Writes are compare-and-set and mapped to Feature 011. The Feature 017 contract has no generic settings
write operation; direct PUT is method-not-allowed with zero owner dispatch. A disabled field has no submit authority. This supports active-auction locks,
legal holds, KYC dependencies and “Soon” controls without duplicating rules in JSX.

## R6 — Attention is deterministic and non-authoritative

**Confirmed:** A pure `attentionItems` helper already derives current items. Current UI links to owning
panels instead of duplicating actions.

**Decision:** Keep derivation pure and versioned. Items are sorted by declared class, deadline and stable
source identity. They never create an acknowledgement record unless the kind is explicitly dismissible.
Security, money, contractual and compliance work cannot be dismissed.

**Rejected:** A mutable to-do table written by every plugin. It would need reconciliation against each
canonical state and could suppress obligations after a lost update.

## R7 — Agent operation must expose accountability

**Binding law:** D4 permits agent buying with a human/entity operator responsible. Feature 011 owns actor,
legal principal, funding principal, authority and approval semantics.

**Decision:** Feature 017 owns an operator view and projects Feature 011's complete frozen authority
context. Feature 011's current contract still depends on an unpublished Feature 007 reauthentication
interface; therefore authority-widening submissions are unavailable here. Feature 017 never invents a
proof or lets an API key administer itself. Revocation/kill is admission truth; an already-dispatched
provider effect remains dispatched or ambiguous until reconciled.

## R8 — Export is an asynchronous integrity product

**Inference:** Account data spans multiple stores and external references. A synchronous JSON response
will time out, omit sections silently or expose storage/provider URLs.

**Decision:** Use a durable export job in the existing API/worker infrastructure, with a versioned
manifest, per-file digest, row counts, omissions, expiry and authenticated proxy download. The job is an
account lifecycle operation, not a generic analytics dump.

**Approval gate:** exact format, scope, expiry and reauthentication remain unresolved.

## R9 — Closure is an orchestrated state machine

**Confirmed:** Active auctions, slots, holds, disputes, payouts, provider ambiguity, credentials and legal
retention make immediate deletion unsafe.

**Decision:** Closure has a non-mutating preflight followed by durable monotonic stages. Each external
effect has dispatch, confirmation, ambiguity, retry and recovery evidence. Account admission is closed at
a declared point while reconciliation access remains available.

**Rejected:** `DELETE account` in one transaction; background best-effort cleanup; cascade deletion of
financial/audit/contract facts; or claiming completed while external credentials/webhooks remain live.

## R10 — Recovery stays in Feature 007

**Confirmed:** The pinned Feature 007 contract defines current-principal, magic-link/continuation,
session and credential-revocation rules. It does **not** publish a reauthentication interface.

**Decision:** Dashboard recovery controls deep-link to or call the existing owned contract. Any export,
closure or authority operation that needs reauthentication remains unavailable until Feature 007
publishes a reciprocal interface. Feature 017 adds no proof/header, raw token, alternate cookie, recovery
code table, grant hop or “support login”.

## R11 — Privacy posture is server-enforced

**Decision:** All dashboard HTML/data/action responses are private/no-store/noindex and vary on the
credential. Server-side callers forward only the canonical session credential; browser-supplied account,
buyer, seller, operator or staff identity is ignored/rejected. Public event topics never carry private
dashboard data.

**Evidence required:** shared-cache probes, cross-account object references, duplicated/folded header and
cookie parsing, stale/dead sessions, SSR HTML scans, browser history/storage/referrer scans and SSE topic
privacy.

## R12 — Performance budgets are product-set; query shape is specified now

**Decision:** All collections are cursor-bounded with account/owner indexes and stable ordering. Overview
may contain only bounded summaries; history/activity/export use separate cursors/jobs. No provider call is
made while composing an HTTP read.

**Approval gate:** GATE-017-08 owns exact p95/p99 and resource thresholds. Before numbers are ruled, evidence
records every named latency, rows read, buffers, plan, payload bytes, browser metric and deterministic
corpus result; measurements cannot be converted into an invented pass.

## R13 — Accessibility cannot be traded for performance

**Evidence:** The current main performance matrix caught `/tags` mobile target-size accessibility at 96
after `content-visibility` hid interactive layout. The correct response is to fix the surface, not lower
the threshold.

**Decision:** Dashboard large lists use pagination/virtualization only when the accessibility tree,
focus restoration, announcements and target geometry remain correct. Interactive subtrees are never
skipped merely to improve Lighthouse.

## R14 — Current partial implementation must be reconciled, not discarded

**Decision:** Implementation begins by mapping current fields/actions/tests to the new contracts. Keep
working behavior and history. Add version/freshness/capability dimensions, split unsafe optimistic fields,
and migrate consumers additively. Legacy endpoints remain gated/compatible until removal is explicitly
approved.

## R15 — Evidence is result-based

**Decision:** The evidence schema names the exact decision set, ten 100k corpus relations, seven query
plans/measurements, reviewed journey manifest, per-posture results, CI jobs, exact-SHA attestation and
conditional provider posture. Listed, skipped, filtered, absent, interrupted, duplicate, pending,
stale-SHA or over-budget cases fail. Each negative fixture changes one JSON pointer so no unrelated defect
can produce a false pass. Protected provider evidence is required only for enabled external effects;
self-host without effects is a separately valid discriminant, and fake-rail output never enables a rail.

## R16 — Dependency drift is executable, not prose

**Confirmed:** At the final dependency capture Feature 011's D88 action/capability contract was committed,
while Feature 018 remained an unpublished draft; Feature 010 had not published reciprocal withdrawal
admission and Feature 007 had published neither reauthentication nor the D88 release port. A copied shape
can validate locally while rejecting the owner's next contract.

**Decision:** `dependency-pins.json` records each owning HEAD, contract path, SHA-256 and publication
state. A drift probe recomputes all four facts and refuses implementation readiness when any required
contract is dirty, untracked, absent or mismatched. Feature 017 may carry closed projection schemas for
review, but activation remains unavailable and owner schemas are validated at their pinned source.

## R17 — Evidence is links and Feature 027 files, never Feature 017 uploads

**Binding ruling:** Seller appeal evidence is free text plus links (D87) and evidence files from buyers and
sellers, purged 180 days after resolution (D109). Ever Now records each URL exactly as submitted and the
server submission time. The link can rot or change, so every authorized rendering labels it an unverified
seller assertion.

**Decision:** Feature 017 can project Feature 015 evidence receipts/links only after Feature 015 republishes
its D87-compatible reciprocal contract. Files go through Feature 027 and are referenced by id; Feature 017
exposes no file/multipart field, binary store, malware scanner, content mirror or blob retention claim of
its own. The current pre-D87 Feature 015 evidence schema is a blocker, not a
shape to copy.

## R18 — D88 separates account standing from handle release

**Binding ruling:** Reserved/unclaimed handles stay non-oracular `404`. A retired handle is a public,
reason-free `410`, omitted from sitemap. Release is deliberate staff-only authority, never automatic, and
is distinct from suspending an account. Reissue transfers the name only: no identity, history, feedback,
rank, sales, cache or source relation.

**Decision:** Feature 017 may show private account-standing detail to the holder and the safe public
projection state. It imports the committed Feature 011 contract's exact
`identity.handle.release_retired@1`/`staff.handle_retired.release` identifiers, but defines no endpoint or
writer and treats execution as unavailable until Feature 007 publishes its reciprocal release port and
reauthentication; Feature 018 must also publish the retired/reissued projection. Audit evidence
must prove separate staff authority, zero timer path, sitemap removal and zero inheritance.

## R19 — Legal applicability and retention stay Feature 012-owned

**Confirmed:** Feature 012 owns legal package applicability/publication, consent acts/receipts and
counsel-controlled retention. A Feature 017 owner setting cannot establish lawful retention.

**Decision:** Every affected capability carries Feature 012 action class, package/manifest, receipt,
retention policy and challenge state. Missing/stale publication or counsel policy blocks execution.
GATE-017-05 can define lifecycle presentation and staging only after importing Feature 012's authority.
