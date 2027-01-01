# Feature 047: Taking a workspace over — the owner's screen for a workspace that was set up for them

**Status**: **Approved** and built in the same change.
Stacked on specs 045 and 046.

**Source**: spec 045 lets an operator list a provider before its owner has signed in, and leaves the owner three
acts nobody else may do: accept the seller terms, optionally enrol a second factor, attach a payee. The first was one API
call with no screen; the second was two API calls with no screen; the third had a screen that asks for a code the
owner had no way to get. An owner could not finish what the import starts. Rulings this stands on: **D120**
(seller workspaces; owner-only actions protected once enrolled), **D97** (the second factor's
machinery), **D86** (no seller mail to a person who has not accepted).

## What the owner sees

Signed in with the address the workspace was set up under, `/dashboard/workspace` shows one panel: *"{name} is
yours to take over"*, what accepting means, the Terms of Service linked, a box to tick, **Accept and take over**.
After that the console opens on the workspace with **Finish setting up**: the seller terms (done),
a payee, a route for every account, and nothing left paused — in that order, each with a link to where on
the page it is done.

## Requirements

- **FR-001 — The take-over panel.** A pending membership as `owner` is rendered as a take-over: the workspace's
  name, that it was set up by Ever Now staff with its seller accounts, that until the accept the person sees
  nothing of it and receives none of its seller mail, and that accepting makes them its owner and accepts the
  Terms of Service for every seller account it holds, with the version and time recorded. The Terms of Service
  are linked. The box is unticked and required; the page never ticks it.
- **FR-002 — The accept.** The form posts `POST /v1/my/workspaces/{id}/accept` with `accept_seller_terms: true`
  only when the box was ticked; the API refuses an owner's accept without it (spec 045 FR-007) and the page states
  the same refusal in its own words first. On success the console opens on that workspace.
- **FR-003 — An ordinary invitation gets its screen too.** A pending membership as admin or member is rendered
  with the workspace's name, the role and **Accept the invitation**, with no terms: an invited person accepts no
  seller terms.
- **FR-004 — Nothing beside it.** While anything is pending and the person belongs to no workspace, "Open a
  workspace" is not offered: a second workspace of the same name beside the one set up for them is the mistake
  to avoid. With nothing pending the page is unchanged.
- **FR-005 — What is left, in order.** For the owner, and only the owner, while anything is unfinished: the seller
  terms; a payee that can receive; every account that sells routed to a payee; no account
  paused. Each step says what is left in one sentence with its count, and an unfinished one links to where on
  the page it is done. When nothing is left the panel is gone.
- **FR-006 — The overview says whether the person has a second factor.** `GET /v1/seller-workspace` adds
  `caller.second_factor: { available, enrolled, staff }` for a signed-in caller: whether this deployment can verify
  one, whether this person has completed enrolling one, and whether staff rules apply. A yes or a no; nothing about the factor.
- **FR-007 — Optional workspace 2FA.** **Set up a second factor** calls
  `POST /v1/my/second-factor/enrol`; the answer's locally generated QR code, manual key and ten recovery codes are shown on the page that
  answered the form and on no page after, with a link an authenticator on the same device can open. **Confirm**
  takes a live code and a required "I saved the recovery codes" and calls `POST /v1/my/second-factor/confirm`.
  Replacing a live factor asks for its current code first. Where the deployment verifies no second factor the
  panel says so and offers no form. No route is added: both already exist (spec 034 FR-049).
- **FR-008 — Thirty-eight accounts are one form.** **Route all {n}** pays every account that has no payee to a
  chosen payee, and **Resume selling on all {n}** asks the API to resume every paused account. Each is the
  account editor's own write, once per account. Offered to owners and admins, and only when there is something
  to route (and a payee that can be paid to route to) or to resume.
  - **Route all offers only a payee that can receive payouts now**, and the action checks that again on the
    server. With payees attached and none able to receive, the panel says to finish the onboarding first.
    It stops at the first refusal and says how far it got.
  - **Resume all reports what the API answered**, account by account, and does not stop at a refusal:
    "{n} resumed", "{m} stay paused: they have no payee yet", and each other refusal with its account.
