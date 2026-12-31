# Seller workspaces

*Spec 034, ruling D120. Phase 1: the workspace, its people, its credential, its accounts, and
their profiles and listings. Phase 2: workspace webhooks and replay. Phase 3: payees, payout routing and
the sales and payouts read-back. Phase 4: operator slots and the scheduled start. Phase 5: the console
at `/dashboard/workspace` (`specs/034-seller-workspace-api/tasks.md`).*

## The shape

A provider (an agency, or Ever Ops on its behalf) keeps **one account = one handle** for every profile it
sells, and still has one login, one credential and one audit trail. So a **workspace** owns seller
accounts rather than merging them:

| Thing | Where | What it is |
|---|---|---|
| `workspace` | core | name, owner, merchant-of-record entity, the seller-terms acceptance, suspension |
| `workspace_member` | core | people (`owner`, `admin`, `member`); removal is a column, never a DELETE |
| workspace-owned account | core `account` | `workspace_id` set, **`email` NULL**, one handle, no session, no key, no buy side |
| `workspace_credential` | core | `ever_now_ws_…`, SHA-256 at rest, closed scope vocabulary, no caps |
| `workspace_account_request` | core | what each creation asked, so a replay answers the same account |
| `workspace_audit` | core | every write, in the write's transaction; also what the rate limits count |

## Two credentials, two tables

An operator key (`ever_now_live_…`) acts as **one account on the buy side**, inside caps (D96 §2). A
workspace credential (`ever_now_ws_…`) acts for **a workspace on the sell side**, inside scopes, and has no
buy-side authority — which is why it has no caps (D120 §3). The API classifies the raw value by prefix
before any lookup (`crates/api/src/auth.rs` `Credential`), so the two tables are never asked about each
other's tokens.

**Refusal by construction.** `request_actor` — the resolver every route outside
`/v1/seller-workspace` uses — answers `403 workspace_credential_not_accepted` for a workspace credential
before reading anything. A route added later inherits that refusal without anyone remembering it. Inside
`/v1/seller-workspace`, the console-only routes (credentials, members, ownership, audit) answer `403
console_only` to a credential: a credential must never be able to widen itself.

## Tenancy

Every lookup of an account or credential carries the caller's workspace id **in the query**
(`ever_now_auth::workspace::owned_account` and friends), so another workspace's id answers `404`, the same
as an id that never existed. The tenancy suite (`crates/api/tests/seller_workspace.rs`) proves it with a
deliberately dirty, unscoped lookup that does find the other workspace's account — the control that shows
the `404` is the scoping's doing.

## Writes land where the console's land

`PUT …/profile` and `PUT …/listing` call `profiles::save_profile_for` and `market::upsert_listing_for`:
the bodies of `PUT /v1/my/profile` and `PUT /v1/sellers/{seller}/listing`, extracted rather than copied.
The minimum sale, the round freeze, the screen and the write-once kind therefore apply identically to Ever
Ops's pushes and to the console.

**Versions.** A card has its own `version`; the workspace's profile write compares `If-Match` against it
under the row lock, writes its audit row in the same transaction, and rolls back a write that changed
nothing observable and filed nothing for review, so its version does not move. A listing's version is a digest of every stored term a buyer is
offered, so any change — an edit, a sale's ratchet (D9), a pending reset — moves it and a no-op write does
not; `If-Match` compares it. The last writer's `source` (`console` or `workspace_api`) is read from the
audit log.

## People and the second factor

People are **invited**: the owner names an address and a role, the person gets a magic link to their
own mailbox, and the role is live only once they accept (`POST /v1/my/workspaces/{id}/accept`). Until
then they read nothing and receive no seller mail — an owner's typo must not route buyers' contact
details to a stranger (D86). Owners and admins write what a credential writes; members read. A
staff-suspended person reads and writes nothing (D78 §2), and a staff-suspended workspace-owned account's
profile and listing cannot change. Owner-only actions (mint or revoke a
credential, change membership, transfer ownership) need an enrolled owner's TOTP code in `Ever-Now-Second-Factor`,
verified with the account-level factor machinery staff already use (D97 §1), in a transaction committed on
both paths so a wrong code is counted toward the lockout. Staff grant holders always need a factor. Other owners may
work without one, even when the deployment has no key. A missing key never turns off an enrolled factor.
The console calls `/v1/my/second-factor/enrol|confirm` and uses `qrcode-generator` in the workspace to
encode the exact provisioning URI. The QR, key and recovery codes stay in the one-time setup response.

