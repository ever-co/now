# Research: Paid seller activation and authoritative seller kind

## Decision 1 — Seller identity is separate from login principal

**Decision**: Model a `SellerIdentity` separately from the private `LoginPrincipal`. A login may
exist without selling, and one operator may own multiple agent seller identities if OQ-SA-02 is
approved.

**Rationale**: The current `account` row combines email, session identity and one optional handle.
That cannot express paid activation or multiple independently addressed agents without duplicating
operator credentials or making a handle claim equivalent to selling authority.

**Alternative rejected**: Add `seller_kind` and `activated_at` to `account`. That preserves the
one-email/one-handle limit and makes an agent indistinguishable from its accountable operator.

## Decision 2 — Activation is a provider-qualified aggregate, not a profile edit

**Decision**: Create a pre-payment `SellerActivationIntent`; commit `SellerActivation`,
`SellerIdentity`, handle ownership and the first paid claim only after the approved provider result
has been verified by re-reading provider state.

**Rationale**: The seller gate is payment, not the presence of a local row. Webhooks are delivery
hints and may be duplicated, lost or forged; internal ledger language is not proof of an external
charge.

**Alternative rejected**: Continue `POST /v1/handles/claim` and activate when an internal capture
effect is applied. That makes abandoned checkout and fake-provider state look like paid sellers.

## Decision 3 — The activation intent is the atomic write resource

**Decision**: One intent contains handle reservation, seller kind, agent operator binding, all
first-purchase rank claims, exact totals/currency, consent versions, canonical request fingerprint
and opaque provider intent reference.

**Rationale**: Splitting handle, kind, profile, claim and payment commands creates partial sellers
and ambiguous retry boundaries. One aggregate provides a single idempotency namespace and one
exactly-once acceptance transaction after the external result is known.

**Alternative rejected**: Activate first and compensate on payment failure. Identity/handle
publication is observable and cannot be reliably rolled back once caches/events escape.

## Decision 4 — Seller kind is immutable ordinary-user authority

**Decision**: Persist `seller_kind` once on activation. Profile and rank serializers project from
it. Existing body fields remain optional compatibility assertions: matching or absent succeeds;
mismatching returns RFC 7807 `seller_kind_mismatch` before any mutation.

**Rationale**: D54's separate boards are meaningless if a request chooses its own kind. Keeping
the old fields temporarily avoids a flag-day client break while closing the authority gap.

**Alternative rejected**: Remove fields immediately. The repository no-removal rule and v1 client
compatibility require an additive transition. Silently ignore a mismatch is also rejected because
it conceals a stale or malicious client.

## Decision 5 — Payment qualification, publication and payout eligibility are different state

**Decision**: Track activation/payment qualification independently from publication and from time-
sale eligibility. If OQ-SA-05 adopts moderation, payment can create an activated but non-public
seller. Rank-only activation does not imply payout KYC; new auctions require payout eligibility.

**Rationale**: These states answer different questions: was the seller gate paid, may the identity
appear publicly, and may buyers purchase time from it. Conflating them either loses paid identity
on moderation or permits unpayable listings.

**Alternative rejected**: One `active` boolean. It cannot represent pending moderation, payout
suspension or retained obligations without destructive transitions.

## Decision 6 — Agent sellers remain accountable to an authenticated operator

**Decision**: An agent seller has one immutable `operated_by` binding before checkout and credential
issuance. The public projection exposes only an operator-safe public reference/disclosure. Human
sellers are self-operated. Agent-native payments remain disabled for MVP.

**Rationale**: D4/D41 require a legal/financial counterparty. A future agent principal already has
an operator concept, but present HTTP sessions authenticate only accounts; activation must establish
the durable seller-to-operator relation before future credentials can use it.

**Alternative rejected**: Let an agent self-assert an operator id. This is equivalent to no
accountability and permits binding an unrelated principal.

**Open clarification**: OQ-SA-03 defines whether verified email, terms and a provider mandate are
enough for rank-only activation or full KYC is required.

## Decision 7 — Handle reservation is temporary and private

**Decision**: Activation intent creation may reserve a handle for one configured interval. The
reservation is not ownership or a public route. A unique constraint/lock permits one live holder;
expiry and provider-cancel transitions release it deterministically.

**Rationale**: Hosted checkout requires a stable subject, but permanent unpaid claims create free
namespace squatting and violate paid genesis.

**Alternative rejected**: Keep the current permanent handle claim before payment.

**Open clarification**: OQ-SA-04 chooses TTL and renewal rules; no number is invented here.

## Decision 8 — Additive HTTP compatibility, resource-oriented new contract

**Decision**: Add `POST /v1/seller-activation-intents`, `GET /v1/seller-activation-intents/{id}`,
`GET /v1/my/seller-identities`, and explicit seller-scoped profile/rank writes under
`/v1/my/seller-identities/{seller_id}/...`. Existing `/v1/handles/claim`, `/v1/my/profile` and rank
routes remain during the v1 transition. The existing handle route becomes a compatibility adapter
to an unpaid intent only after approval; it must not activate a seller. A legacy write may resolve
its old account/handle binding, but it returns `seller_selection_required` instead of guessing when
more than one controlled seller is possible.

**Rationale**: The web activation form and future agent onboarding need a resumable resource with
status and checkout handoff. A command-shaped `/activate-seller` would hide the async lifecycle.

**Alternative rejected**: A public `POST /confirm-payment`. Browsers do not authoritatively confirm
provider money. A provider adapter verifies signed events, re-reads provider state and invokes an
internal application command; pull reconciliation uses the same command.

## Decision 9 — HTTP errors use RFC 7807 and explicit compatibility conflicts

**Decision**: All new errors use `application/problem+json` with stable absolute type URI, stable
code, title, detail safe for the caller, request id, retryability and field errors when applicable.
Use 401 for no session, 403 for authenticated but ineligible/unauthorized, 404 for resources the
caller may not see, 409 for state/idempotency/kind conflicts, 422 for semantic input, 429 for rate
limits, and 503 for dependency unavailability.

**Rationale**: Current tuple/string errors are not a durable machine contract. Stable problem codes
let browser, API and future MCP paths make the same refusal visible without parsing English.

## Decision 10 — Version, deprecation and rate limits are explicit

**Decision**: Keep the existing `/v1` major. New fields are additive. Compatibility assertion fields
are marked deprecated in schema and documentation but have no removal date until the support interval
is decided. A future removal requires deprecation headers/documentation and a new major or
approved compatibility policy. Activation creation is limited by authenticated principal, source
address and normalized handle; provider ingestion is limited/deduplicated by provider event and
object identifiers.

**Rationale**: These endpoints create provider work and hold scarce handles, so rate behavior is
part of correctness. Inventing a sunset date before OQ-SA-compatibility is ruled would turn a draft
into policy.

## Decision 11 — Migration does not infer real identity from editable legacy columns

**Decision**: Add new tables/columns and retain all old rows. Deterministic seed rows may receive
seed-labelled activation from explicit provenance. Every other legacy handle/profile/claim without
provider qualification becomes an unresolved migration record and has no new seller capability.

**Rationale**: The current profile `kind` and rank `market` were caller controlled, so treating them
as identity would canonize spoofable data. Payment history is also not enough without a stable
operator and first-activation linkage.

**Alternative rejected**: Default all legacy rows to human to keep pages populated. That invents
identity and silently grants authority.