- **FR-008a — An account goes on sale only once it can be paid.**
  A sale does not read the payee: the buyer is charged, and the seller's share is
  transferred afterwards to the payee the account is routed to. With no route that transfer waits; to a payee
  that cannot receive it is refused by the rail and parked. So **the API** puts a workspace account on sale only
  when it is routed to a payee that **can receive payouts at that moment**, and refuses otherwise with
  `409 payee_required` (no payee) or `409 payee_cannot_receive` (its onboarding is not finished), nothing
  written, on every way in: a resume (`PATCH …/accounts/{id}` `paused: false`), a reactivation that would
  restore a sale, `paused: false` in a listing write, and a first listing that is not `paused: true`. For a
  session, an admin and a credential alike. An account already on sale is not touched.
  - **It binds in every process.** There is always a lane that can take a sale: the checkout where the API has
    a payment rail, and the direct bid and purchase lanes where it has none or runs the demo rail; the worker
    settles a direct sale on its own rail whatever the API was given. An API with no rail cannot read a route or
    hold a payee, so there no workspace account can be put on sale at all, and the refusal says so. Such an
    API still starts (self-hosting without a rail is allowed) and says this once at start-up, at WARN.
  - **The same rule from the other side**: an account that is on sale cannot be re-routed to a payee that
    cannot receive (`409 payee_cannot_receive`, the route unchanged). A paused account may be routed to any
    payee the workspace holds, which is how an owner prepares one while an onboarding is under way.
  - **A resume and a deactivation in one request** put nothing on sale and are not refused. The request leaves
    two audit rows, `account.resume` and `account.deactivate` with `paused_by_deactivation: true`: the
    seller-level pause was lifted and the deactivation is what pauses the listing, so a later reactivation
    would restore the sale, and is asked the rule then.
  - **"Can receive" is the stored standing**: the copy this deployment keeps, written when the rail's
    `account.updated` notification arrives and when a payout page re-reads a stale copy. It is what the console
    shows the owner. It is not asked of the rail at the moment of the write, which runs with the listing locked.
    A payee that stops receiving later pauses nothing by itself.
  - **The roster import's `--resume` follows the same rule** (spec 045 FR-016): it is the production path,
    and staff must not put on sale what an owner could not. An account with no route, or with a payee that
    cannot receive yet, is skipped with that reason; the run goes on to the others and its summary counts what
    is selling and what is paused.
  - **`staging take-over` resumes on a route alone** (spec 045 FR-020). It runs on test environments only,
    behind the database-name guard, and exists to make a test purchase possible before a test payee has
    finished its onboarding.
  - The page says beforehand which paused accounts a resume will leave paused ("{k} of them have no payee that
    can receive payouts yet"), names the count the button acts on, offers no button while none can be resumed,
    and offers both route forms only payees that can receive. What happens is the API's answer.
- **FR-008b — A list that did not arrive is not an empty workspace.** The accounts are read
  page by page until the API says there are no more. When a page fails, or fewer arrive than the overview
  counts, the page says the accounts could not be read; the two steps about accounts are not done; and both
  bulk actions refuse with that sentence instead of answering "0 routed" or "0 resumed".
- **FR-009 — Members read.** A member is shown no step, no second-factor panel and neither bulk form.
- **FR-010 — An owner who lost the authenticator gets back in with one recovery code.** The
  ten codes shown at enrolment could be spent on the staff route only, so an owner without their phone was
  locked out of payees, credentials, people and ownership for good, on a page that had told them to save the
  codes. `POST /v1/my/second-factor/recover` takes one code, as the signed-in person.
  - **It ends the factor; it does not stand in for it.** "Lost" includes "in somebody else's hands". In one
    transaction: the code is spent; the factor is turned off **and its seed retired**, so no code of the lost
    authenticator can confirm it back into service; **every other session of the account is signed out**,
    because until a new factor is confirmed a session is all there is and any live session could enrol a factor
    of its own; the person is mailed; the workspaces they own are told (below).
  - **Retiring the seed needs no migration.** A code is accepted by one compare-and-set on the row's replay
    step. A recovery sets that step past every step there is, and only a new enrolment, which writes a new
    seed, resets it. The seed column is `NOT NULL` and the function is handed no key to seal a new one with.
  - **Afterwards** a non-staff owner can act without a code, and "Set up a second factor"
    works again with no old code: a new seed and ten new codes.
  - **One code, once.** A code is spent by a single conditional write, so two requests racing on one code spend
    it once. A wrong, used or superseded code answers `403 recovery_code_invalid`.
  - **Nothing to recover is not a recovery.** With no factor enrolled (already off, or never confirmed) the
    request answers `409 second_factor_not_enrolled` and the code is not spent. So after a recovery the other
    codes of that set cannot be spent either; they are superseded by the next enrolment.
  - **The same lockout as a wrong authenticator code**, on the same counter, checked before the code is looked
    at: five wrong attempts of either kind lock both for fifteen minutes (`429`), and a valid recovery code is
    refused, unspent, while the lock stands. There is one budget, not two.
  - **The person is told.** One plain mail to the account's address, written to the mail outbox in the
    recovery's own transaction: the second factor was turned off with a recovery code, when, that the other
    sessions were signed out, and what to do if it was not them. No code is in it.
  - **The workspaces are told.** A row on the audit log of every workspace the person owns for each change to
    their factor: `second_factor.enrol` (with whether it replaced a live one), `second_factor.confirm` and
    `second_factor.recover` (with how many sessions were signed out), written with the change or not at all.
    A person who owns no workspace gets no row: this database has no account-level log. For them the record
    of a reset is the mail.
  - **A row only when something changed, and a limit on beginning.** While no factor is enrolled, beginning an
    enrolment asks for no code, and these rows count toward the workspace's 600 writes a minute. A row per
    call would let one session's loop refuse every write of every workspace that person owns and bury their
    logs. So: `second_factor.enrol` is written when a person begins setting a factor up (none before, or one a
    recovery turned off) and when they begin to replace a live one, and **not** when they begin again over an
    enrolment that was never confirmed, which swaps one unconfirmed seed for another and changes nothing a
    workspace depends on. And one account may begin **five enrolments a minute** on the public site, counted
    from the recovery-code sets the enrolments mint (exact across replicas, no new store). The sixth answers
    `429 enrol_rate_limited` with `Retry-After` and writes nothing: the seed begun before it stands.
  - **The screen says how many codes are left** beside the form that spends one
    (`caller.second_factor.recovery_codes_left`): the unspent codes of the current set while the factor is on,
    and none while it is off. A count; no code and no hash of one leaves the table.
  - **A person who holds a staff capability is refused here**, as on enrolment: their factor is the admin
    site's, where a grant depends on it. The check reads the grant rows themselves, so a grant this build
    cannot name still counts.
  - **The staff route runs the same function** and is exactly as strict: the retired seed, the other sessions
    signed out, the mail, and the refusal when no factor is enrolled all apply to `POST /v1/staff/2fa/recover`.
  - No new table and no migration.
- **FR-011 — A replacement takes effect when it is confirmed.** Beginning to replace a live factor stores the
  new seed and its ten codes beside it (`account_totp.pending_*`). Until a code of the new authenticator
  confirms them, the factor, its recovery codes and the sessions that presented it stay in force, on the
  public site and on the admin site alike. The confirmation swaps the new one in, ends the old codes and
  de-authenticates every session in one transaction; its audit row says `replaced`. A replacement nobody
  confirms costs nothing, beginning another drops it, and so does a recovery: whoever holds the lost
  authenticator may be the one who began it.

## Open points and the defaults taken

| # | Point | Default |
|---|---|---|
| OP-047-1 | How do owners add an authenticator? | Scan a QR generated locally from the provisioning URI, enter the key manually, or follow the same-device link. |
| OP-047-2 | The seed and the recovery codes travel in the action's result, as a freshly minted credential's token does. | Same path as the credential (spec 034): shown once on the page that answered the form. With JavaScript off, the framework carries an action's result to that page in a short-lived cookie; the credential already does. |
| OP-047-3 | "Resume selling on all" also resumes an account its workspace paused on purpose. | Yes, when the API takes the resume (FR-008a); the button says its count. An account to keep paused is paused again from its editor. |
| OP-047-4 | The owner is not sent a mail saying a workspace is waiting. | Not built. The operator tells the owner; the page is where they land. |

## Design

The console's own panels, notes and forms (`routes/dashboard/dashboard.css`), with two additions: a numbered list
for the steps, a finished step muted, and the recovery codes in two columns of the mono face. No new colour,
radius, shadow, icon or motion. Audited by hand against the `unslop` skill's nine passes, as in spec 046.

## Proof

- `apps/web/src/dashboard/workspace.test.ts`: which invitation is a take-over; the steps for an owner, each done
  by its own fact, the singular, a deployment with no second factor, nobody's but the owner's, and never "done"
  from accounts that could not be read; what a resume can put on sale with and without a rail; the payees that
  can be paid; the setup key.
- `apps/web/src/workspace-takeover.ssr.test.tsx`: the real route with the network faked, answering as the API
  does — the take-over panel, the ordinary invitation (which does not hide "Open a workspace"), the bodies the
  accept sends and its tick-box refusal, the steps, the second-factor panel in each state with the key and codes
  on the answering page only, what it says about replacing and after a failed confirm, the two bulk forms with
  their controls, and the two bulk actions themselves: what each sends, that a refusal does not stop the resume,
  what is reported, paging, and a list that fails or falls short.
- `crates/api/tests/seller_workspace.rs` (Postgres, the demo rail): an unrouted account refused on a first
  listing, a resume by a credential and by the owner's session, and `paused: false` in a listing write, each
  writing nothing; routed to a payee that cannot receive yet, refused under its own code; all of them taken
  once the payee can receive; an unrouted account already on sale left alone, and its reactivation refused
  until routed; and, lane by lane (the checkout, the direct bid, the direct purchase), in a process with the
  demo rail and in one with no rail, no sale taken for an account that could not be put on sale, with the
  control that a routed account's sale is taken. `roster_import.rs`: `--resume` skips every account whose
  payee cannot receive yet, with the reason and the count, and resumes them once it can.
  `roster_import.rs` and `seller_workspace.rs`: `caller.second_factor` for an owner who has enrolled none and
  for one who has; an owner's accept refused without the terms.
- `apps/web/src/dashboard/factor-panel.ssr.test.tsx`: with both of the panel's forms answered, the key, the
  codes and the confirm form are off the screen once the confirmation succeeds, and stay while it was refused.
- `apps/web/e2e/workspace-takeover.spec.ts`: the operator's paused import, the API's refusal, the panel, the
  accept, the console and its steps, and then nothing going on sale: no bulk button, the sentence about what
  the listings wait for, the single "Resume selling" refused in the API's words, the listings still paused and
  the provider's page without Hire. `workspace-console.spec.ts`: a first listing on sale refused, the same one
  paused taken, and the console's "Resume selling" showing the refusal. `provider-page.spec.ts`: the owner's
  resume refused, and "Hire" for a seller that is on sale, which that spec can only reach with a fixture (an
  account that was on sale before the rule): the stack's API has no payment rail and no second-factor key, so
  no payee can exist in it, and the demo rail finishes an onboarding only from inside its own process.

- FR-010: `crates/api/tests/seller_workspace.rs` (Postgres) — a spent code turns the factor off, is mailed
  once with no code in it, is audited on each of the owner's workspaces and on no other, and is not echoed; a
  second code on a factor that is off is refused and not spent; setting up again is audited and retires the old
  set. The attack: after a recovery, another session of the account is signed out and cannot enrol, and a code
  that is correct for the lost authenticator neither confirms the old factor nor passes an owner-only action.
  Wrong codes lock the authenticator's own check, and a valid code is refused and left unspent while the lock
  stands. Two requests racing on one code spend it once, audit once and mail once. A workspace credential, a
  staff capability holder and a deployment with no key are refused. `crates/auth/tests/staff_2fa.rs`: the same
  at the function the staff route shares. `crates/api/tests/staff_gate.rs`: the staff route itself, over HTTP
  (the holder's other admin session signed out, the lost authenticator's code refused at confirm, a second code
  refused unspent, one mail). The panel's form, its count and what it says afterwards are held by
  `apps/web/src/workspace-takeover.ssr.test.tsx`.
- FR-011: `crates/auth/tests/staff_2fa.rs` (Postgres): a replacement nobody confirms leaves the old
  authenticator and its codes working, a confirmed one ends them, and a recovery drops one begun before it.
  `crates/api/tests/staff_gate.rs` and `seller_workspace.rs` hold the same through the routes.

## Not built here

- **An account-level log.** A person who owns no workspace has no log their factor's changes are written to;
  the mail is their record of a reset, and an enrolment or a confirmation leaves none.