An owner who has lost the authenticator spends one of the ten recovery codes at
`POST /v1/my/second-factor/recover` (spec 047 FR-010). The code does not stand in for the factor: it ends it. In
one transaction the code is spent, the factor is turned off and its seed retired (the row's replay step is set
past every step there is, so no code of the lost authenticator is accepted until a new enrolment writes a new
seed), every other session of the account is signed out, the account's address is mailed, and each workspace
the person owns gets a `second_factor.recover` row in its audit log. Enrolling and confirming leave
`second_factor.enrol` and `second_factor.confirm` rows the same way, with one exception: beginning again over an
enrolment that was never confirmed writes no row, because it changes nothing a workspace depends on and these
rows count toward the workspace's write budget. One account may begin five enrolments a minute on the public
site (`429 enrol_rate_limited` after that, counted from the recovery-code sets). A code works once (one conditional write),
a wrong one counts toward the same lockout as a wrong authenticator code, and with no factor enrolled the
request is `409 second_factor_not_enrolled` and spends nothing. The staff route (`POST /v1/staff/2fa/recover`)
runs the same function. The overview reports the codes that can be spent under
`caller.second_factor.recovery_codes_left`. Replacing a factor still overwrites it at once: until the new one is
confirmed the person has none. That locks nobody out: with no factor enrolled, setting one up again needs no code.

## Deactivation

`PATCH …/accounts/{id} {deactivated: true}` stops the account selling through the seller's own pause
(D43, remembering whether it paused) and takes it off the public surfaces: its profile and market answer
`404` exactly as a handle with no card or listing does, and no rank can be claimed onto it. Reactivating
restores both. Board rows already earned stay as history.

## Mail

A workspace-owned account has no mailbox. The notify plugin addresses its seller mail to the workspace's
owner and admins who have accepted (`ever_now_auth::workspace::seller_recipients`) — never to a member,
never to a pending invitee, and never to a missing address, so no `mail_outbox` row is written without
one. Each such mail names the account in its subject (`[@handle] …`) and first line, because an owner
with thirty accounts has to know which one sold.

## Limits

1,000 accounts per workspace; 60 creations and 600 other writes a minute, counted from the audit log so the
limits hold across API replicas; `429` with `Retry-After: 60`.

## Payees and payout routing

One connected account receives for many seller accounts (FR-026–FR-033). The rail keeps **one KYC record
per connected account** (`p_payments_stripe.payee`, held by the account that onboarded it); a workspace
holds **grants** to route to payees (`payee_grant`: its `own`, or an attached `seller_of_record`), and
each account may carry a **route** (`account_payout`). A transfer's destination is the route when there
is one, else the account's own payee — so a personal seller is paid at the payee it onboarded
(FR-029), and one
`account.updated` updates every routed account at once (FR-030). Tier, guard and refusal window stay the
selling account's own (FR-031).

- **Own payee.** The owner starts Express onboarding with a code if enrolled
  (`POST /v1/seller-workspace/payees/onboard`); the KYC record is the owner's account's, so an owner who
  already sells personally resumes the same position rather than creating a second.
- **Seller-of-record payee.** Staff holding `payee.register` registers a position that already exists
  (`POST /v1/staff/accounts/{id}/seller-of-record`, audited with a reason); an owner attaches it with the
  second factor if enrolled and the terms version they were shown. It is attachable only under the entity it was
  onboarded with (FR-032).
