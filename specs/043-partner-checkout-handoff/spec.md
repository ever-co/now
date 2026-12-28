# Feature 043: The partner hand-off on checkout — a seller's own front sends a buyer to Ever Now, gets them back, and recognises the sale

**Status**: **Draft — for approval, with one slice built.** The slice in
[The first slice, built](#the-first-slice-built) is built, so that Northwind Studio's own sites can send a buyer here
and get them back; everything else below is spec only: no plan and nothing built. Every open point carries the
default the build applies.

**Rulings** ([register](../../docs/decisions/rulings.md)): A listing site integrates with Ever Now only (D117, D126).
A seller's own front is a thin client: buying stays on Ever Now, whose checkout charges the client; the front
never takes payment. Approving this spec files the hand-off rules below as one D-ruling.

**Input**: a return address and a seller reference on the checkout hand-off, echoed on `time.slot_won`. The
reference already exists as `engagement_ref` (spec 033 FR-009), so this feature adds the return address, the web
plumbing for both, and the reference on the rest of the sale's events.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) · **PROGRAM
RULING** (a ruling this spec files when it is approved) · **PROPOSED** (this spec's shape) · **OPEN**
(settled by the stated default unless decided otherwise).

## Problem statement

app.northwind.example is where a Northwind Studio client signs in, looks at Northwind Studio's people, teams and operated
agents, and presses **Hire**. The purchase is Ever Now's: the client goes to the seller's profile on
`now.ever.co`, pays in Ever Now's checkout, and should then land back in app.northwind.example, where "My hires" shows
the new hire without staff typing anything. Any seller with its own front — an agency site, a
self-hosted Ever Ops, a directory — has the same need. In the code:

- **The reference exists, in the API only.** `POST /v1/checkout/intents` takes an optional `ref` (at most 64 of
  `[A-Za-z0-9-]`, `crates/checkout/src/prepare.rs` `engagement_ref`, `ENGAGEMENT_REF_MAX`), stores it on the
  intent (`checkout_intent.engagement_ref`, `crates/checkout/src/store.rs`) and copies it to
  `time.slot_won.engagement_ref` — on a buy-now at booking (`sale_facts::with_engagement_ref`), on an auction at
  close from the winning bid's checkout (`sale_facts::fill_sale`, `won_engagement_ref`). It is part of the
  request fingerprint, never rendered and never authorising (spec 033 FR-009). CONFIRMED.
- **The web never sends it.** The checkout script builds the intent body from the sheet's own fields
  (`apps/web/src/live/checkout.js` `prepare`: kind, key, accept, currency, amount, seller, tag, market, handle,
  offer, email) and no page reads a `ref` from its address. A link from a seller's front therefore cannot carry
  a reference into a browser checkout today; only a caller of the raw API can. CONFIRMED.
- **The return address is the server's.** The rail is sent back to
  `{EVER_NOW_WEB_URL}/pay/return?checkout={id}&token={public_token}` (`crates/checkout/src/prepare.rs` `return_url`;
  the hosted fallback's success and cancel addresses in `crates/checkout/src/sessions.rs` `ReturnTo`). The
  return page renders nothing from its query string and learns the outcome by polling
  `GET /v1/checkout/intents/{id}?token=` (D83 §3; `apps/web/src/routes/pay/return.tsx`). After a server-reported
  `booked` the script follows only the surface's own `data-checkout-done-url` (today set by `/claim` alone), and
  never when the account was just created. There is no caller-supplied return address. CONFIRMED.
- **The reference rides one event.** `engagement_ref` is a property of `time.slot_won.v2` only;
  `time.slot_started.v1`, `time.slot_ended.v2` and `time.slot_cancelled.v2` carry `slot_id` (and `sale` on
  started and ended) but no `engagement_ref` (`contracts/events/*.schema.json`). The workspace read-back
  `GET /v1/seller-workspace/slots[/{id}]` returns `slot_id`, `sale`, `sale_type`, seller, buyer, slot, money,
  status, refunds and `contact_exchanged_at`, but no `engagement_ref`
  (`crates/api/src/seller_workspace/readback.rs`). CONFIRMED.
- **The buyer's contact never rides an event** (D86; D119 §4; spec 033 FR-007): `time.slot_won` carries the
  buyer's account id only, and `buyer_contact` is read back on `GET /v1/seller-workspace/slots/{id}` once
  `contact_exchanged_at` is set, by owners and admins (`readback.rs`). CONFIRMED, and unchanged here.
- **A seller workspace has no hand-off settings.** Its routes are accounts, profiles, listings, availability,
  webhooks, events, payees, slots, payouts and Gauzy (`crates/api/src/lib.rs` `/v1/seller-workspace/*`); its
  credential scopes are a closed list (`crates/auth/src/workspace.rs`: `accounts.write`, `listing.write`,
  `availability.write`, `webhooks.write`, `events.read`, `payouts.route`, `payouts.read`, `usage.write`,
  `trial.decide`). CONFIRMED.

## Scope and ownership

### Owned by Feature 043

- The **hand-off link**: the two query parameters a seller's front adds to an Ever Now profile address, and the
  web plumbing that carries them into the checkout.
- The **return address** on a checkout intent: its validation against the seller workspace's **return origins**,
  its storage, and the buyer's way back after success, cancellation or failure.
- The **return origins** of a seller workspace (console and workspace API) and one new credential scope.
- **`engagement_ref` on the rest of the sale's events** and on the workspace read-back.

### Imported ownership

- **Spec 033** owns `engagement_ref`'s meaning (FR-009), the catalogue, the schemas and their versioning rule
  (additive within a version); **spec 034** owns the workspace, its credential and its closed scope list; **spec
  037** owns the purchase and its offers; **spec 040** owns the trial application and sale; **D83** owns the
  checkout surfaces and `/pay/return`.

### Out of scope

- Embedding Ever Now's checkout in a seller's page (the checkout stays on Ever Now's origin, D83); any buy-side
  authority for a workspace credential (D120 §3); a seller-supplied label or logo on Ever Now's pages; personal
  (non-workspace) sellers' return origins (OP-043-6); anything about the buyer's contact (D86 stands as is).

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D33 | No walled garden; a buyer can always go to the seller directly; nothing makes leaving harder | The hand-off makes the way back to the seller's own front easier; it is never required and never priced | Cites |
| D83 §3, §4 | The browser's return is not authority; `/pay/return` is the one return page | The rail still returns to `/pay/return`; the seller's address is offered from there, and its hint is never authority | Cites |
| D86 | The buyer's contact is disclosed at settlement, read back, never on an event | No contact on any event, return address or reference | Cites |
| D119 | The webhook catalogue, its names and schemas | `engagement_ref` added to three more events, additively | Cites |
| D120 §3 | The workspace credential has closed scopes and no buy-side authority | One new scope, `handoff.write`, with no buy-side authority | Cites |
| D124 | The trial slot | The trial application and sale carry the same pair once built | Cites |
| Spec 033 FR-009, FR-011 | `ref` from a "buy more" link, copied to `time.slot_won`; the other slot events gain `slot_id` | Any seller's front may set the `ref`; three more events and the read-back carry it | **Amends spec 033** (FR-009 generalised; additive schema change) |
| Spec 034 | Workspace resources and the closed scope list | Return origins as a workspace resource; scope `handoff.write` | **Amends spec 034** |
| Spec 040 | The trial application (not built) | Accepts the same `ref` and `return_to` | **Amends spec 040** (before its build) |
| D126 and the hand-off rules | See header | Implemented here for Ever Now's side | Filed on approval |

## Concepts

- **Seller's front** — any site of the seller's own (app.northwind.example for Northwind Studio) that sends a buyer to the
  seller's Ever Now profile to buy.
- **Hand-off link** — the profile address plus `ref` (the seller's own request id) and `return_to` (where the
  buyer goes after the checkout), e.g.
  `https://now.ever.co/wren-halley?ref=etr-01jdq3x8f2-k7m4&return_to=https%3A%2F%2Fapp.northwind.example%2Fhires%2F01JDQ3X8F2#market-title`.
- **Return origin** — an exact `https` origin (scheme, host, port) a workspace registers; `return_to` is
  honoured only when its origin is one of them, and only for a checkout naming one of that workspace's
  accounts.
- **Return hint** — the one query parameter Ever Now adds to `return_to` when it sends the buyer back. It tells
  the front which sentence to show first. It is never a fact about money (D83 §3).

## User scenarios and acceptance

### User Story 1 — A client hires from app.northwind.example and comes back to it (Priority: P1)

**Acceptance scenarios**:

1. **Given** Northwind Studio's workspace has the return origin `https://app.northwind.example` and owns the account
   `wren-halley` (fixed price, spec 037), **When** a client presses Hire in app.northwind.example and follows the
   hand-off link above, takes the 10-hour block and pays, **Then** the intent stores `engagement_ref =
   etr-01jdq3x8f2-k7m4` and the validated `return_to`; `/pay/return` shows the server-reported outcome and the
   receipt link; and the buyer is sent to
   `https://app.northwind.example/hires/01JDQ3X8F2?ever_now_checkout=booked`.
2. **Given** that sale, **Then** Northwind Studio's workspace endpoint receives one `time.slot_won` with
   `engagement_ref: "etr-01jdq3x8f2-k7m4"`, the account id of the buyer and no contact; app.northwind.example matches its
   request by the reference and shows the hire as "scheduled" without staff action.
3. **Given** the checkout created the buyer's Ever Now account, **Then** `/pay/return` does not navigate away (the
   buyer's next step is the sign-in link it shows) and offers **"Back to app.northwind.example"** instead.

### User Story 2 — The front follows the hire through its life (Priority: P1)

1. **Given** the sale of US1, **When** the slot starts, ends, or the buyer cancels before the start, **Then**
   `time.slot_started`, `time.slot_ended` and `time.slot_cancelled` each carry the same `engagement_ref` as the
   `time.slot_won` of that slot.
2. **Given** the workspace endpoint was down for a day, **When** it pages `GET /v1/seller-workspace/slots`, **Then**
   each slot carries its `engagement_ref`, so the front recovers without the replay.
3. **Given** a sale made with no reference (a buyer who came to the profile directly), **Then** every event says
   `engagement_ref: null` — a real state the front shows as "a purchase we did not start", never an error.

### User Story 3 — The hand-off is not an open redirect (Priority: P1)

1. **Given** the hostile corpus of FR-006 (another host, a look-alike host, `http`, a different port, userinfo,
   backslashes, a scheme-relative or `javascript:` address, an IP literal, an over-long value), **When** any of
   them is sent as `return_to`, **Then** the intent is refused `422 return_not_allowed` before the rail is
   called, and nothing is stored.
2. **Given** a valid `return_to` for Northwind Studio's origin, **When** it is sent on a checkout for a seller outside
   Northwind Studio's workspace, **Then** it is refused the same way: an origin is honoured only for its own
   workspace's sales.
3. **Given** a stored `return_to`, **When** somebody edits the `/pay/return` address, **Then** nothing changes: the
   address back is read from the intent record behind the read token, never from the query string.

### User Story 4 — A workspace owner manages its return origins (Priority: P2)

1. **Given** the owner or an admin in the console, or a workspace credential holding `handoff.write`, **When**
   they add `https://app.northwind.example`, **Then** it is stored lower-cased and punycoded, and listed with who added it
   and when.
2. **Given** an origin removed later, **Then** an intent already prepared with it no longer offers the way back
   (FR-012), and new intents naming it are refused.

### User Story 5 — Cancel, abandon, fail (Priority: P2)

1. **Given** a buyer on the hosted fallback who walks away from Stripe's page, **Then** Stripe returns them to
   Ever Now's `/pay/return?…&cancelled=1` (never to the seller's address directly), which shows the outcome and
   **"Back to app.northwind.example"**, linking to `return_to` with `ever_now_checkout=not_booked`.
2. **Given** a declined card or an expired intent, **Then** the same link is offered with `not_booked`; given a
   payment still pending when the poll gives up, `pending`.

### Edge cases

- **Open redirect.** Covered by US3 and FR-006: exact origin equality after WHATWG URL parsing, never a prefix,
  suffix or substring test; the label shows the host Ever Now parsed, never text the front supplied.
- **Tampering with the reference.** Anyone can write a hand-off link with any `ref`, including a copy of
  another client's. Ever Now does not and cannot tell; the reference only correlates. The front MUST treat a
  sale's `ref` as a claim to verify (the seller is its own, the request is open and expects a purchase, and,
  after settlement, the contact read-back matches the requester), and SHOULD mint references with at least 128
  bits of randomness. Stated in the developer docs (FR-019).
- **Two writers of one field.** A seller's front writes its own request id; an Ever Ops "buy more" link writes a
  Ever Ops engagement id. Both reach the same workspace's endpoints. Every consumer MUST treat a `ref` it did not
  mint as "no correlation", never as an error: Ever Ops starts or tops up an engagement by its other keys, and the
  front looks the sale up by `slot_id` (the Ever Ops side is specified in
  Ever Ops).
- **A replay with a different address.** `return_to` joins the request fingerprint beside `ref`: the same
  idempotency key with another `return_to` is the existing spent-key `409`.
- **Expired, voided, refused or cancelled intents.** The way back is still offered (with `not_booked`); an
  intent that is past `pending` is never re-prepared by following the link again — a new link makes a new
  intent.
- **An origin removed between prepare and return.** No way back is offered; the page keeps its own dashboard and
  board links (FR-012).
- **A suspended or closed workspace, or a closed seller.** The checkout is refused as today
  (`refuse_closed_seller_named`); the way back is not offered for a refused intent that was never stored.
- **The buyer wanders within Ever Now before buying** (reads another tab of the profile, opens the pricing page).
  The pair is kept for that seller in the tab's session storage (OP-043-8), never across sellers; when it is
  lost the sale arrives with `engagement_ref: null` (US2.3).
- **A claim or an activation** (no seller): `return_to` is refused `422`; `ref` keeps today's behaviour.
- **An auction.** A booked bid is a placed bid, not a won slot: the hint is `booked` and the developer docs say
  so; the sale, if it comes, is `time.slot_won` at close with the bid's `ref` (as built).
- **Two tabs, two hand-offs for one seller.** Each tab's session keeps its own pair; each intent stores its own.
- **The buyer's contact in a reference.** The charset (`[A-Za-z0-9-]`) cannot hold an e-mail address; the docs
  forbid putting personal data in a reference, because it is copied to every endpoint the workspace has and kept
  in the outbox.

## Functional requirements

### A. The hand-off link

- **FR-001** (PROPOSED) A public profile address (`/@{handle}`) MAY carry `ref` and `return_to` as query
  parameters. The profile's server render MUST NOT depend on them: neither value appears in the HTML, the
  canonical URL is the bare `/@{handle}`, and no cache key varies on them. They are read by the checkout script
  only.
- **FR-002** The checkout script MUST send `ref` and `return_to` from the page address in the
  `POST /v1/checkout/intents` body of a `purchase` or a `bid` on that profile's seller, and send neither on any
  other kind or seller. It MUST keep the pair for that seller in the tab's session storage for 60 minutes
  (OP-043-8), so navigating within Ever Now does not drop it.
- **FR-003** Spec 033 FR-009 is generalised: the `ref` MAY come from any seller's front (an Ever Ops "buy more"
  link is one case), with the same shape and the same rules — never rendered, never authorising, part of the
  fingerprint.

### B. The return address

- **FR-004** `POST /v1/checkout/intents` MUST accept an optional `return_to` (string, at most 1,024 bytes).
  Present, it MUST be validated before the rail is called and before any row is written; it is stored on the
  intent beside `engagement_ref` and joins the request fingerprint.
- **FR-005** `return_to` MUST be refused `422 return_not_allowed` unless the intent's kind is `purchase` or `bid`
  and its seller is an account of a seller workspace that is not suspended or closed.
- **FR-006** `return_to` MUST be parsed with WHATWG URL rules and refused `422 return_not_allowed` unless:
  scheme `https`; no username or password; the host is a DNS name (no IP literal, no trailing dot, not
  `localhost`), compared after lower-casing and IDNA to punycode; and the origin (scheme, host, port) is
  **exactly equal** to one of the workspace's return origins. Path, query and fragment are free. The test
  corpus MUST include at least: `https://app.northwind.example.evil.example`, `https://evil.example/?u=https://app.northwind.example`,
  `https://app.northwind.example@evil.example`, `https://app.northwind.example\@evil.example`, `//app.northwind.example`,
  `javascript:alert(1)`, `data:text/html,x`, `http://app.northwind.example`, `https://app.northwind.example:8443`,
  `https://app.northwind.example.`, a homograph of `northwind.example`, `https://127.0.0.1`, and a 1,025-byte value — each
  refused — with `https://APP.Northwind.Example/hires/x` accepted as the control.
- **FR-007** The rail MUST still be sent back to Ever Now's own `/pay/return` (D83 §4), on the Payment Element
  and on the hosted fallback alike. A seller's address is never handed to the rail.
- **FR-008** `GET /v1/checkout/intents/{id}?token=` MUST return `return_to` (the stored, validated value) and
  `return_label` (the parsed host, e.g. `app.northwind.example`) when the intent has one and its origin is still
  registered; the return page MUST build the way back only from that response, never from its own query string.
- **FR-009** On a server-reported `booked`, the return page MUST navigate to `return_to` with the hint added,
  unless the checkout created the buyer's account, in which case it MUST show the sign-in note and a
  **"Back to {return_label}"** link instead (the rule `data-checkout-done-url` already follows). On any other
  terminal state, and when the poll gives up, it MUST show the same link. The receipt link is set before any
  navigation, as today.
- **FR-010** (OPEN, default OP-043-4) The hint is exactly one parameter, `ever_now_checkout`, set (replacing any
  existing one) to `booked`, `pending` or `not_booked`. Nothing else is added: no checkout id, no token, no sale
  id, no buyer data.
- **FR-011** The checkout sheet MUST offer **"Cancel and go back to {return_label}"** once the intent is
  prepared with a `return_to`; following it adds `ever_now_checkout=not_booked` and leaves the intent to expire as an
  abandoned one does today.
- **FR-012** The way back MUST be re-checked at read time: an intent whose origin was removed from the workspace
  since it was prepared returns no `return_to`, and the page offers only its own links.

### C. Return origins

- **FR-013** A seller workspace MUST hold up to 10 return origins (OP-043-2): each an `https` origin with a DNS
  host and an optional port, no path, no wildcard, stored normalised (lower case, punycode, default port
  dropped), with `added_by` and `added_at`. Routes: `GET /v1/seller-workspace/return-origins`,
  `POST /v1/seller-workspace/return-origins`, `POST /v1/seller-workspace/return-origins/{id}/remove`, and the
  same list in the workspace console.
- **FR-014** (OPEN, default OP-043-1) Owners and admins (console, as people) and a workspace credential holding
  the new scope **`handoff.write`** MAY change the list; members and other scopes MAY read it. `handoff.write`
  carries no buy-side authority (D120 §3) and is added to spec 034's closed scope list; every change is written
  to the workspace audit log (`workspace::audit`), as listing changes are.

### D. The reference on the sale's events

- **FR-015** `time.slot_started` (v1), `time.slot_ended` (v2) and `time.slot_cancelled` (v2) MUST gain an optional
  `engagement_ref` (`string | null`), equal to the `engagement_ref` of the `time.slot_won` of the same `slot_id`
  (null when it had none). The change is additive within each version (spec 033's rule): the property is added,
  not made required, so recorded fixtures still validate; new valid and invalid fixtures are added.
- **FR-016** `GET /v1/seller-workspace/slots` and `GET /v1/seller-workspace/slots/{id}` MUST carry
  `engagement_ref` on every slot, under the read rule they already have (`payouts.read` or a member).
- **FR-017** No event, read-back field, return address or hint MAY carry the buyer's e-mail, name or company
  (D86; spec 033 FR-007). A privacy test asserts it on every event of a hand-off sale, with a known-good control.
- **FR-018** (amends spec 040, before its build) The trial application MUST accept the same `ref` and
  `return_to` under the same rules; the trial's events (`trial.applied`, `trial.approved`, `trial.declined`,
  `trial.expired`) and its `time.slot_won` (`sale_type = trial`) carry the `engagement_ref`.

### E. Docs and contracts

- **FR-019** The developer docs and the OpenAPI document MUST describe the hand-off link, `return_to`, the
  return origins, the hint and its non-authority, the reference's verification duty (Edge cases), and that a
  reference must carry no personal data.
- **FR-020** The hand-off is optional and free: a profile without the parameters behaves byte for byte as
  today, and no fee, rank effect or ordering depends on whether a sale came through a hand-off (D33).

## Key entities

- **`checkout_intent.return_to`** — new nullable column beside `engagement_ref` (plugin-owned migration, D70).
- **Workspace return origin** — `(workspace_id, origin, added_by, added_at, removed_at)`, unique on
  `(workspace_id, origin)` among live rows; referenced by value, no cross-schema foreign key (D70).

## Success criteria

- **SC-001** A test purchase on `now-stage` started from `app-stage.northwind.example` lands the buyer back on the app,
  and the app's request moves to "scheduled" from `time.slot_won` alone, with no staff action.
- **SC-002** Every hostile `return_to` in the FR-006 corpus is refused and the control is accepted (0 false
  accepts, 0 false refusals).
- **SC-003** For a hand-off sale, all four slot events and the read-back carry the same `engagement_ref`.
- **SC-004** No buyer contact appears in any event, read-back field, return address or hint of a hand-off sale.
- **SC-005** A profile requested with the parameters renders neither value and keeps the bare canonical URL.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | A hand-off purchase stores `ref` and `return_to`; `time.slot_won` carries the ref | The same purchase without parameters carries `null` |
| A2 | Booked, account existed: the page navigates to `return_to?ever_now_checkout=booked` | Booked, account created: no navigation, the back link is shown |
| A3 | The FR-006 corpus is refused `422` before the rail is called (fake rail records no call) | `https://APP.Northwind.Example/hires/x` is accepted |
| A4 | A valid origin of workspace A on a checkout for workspace B's seller is refused | The same address on A's seller is accepted |
| A5 | An edited `/pay/return` query changes nothing the page offers | The record's `return_to` is what is offered |
| A6 | Started, ended and cancelled carry the won event's ref; old fixtures still validate | A fixture with `engagement_ref: 7` fails the schema |
| A7 | The read-back carries `engagement_ref` | A slot sold without one reads `null` |
| A8 | No buyer contact on any event or in the return | A fixture event carrying `buyer_email` fails the privacy test |
| A9 | A removed origin stops being offered on an already prepared intent | A still-registered origin is offered |
| A10 | Same key, different `return_to` → `409` | Same key, same body → the stored preparation |
| A11 | Hosted fallback: Stripe's success and cancel addresses are Ever Now's `/pay/return` | — |
| A12 | `handoff.write` changes the list; `listing.write` alone is `403` | The owner in the console changes it |
| A13 | A profile requested with `ref` and `return_to` contains neither value and links the bare canonical URL | A profile whose seller link is set still renders that link |

## Plugin surface

- **Checkout crate**: `PrepareRequest.return_to`, validation, fingerprint, column, state body.
- **Seller workspace** (API module and store): return origins, scope `handoff.write`, audit rows, read-back field.
- **Auction engine and `sale_facts`**: `engagement_ref` composed onto the three slot events.
- **Web**: `live/checkout.js` (parameters, session storage, cancel link), `/pay/return` way back, console list.
- **Contracts**: three schemas (additive), fixtures, OpenAPI, developer docs.
- One migration in the checkout plugin, one in the workspace plugin. No new event type.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-043-1 | Who may change return origins | Owners and admins in the console, and a credential with the new scope `handoff.write` |
| OP-043-2 | How many per workspace | 10 |
| OP-043-3 | Proof that the workspace controls an origin | Not required: an origin only ever serves the workspace's own sales and is shown by its host |
| OP-043-4 | What Ever Now adds to `return_to` | One hint, `ever_now_checkout=booked \| pending \| not_booked`; nothing else |
| OP-043-5 | Navigate on `booked` automatically | Yes, unless the account was just created (then a link) |
| OP-043-6 | Personal (non-workspace) sellers | Not in this feature; additive later |
| OP-043-7 | Loopback origins for local development | Refused everywhere by default; a deployment may allow `http://localhost` and `http://127.0.0.1` with `EVER_NOW_HANDOFF_ALLOW_LOOPBACK=true`, refused in production posture |
| OP-043-8 | Keeping the pair while the buyer browses | Session storage, per seller, 60 minutes |
| OP-043-9 | Refund events (`money.refund_*`) carry the ref too | No: they name `slot_id`, which the front already holds |

## The first slice, built

What a seller's own site needs to send a buyer to a seller's page and offer them the way back. It is the
hand-off link and the return address (sections A and B), with the return origins taken from the deployment
instead of from each workspace.

| Requirement | Built | Note |
|---|---|---|
| FR-001, FR-002 | Yes | `/@{handle}?ref=…&return_to=…`. The checkout script reads the pair and nothing renders it; `return` is read as another spelling of `return_to`. Kept per seller in the tab's session storage for 60 minutes. A `ref` that is not 1–64 of `[A-Za-z0-9-]` is left out by the script, so a mistyped link does not stop a purchase. The pair is put by when the buyer arrives on the seller's page (the script reads it at load), so one who reads another page and comes back still buys with it. |
| FR-003 | Yes | Any front may set the `ref`. Nothing about `ref` changed in the API. |
| FR-004 | Yes | `return_to` on `POST /v1/checkout/intents`, validated before the rail is called and before a row is written, stored on `checkout_intent.return_to`, part of the request fingerprint. |
| FR-005 | **Narrowed** | Refused unless the kind is `purchase` or `bid` and a seller is named. The seller need not belong to a workspace: with the origins the deployment's (below) there is no workspace to tie them to. |
| FR-006 | Yes, **against the deployment's list** | The rule and the corpus as written: `https`, no credentials, a DNS host, origin exactly equal. The origins are the deployment's, `EVER_NOW_HANDOFF_RETURN_ORIGINS` (comma-separated `https` origins; unset and empty both mean none; a value that does not parse refuses the boot). A value with a backslash, a control character or white space is refused before it is parsed. |
| FR-007 | Yes (unchanged code) | The rail still returns to Ever Now's `/pay/return`; the seller's address is never handed to it. |
| FR-008, FR-012 | Yes | The state read returns `return_to` and `return_label` only while the stored address's origin is still one of the deployment's; the page builds the way back from that read alone. The prepared body carries the same two. |
| FR-009, FR-010 | Yes | On the server's `booked` the page goes to `return_to` with `ever_now_checkout=booked`, unless the checkout created the account; then, and on every other ending and when the poll gives up, it shows **"Back to {return_label}"** with `booked`, `not_booked` or `pending`. Exactly that one parameter is added, as text: one already there is dropped (by its decoded name) and the rest of the address comes back byte for byte, not re-encoded. The page goes back with `location.replace`, once per checkout in a tab: opened again it stays, with the link and the receipt, and a browser with no storage is shown the link and never sent. On the in-page sheet and on `/pay/return` alike. **The hint is not proof**: the holder of any booked checkout's id and token can send somebody to an accepted address with `booked` on it, so a front confirms a sale by `time.slot_won`, never by the hint or the Referer. |
| The web's own refusal handling | Added | When the API refuses the return address (`return_not_allowed`), the script prepares the same purchase once more without it, under a new key: the address is a courtesy to the seller's site, the purchase is the buyer's. |
| FR-011 | No | "Cancel and go back to {return_label}" on the sheet before paying. |
| FR-013, FR-014 | No | Return origins as a workspace's own list, the console, and the `handoff.write` scope. Until then a seller outside Ever's own sites cannot name an origin without the deployment's operator. |
| FR-015 to FR-018 | No | `engagement_ref` on the started, ended and cancelled events and on the read-back; the trial. `time.slot_won` carries it, as before. |
| FR-019 | In part | The API reference (`/docs/api`) and the OpenAPI summaries describe `ref`, `return_to`, the hint and its non-authority. The verification duty and the longer guide are not written. |
| FR-020 | Yes | A link without the parameters behaves as before. |

Proof: `crates/api/src/handoff.rs` unit tests (FR-006's corpus and more of its kind, each refused, with the
controls; the deployment's list parsed strictly; the read-time re-check), `crates/api/tests/checkout_handoff.rs`
(Postgres and the fake rail, through the router: A1, A3, A5, A9, A10 and FR-005, each with its control),
`apps/web/src/checkout.test.ts` (the script: what is sent and for which seller, the hour it is kept, the refusal
it recovers from, the way back built from the server's answer only, the hint, and the navigation rule).

## The D33 check (no walled garden)

- The hand-off **adds an exit**: after paying, the buyer is offered the seller's own front, by name.
- Nothing is gated: the profile, the seller's own link and the checkout work exactly as today without the
  parameters (FR-020); the seller's link stays on the profile for everyone.
- No fee, rank effect, ordering or penalty depends on a hand-off, and no clause asks the seller to send buyers
  through Ever Now.
- The reference is the seller's own data, handed back to the seller only; Ever Now does not interpret it.

## Related features

| Spec | Ruling | Built | What a seller's front uses it for |
|---|---|---|---|
| `040-trial-slot` | D124 | Partly scaffolded: the `trial.*` event schemas and the `trial.decide` scope shipped; the application, approval and charge are not built | A trial through Ever Now |
| `039-usage-reports-minute-pools` | D123 | Not built | The hours left on each hire |

## Deviations

1. **No `partner_ref`.** A new seller reference is not needed; `engagement_ref` already
   is one, so this spec reuses it and generalises who may set it.
2. **The rail never returns to the seller.** The return address is on the checkout hand-off; the
   rail keeps returning to Ever Now's `/pay/return`, which hands the buyer on, so the outcome a buyer sees first
   is always read from Ever Now's record (D83 §3).
3. **A web change, not only an API one.** The reference must reach the checkout; the browser
   checkout never sent it, so FR-001–FR-002 add the plumbing.

## Assumptions and dependencies

- Builds on spec 033 (built, phase B), spec 034 (built) and spec 037 (built). FR-018 lands with spec 040's build.