- **Routing** is `payouts.route` (or an owner/admin session): `PUT …/accounts/{id}/payee`. A payee the
  workspace does not hold answers `422 payee_not_attached` and writes nothing; detaching a payee is refused
  while any account is routed to it. The revoke locks the grant `FOR UPDATE` and a route locks it
  `FOR SHARE`, so no account is ever left routed to a payee its workspace no longer holds. An account
  that is ON SALE is not moved to a payee that cannot receive (`409 payee_cannot_receive`, the route
  unchanged): the route locks the listing first, so it and a resume cannot pass each other. A paused
  account may be routed to any payee the workspace holds.
- **The worker** resolves a transfer's payee in its first transaction: the seller's handle to its account,
  then the account to its routed position (`CheckoutBackend::payout_position`), so a transfer booked
  to `seller:{handle}` never reaches the rail as a handle (which would park as "not an account id").
  A workspace-owned account with **no route** waits: its job is released for retry, the money stays
  owed and the transfer booked, and the first pass after the workspace routes it pays it. That is
  the fallback for an account already on sale, not something the API lets an account walk into:
  putting a workspace account ON sale is refused, with nothing written, unless it is routed to a
  payee that can receive payouts at that moment — `409 payee_required` with no payee, `409
  payee_cannot_receive` while the payee's onboarding is unfinished — on a resume, a reactivation
  that would restore a sale, `paused: false` in a listing write, and a first listing that is not
  `paused: true` (`refuse_sale_without_payee`). "Can receive" is the stored standing the console
  shows, as fresh as the rail's last `account.updated`; a payee that stops receiving later pauses
  nothing by itself, and a transfer to it is then refused by the rail and parked. The
  destination is **pinned** on the movement's first attempt (`ever_now_rail_call.payee_position`), so a
  retry under the same idempotency key names the same position even if the route moved meanwhile.
- **Ownership.** An `own` payee is the owner's personal KYC record, so the workspace cannot be handed
  to another owner while accounts are routed to it (`409 own_payee_in_use`); `held_by_owner` on each
  payee says whose record it is.
- Payees are named above the rail by an opaque id (`payee_…`, a digest of entity and position); the rail's
  own identifier for the connected account never leaves the plugin.

## Sales and payouts read-back

`GET /v1/seller-workspace/slots?since=` pages the workspace's sales in commit order, keyed on the
`time.slot_won` outbox row the sale committed with, so a page boundary can never fall between a sale and
the fact that announced it. `GET …/slots/{id}` adds `buyer_contact` only once `contact_exchanged_at` is
set — the one stored fact every D86 disclosure reads. `GET …/payouts?since=` lists every
`money.transferred` entry that discharged one of the workspace's `seller:{handle}` accounts, with the
ledger's own amount and a line per sale, so it reconciles to the ledger by construction. Both need
`payouts.read` for a credential: sales and money are not the accounts-and-listings reads every scope
implies.

## Operator slots and the scheduled start

A listing chooses its **start rule** (FR-038): `queue` — the default, today's rule byte for byte: a sale
starts after the slots already sold, plus the lead — or `operator_slots`, for profiles whose people can
start new work only in certain windows. The rule is the seller's choice on the listing and is never
read from a kind or a badge (D50 §1).

- **Windows** (`p_auction.operator_slot`) are pushed for the next 14 days by Ever Ops
  (`PUT /v1/seller-workspace/accounts/{id}/availability`, scope `availability.write`) or by a seller in
  the console (`PUT /v1/sellers/{seller}/availability`). A push replaces every window in the horizon
  except what is committed: a booked or held window is kept at what it holds and reported in
  `conflicts` (FR-041).
- **The start** under `operator_slots` is the first instant at or after the queue's earliest start
  inside a window with free capacity (FR-039). It is computed in the auction service BEFORE the pure
  engine runs and handed to it as the queue tail with no lead, so every effect the engine composes —
  the sale event, the end-of-block job, the transfer's due date — is computed from the start the buyer
  is committed to. `time.slot_won` carries `scheduled_start` and `starts_kind` (`operator_slot`,
  `auction_slot` or `queue`, FR-043).
- **Capacity** counts sales that START in a window. `booked` and `held` are counters on the window row,
  moved by one guarded `UPDATE` each (`booked + held < capacity`, with a `CHECK` behind it), so two
  concurrent holders serialise on the row and never share the last unit (SC-005, 100-iteration race
  test). A buy-now checkout holds its window from intent to payment under the bid's idempotency key,
  and the booking prefers that window, so the buyer is sold the start they were shown; an auction round
  holds the window it displays from open to close; a sale converts its hold to a booking; an expired,
  cancelled or refused checkout, a lapsed round and a cancellation before start each give the unit back.
- **What a hold never outlives.** A checkout whose payment lands in a round (one opened in between)
  gives its window back at once — the round holds its own; a booked or refused checkout releases
  whatever is still held under its key, in the same transaction as the state move. A window the
  seller withdraws or shrinks while something is committed in it is kept at what it holds and
  remembers what was pushed (`pushed_capacity`): as each unit comes back it settles toward that, and
  a withdrawn window with nothing left in it is removed — it never becomes sellable again.
- **A round owns its rule.** A round starts in operator windows if it opened holding one, whatever
  the listing says by its close; a rule change applies from the next round, as a pause does.
- **No start, no sale** (FR-042): with no free window in 14 days the buy-now is refused with
  "No start available in the next 14 days", the market carries `slot: null` and `no_start`, no round
  opens after a sale, and the profile stays listed. The buy panel says "Starts:" for an operator-slot
  profile.

## The console

`/dashboard/workspace` (`apps/web/src/routes/dashboard/workspace.tsx`, server half
`src/server/workspace.ts`, pure half `src/dashboard/workspace.ts`) is the people's side of the same API
(FR-048): the workspace picker and "open a workspace"; the accounts list with filters by kind, paused
and payee (`payee=none` finds the accounts whose sales wait for a route); a per-account editor — payout
route, pause, and the operator windows as `start, end, capacity` lines; payees (own onboarding,
seller-of-record offers with their terms, detach); credentials (the raw token shown once, on the page
that minted it, and kept nowhere); people and roles; sales, payouts and the audit log. Every control is
a form that posts to an API route a credential could call too, as the signed-in person, and every
refusal is the API's own sentence. Once enrolled, owner-only forms carry the owner's code in `Ever-Now-Second-Factor`.

The workspace's Gauzy time feed (spec 041) is a section of the same console: `GauzyPanel`
(`src/dashboard/gauzy-panel.tsx`, server half `src/server/gauzy.ts`, pure half `src/dashboard/gauzy.ts`),
shared with `/dashboard/settings` for a seller without a workspace. It shows the connection's state and
why, the last write, the backlog, the records waiting for a person (`needs_mapping`, `parked`,
`blocked_by_existing_time`) with their reasons, and the mapping table; owners and admins connect, map,
retry parked records and disconnect, members read. The refresh token is a write-only password field:
the connect action takes it out of the posted form before anything else runs, so not even the no-JS
`flash` cookie holds it. A deployment without the plugin answers the router's `404`, and the section
says the feed is not enabled, in one sentence.

The mapping forms pick the Gauzy employee from the organisation's list (`GET …/gauzy/employees`,
owners and admins, read through the stored connection, and asked for only when the read says the
viewer may write), with "Or another employee id" beside the picker for anyone the list does not hold
(it stops at 500, and says when it did). They fall back to a typed employee id alone only when the
list cannot be read, with the API's sentence saying why. A mapped worker's row carries "Remove"
(`POST …/gauzy/mappings/remove`, the same authority as mapping, audited in the same transaction):
time already in Gauzy keeps its employee, and the worker's unwritten records wait until it is mapped
again; posting it twice is not an error. The waiting records come fifty to a page; "Previous" and
"Next" are plain links that carry the cursor in the page's own query (`gauzy_after`,
`gauzy_before`), so they work with JavaScript off.
