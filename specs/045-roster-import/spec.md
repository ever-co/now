# Feature 045: The roster import — an operator lists a provider's sellers from a file

**Status**: **Approved** and built in the same change. It adds
an operator command; it changes no rule a seller, a buyer or a workspace credential already lives under. One
state is new and is named in OP-045-1: a workspace that exists before its owner has accepted the seller terms.

**Source**: listing an agency's sellers on Ever Now from one file. Rulings this stands on: **D120**
(seller workspaces, workspace-owned accounts with no e-mail and no login), **D116** (teams), **D117** and **D127**
(the Operated mark and its Ever Ops link), **D122** (fixed-price listings with prepaid hour blocks), **D85** (every submission is screened before it is public).

## Why a file

A provider fills its workspace through `/v1/seller-workspace` with a workspace credential, and minting one takes
the owner's session and second factor (spec 034 FR-012, FR-049). That is right for an integration and it means a
provider whose owner is not at the keyboard cannot be listed at all, however many sellers its own site already
links at `now.ever.co/@<handle>`.

`ever-now-admin import-roster --file <roster.json> --owner-email <email> [--dry-run]` is the operator's door: it
reads one file and writes the workspace, its seller accounts, their cards, listings and pictures as staff. It is
not a second way to mint authority: it mints no credential, signs nobody in, and leaves every owner-only act to
the owner.

## What the command does

1. **Refuses a roster that breaks a rule** before the database is asked anything, naming every problem at once.
2. **Finds the owner** by e-mail, or creates the account a first magic link would create: an address, nothing else.
3. **Finds the owner's workspace** of the roster's name, or provisions it.
4. **For every seller**, in four steps: the account and its handle; the card; the listing; the picture.
5. **Prints** one line per seller with what each step did, the state of the seller terms, and a summary.

Exit code 0: every seller is as the roster says. 1: at least one seller has a skipped or failed step. 2: nothing
was done.

## Requirements

- **FR-001 — The file.** JSON, version 1, described by `deploy/rosters/roster.schema.json`: the roster's name, the
  workspace's name, an optional `ops` block and the sellers. A seller states its handle, kind, display name,
  tagline, bio, skills, experience summary, model line, whether it is operated and automated, its concurrency,
  links, a team's members, its listing (currency, hourly rate, prepaid block hours, billing mode) and a picture
  URL. The roster may list `link_groups` (FR-017). An unknown field is refused by name.
- **FR-002 — The rules are the product's.** A handle is judged by the claim's own rule and the confusable fold; a
  card, its links, the operated facts and a team's members by the validators the card save calls; a price by the
  fixed-price validator, the minimum sale included. Two rows of one roster may not share a handle or fold to the
  same confusable skeleton. The import restates no limit.
- **FR-003 — Idempotent by comparing first.** Each step reads what is stored and compares it with the roster. Equal
  means nothing is called: no screening, no version, no write time, no audit row, no event. A second run of an
  unchanged roster therefore changes nothing; a changed line is one write, and the output names the fields.
- **FR-004 — `--dry-run`** is the same comparison with the writes left out. It writes nothing, the owner's account
  included, and what it prints is what the run then does. Pictures are still fetched, so a picture the run would
  refuse is refused in the dry run.
- **FR-005 — The writes are the routes' own.** A card is saved by the function behind `PUT /v1/my/profile` and
  `PUT /v1/seller-workspace/accounts/{id}/profile`; a listing by the function behind the two listing routes, with
  `listing.updated`; an account is created in the order `POST /v1/seller-workspace/accounts` creates one, under
  its lock. Write-once kind, the screen (D85), the minimum sale and the 1,000-account limit hold as they do there.
- **FR-006 — Screening.** The handle and every line of a card are screened as on the routes. A held handle creates
  no account; a held field keeps the card's previous value; both are reported.
  With no moderation screen in the process, a run that would write is refused whole; a dry run is allowed. The
  loopback development door (`EVER_NOW_MODERATION_ALLOW_ALL=1`) is honoured only for a database on loopback.
  **A held line is one question to staff.** A re-run that
  states the same bytes MUST NOT file them again: no new submission, no superseded copy, no version and no audit
  row. The report says `held, unchanged` for a line that was already waiting and `REJECTED by staff` for one a
  person refused, read from the review queue by the bytes themselves; a rejected line is never asked about again,
  and a rejected handle reads as rejected, not as held. What "already waiting" means depends on why
  (`moderation::decide_once`, shared with the workspace API's profile `PUT`):
  - a hold a MODEL made (`fail`, `unsure`) is answered by its review, and the model is not asked again;
  - a hold made because the screen COULD NOT ANSWER (`unavailable`) was never judged, so the screen is asked
    again, which is how it gets judged once the screen is back. While it still cannot answer, the open review
    stands and nothing is filed: under an outage a re-run is a no-op too.
  A replayed decision is not a change (`ScreenLog::filed`), and a held link label, which the card stores as the
  label it had, is not a change to make. An open review is replayed only for the ROW it is about
  (`decide_once_for_row`): a held link whose kind or URL changes is a new row and gets a review of its own,
  rather than being answered from the old row's review and left with none once that row is gone.
- **FR-007 — The owner and the workspace.** **The workspace is found by its sellers first:**
  a workspace that already owns roster handles is looked at before anything is provisioned, so a run that names
  another address, or comes after a rename or an ownership transfer, does not provision a second, empty workspace
  and skip every row. **It is adopted only when it is this roster's:** the address
  given is its owner's, or the accounts it shares with the roster carry this roster's creation key
  (`roster:<name>:<handle>`, written when the import creates an account). One colliding handle does not adopt
  another provider's workspace: such a run is refused whole, the workspace named, rather than writing the
  rest of the roster into it under that provider's terms and payee. An adopted workspace under another owner is
  said so, and no account is created for the address that was not used. Handles spread over two workspaces are
  refused whole, each workspace named. Only when no roster handle is owned is the workspace looked up by the owner's address and the
  roster's name, and provisioned when there is none. The owner is printed masked (`m***@example.com`) with the
  account id, on the dry run and the run; a suspended owner is refused. The owner's account and the workspace are
  provisioned in ONE transaction, and every refusal that concerns the run as a whole is decided before it, so
  "refused, nothing written" is true of each.
  The owner's account is found by its normalised address or created
  with no password, like every account. A provisioned workspace records **no acceptance of the seller terms** and
  the owner's membership is **pending**: they read nothing, change nothing and receive no seller mail until they
  accept, signed in with their own mailbox. `POST /v1/my/workspaces/{id}/accept` is that accept; for the owner of
  a workspace with no acceptance on record it requires `accept_seller_terms: true`, records the version and the
  time, and is refused whole without it. A workspace the owner opened themselves under the same name is used as
  it stands. `workspace.seller_terms_accepted` reports the state wherever a workspace is read.
- **FR-008 — What the import never does.** It accepts no terms, attaches no payee, mints no credential, changes no
  membership beyond the owner's pending row, retires no handle, moves no money, and applies no migration. It
  pauses or resumes a listing only when the run is asked to (FR-016).
- **FR-009 — One seller, four short transactions.** The screen is a model call and never runs inside a
  transaction, so a seller is not one transaction. Each step is atomic and compared before it is written; a run
  that stops part-way leaves a state the next run completes. One import of a roster runs at a time per database.
- **FR-010 — A row is skipped, never worked around.** A handle held outside the workspace, a retired name, a name
  too close to a taken one, a kind that differs from the account's, a suspended account: the row is skipped with
  its reason and its neighbours are written. A team does not name a skipped row's handle: that member is listed by
  name only, so the team page links nobody else's profile.
- **FR-011 — Managed fields.** The roster is the source of truth for the fields it states: kind, display name,
  tagline, bio, concurrency, links, skills, experience summary, model line, the automated fact, a team's members,
  and the listing's price, blocks, billing mode, lead and escrow. A line removed from the roster is cleared from
  the card. The intake line, the access record, autonomy, the track record, the badge switch-offs and the pause
  are left as stored. Without a `picture` URL the stored picture is left alone.
- **FR-012 — The Operated mark is per environment.** The roster's optional `ops` block names the Ever Ops instance
  and the provider's id there. With it, every seller the roster marks `operated` gets the mark and its private
  link, and every other seller is cleared of them. Without it, neither is written and neither is touched, so a
  committed roster carries no environment's instance and a later run adds the mark.
- **FR-013 — Pictures.** Fetched at import time over `https` from a host on a list (default `ever.tech` and
  `website-cms.ever.tech`; `--avatar-host` replaces it), with no redirect followed, and stored through the avatar
  path's own function under the avatar policy (PNG, JPEG or WebP, at most 512 KB). Bytes equal to the stored ones
  are not stored again. A refused picture fails that step only.
  **Safe to repeat.** The audited write records the SHA-256 of the bytes, and "unchanged" is
  equal bytes AND that digest on record: a write whose object arrived and whose transaction did not is finished
  by the next run (`picture record`), which is what moves the card's version, the picture's cache key. Another
  encoding of the same picture (a resizer's output differs between days) is not a new picture and is not stored;
  the roster names the original file wherever it fits the cap, and a resizer only where it does not.
- **FR-014 — The audit trail.** Every write is on the workspace's audit log as `staff` / `cli:import-roster`, in the
  write's own transaction: `workspace.provision`, `account.create`, `profile.write`, `listing.write`,
  `avatar.write`, and `moderation.approve` (FR-018). Provisioning and account creation carry the roster's name
  and the file's SHA-256.
- **FR-015 — The example roster** is `deploy/rosters/example.json`: a made-up agency, Northwind Studio, with 3
  people, 3 agents and 2 teams, each at an hourly rate with 10, 20 and 40-hour blocks at no discount, linked to
  the agency and to its own page on the agency's site. A real provider's roster carries only what the provider
  shows in public; it is kept with that provider's deployment, not in this repository.

- **FR-017 — No link to a page that is not there.** A link may name a `group`, and a grouped link is written only
  when the roster's `link_groups` lists its group; a link with no group is always written. The example roster
  carries each seller's profile link in the group `northwind-profiles` and lists no group, as a roster does for
  pages that do not exist yet: the first import publishes two links per seller. Listing the group in the file
  publishes the link on every card at the next run; the file, not a flag, says what is published, so no later
  run takes it away by omission.
- **FR-016 — Paused until the owner has accepted the seller terms.** While
  the workspace's seller terms are not accepted (`workspace.tos_accepted_at` is null), EVERY listing the roster
  names is written paused, whatever the run was asked: the seller is public with its card and its price and
  takes no sale. It is a rule and not a flag, because a flag fails open: a seller first listed by a later plain
  run (after staff approve a held handle, say) would be on sale with no terms accepted, nobody told about a sale
  (FR-007) and no payee. `--resume` is refused whole before the acceptance, with nothing written. The report
  prints `paused` or `selling` for each seller, read back from the listing. Once the owner has accepted,
  `--paused` pauses every listing the roster names and a run with neither flag leaves a pause as it stands.
  **A listing the import CREATES is always created paused**, accepted terms or not:
  a plain run must not put one new seller on sale beside paused siblings with nothing having checked for a
  payee. **Selling starts only by `--resume`**, which needs the terms accepted and, per account, a payee the
  account is routed to **that can receive payouts** (with spec 047 FR-008a: staff must not
  put on sale what an owner could not): an account with no route, or routed to a payee whose onboarding is not
  finished, is skipped with that reason, as a deactivated account is skipped with the workspace route's own
  refusal (`account_deactivated`). It is asked only of a listing that is not already on sale: one that is has
  nothing to resume and is left as it stands. One account's skip does not stop the run, and the summary counts
  what is selling and what is paused. The route and the payee's stored standing are read from the payment rail the
  process composed, so `--resume` is refused in a process that composed none.
- **FR-018 — Staff approval.** `--staff-approve --approved-by "<who and why>"`, both or neither.
  With it the run decides, as staff, the open reviews about the roster's own lines that the screen HOLDS
  (`unsure`) or CANNOT ANSWER for (`unavailable`): a handle, a card's text, a link and its label, a team member.
  Why: a provider's roster imported by staff is a staff act on content staff have read, and the screen's outage
  must not make listing impossible (D85 holds every submission when the model gateway does not answer, which is
  right for what a stranger submits and leaves a staff import with no way forward but thirty-eight clicks). The
  staff console stays the place for user content; the flag is for staff-vetted rosters only.
  - Each decision is the console's own (`POST /v1/staff/moderation`): the held version is taken under its lock,
    published through the feature that owns it and stamped approved, in one transaction, so the next attempt at
    the same bytes is answered by the same replay. The import is the review's `decided_by`, the note is its
    reason, and the audit row is on the workspace's log (`moderation.approve`, with the console row's detail keys
    and never the content). `staff_audit` cannot hold it: its actor is an account, and a command line has none.
    A console approval publishes no event, and neither does this.
  - **Whose reviews.** Only a name nobody holds yet, or an account of THIS workspace
    that staff have not suspended. A handle held outside the workspace, or a suspended account, is a row the run
    has just refused to write, and its open reviews are that other account's content even when their bytes are
    the roster's: nothing is approved, published or audited for it. A review of a NAME is the run's only when
    this workspace's import filed it (the claim names the workspace); a held claim of the same name by somebody
    else is left open and reported, and the name is not taken through it.
  - **Which reviews: an allow-list (amended).** `unavailable`, and `unsure` that names NO category. Nothing else:
    not `fail`, not an `unsure` that names a category, and not a line the screen ever answered `fail` for on that
    subject, whatever superseded it since. A line held for an outage is asked about again by the run before the
    staff pass, so with a live screen the flag approves nothing the screen has something to say about. A line a
    person rejected is never approved. An open review about other words than the roster's is left alone. Each
    of these is reported.
  - **The audit row (amended)** carries the roster's name and the SHA-256 of the file the run was given, beside
    the note: "approved by" means approved as written there. The note is read by the workspace's owner and
    admins on its audit log, so a note that contains `@` is refused: a name and a reason, not an address.
  - A staff pass that fails part way keeps what it approved in the report and marks the seller failed.
  - A review an earlier run left open is DECIDED, not filed again. What an approval unblocks (an approved name is
    an account to create, whose card the screen may hold in turn) is finished in the same run.
  - A dry run decides nothing and does not ask the screen: it prints the reviews that are open now as
    `would be approved by staff` and says that what the screen holds during the run is approved then. The report
    prints `approved by staff` per line and counts them. Without the flag nothing changes: the screen runs,
    fail-closed.
- **FR-019 — The exit status says whether the roster is listed.** 0 only when no step was
  skipped or failed, no line waits for staff and none was rejected; 1 otherwise; 2 when the run was refused and
  nothing was written. An `ops.refs` key that is not a handle of the roster is a rule the roster breaks.
- **FR-020 — On a test environment, staff take the workspace over.** FR-016 leaves a
  provisioned workspace paused until its owner has accepted the terms, and `--resume` wants each account routed
  to a payee. Dev and stage have no owner, so nothing there could be bought. `ever-now-admin staging take-over
  --confirm-database <name> --workspace <id or handle>` does the owner's take-over as staff, **on a
  non-production database only**: it records the owner's membership and the seller terms as accepted, onboards
  the workspace's own payee for the owner's account on the rail the process composed (the console route's own
  call and idempotency key) and grants it to the workspace, routes every seller account to it, and resumes every
  paused listing of an account that is neither deactivated nor suspended (`--no-resume` stops before that). It
  enrols no second factor.
  - **Production is refused** before anything is read or written, by the guard `seed-demo` uses (one function,
    the same sentences): the database named with `--confirm-database` must be the connection's own, and a name
    that reads as production is refused also when confirmed correctly. A process that holds a live payment key
    is refused too, the variable named and its value never. FR-008 stands on production: there the acceptance
    and the payee are the owner's own acts.
  - **Nothing is invented about the payee.** On Stripe in test mode it is a test connected account; the command
    asks the rail whether it can receive, says so, and prints the rail's onboarding link while it cannot. A
    sale books either way (the charge is the platform's); the seller's share is transferred only to a payee
    that can receive.
  - **One rail call, then one transaction** for everything the command writes itself, so a take-over that fails
    leaves the workspace as it was. A second run writes nothing. `--dry-run` writes nothing and creates
    nothing at the rail; it reads the rail and states, in one line, whether its key is a test key the rail
    accepts and whether it can onboard a payee: `yes` on evidence (a connected account exists); `NO` on a
    refusal, and by name when the Stripe account has not signed up for Connect (Stripe refuses a read of an
    account that is nobody's with `platform_account_required`, the refusal the first onboarding would get,
    and its own sentence is printed); `NOT PROVEN` when the account passes that check and has no connected
    account yet, and also whenever a read got no answer (a timeout, a failed connection, a 429, a 5xx, or any
    code that is not about Connect): no answer is never reported as `NO` or as a pass. A rail that refuses the
    onboarding itself refuses the run (exit 2) with its own message, and nothing is written to the database;
    when the rail had already created the payee's account before it refused, the message names that account,
    because no row does. An answer from the rail that could not be read is a failure (exit 1), not a refusal:
    whether the call took effect is not known. No printed message carries a key, masked or whole.
  - **Audited as staff.** Each write is on the workspace's audit log with the route's own action
    (`member.accept`, `payee.onboard`, `account.payee`, `account.resume`) and `staff` / `cli:staging take-over`
    as its actor; the acceptance and the payee rows carry `on_behalf_of` (the owner's account id) and
    `environment` (the database). No row says the owner did it.
  - Exit 0 when done or described; 2 when refused with nothing written to the database; 1 when the database
    or the rail failed, or the rail's answer could not be read.

## Open points and the defaults taken

| # | Point | Default |
|---|---|---|
| OP-045-1 | A provisioned workspace's sellers are public and can be bought before the owner accepts the seller terms. | **Ruled: no.** Public, yes; bought, no. Every listing is paused until the owner has accepted (FR-016). The default first taken here (yes, unless `--paused`) failed open and is withdrawn. |
| OP-045-2 | What the listing event and the listing's `source` say about an import. | `console`: the vocabulary is closed, and an operator's write is the console's kind. The audit row says `staff`. |
| OP-045-3 | A roster-managed field edited in the console is overwritten by the next run. | Yes. The file is the source of truth for what it states (FR-011). |

## Out of scope

A staff route or admin screen for the same import; a public page for the provider itself (spec 046); the Operated
mark's activation check against the Ever Ops instance; per-member rates and "Billed per member".

## Proof

- `crates/api/tests/staging.rs` (Postgres, the fake rail) for FR-020: an imported roster is paused, cannot be
  bought and is refused `--resume`; after the take-over the acceptance, the payee, the routes, the resumed
  listings and their `listing.updated` events are there, every audit row is staff's, a buyer is no longer
  refused for the pause, and `--resume` finds nothing left to do; a dry run and a second run as a diff of
  everything the command can write; the payee's standing before and after the rail's onboarding is finished;
  production, the wrong database and a live key refused with that diff unchanged, and the control; a workspace
  that is not there, a suspended one, a process with no rail and a bad country; a deactivated account and
  `--no-resume`. `crates/cli/tests/staging.rs`: the binary's exit codes and what it prints where.
- `crates/api/src/roster.rs` unit tests: the example roster breaks no rule, counts 3 / 3 / 2 and carries its
  rates; a broken roster is told every problem at once; an unknown field is refused by
  name; the picture host rule.
- `crates/api/tests/roster_import.rs` (Postgres): a first run and the public projection of a person, an agent and
  a team, with their markets; a second run as a row diff, with a changed line as its control; the dry run as the
  same diff; the owner's accept, refused without the terms; a handle held elsewhere; the `ops` block; a grouped
  link before, with and after its group is listed; a bad
  picture, a held handle and a missing screen; a roster refused whole.
  Also: a plain run on a workspace without accepted terms lists paused, a
  purchase is refused, `--resume` is refused, a later plain run and a re-run stay paused, and the owner's accept
  is the control; a deactivated account under `--resume`; a held and then rejected line across re-runs as a row
  diff; a waiting and a rejected handle; a second owner, a rename and two workspaces; a suspended owner; the
  concurrent-run lock; a re-encoded picture and a half-finished picture write; staff approval with a screen that
  cannot answer (listed, the open reviews decided and not copied, the audit rows and the note, a second run a
  no-op), with a screen that rejects, after a person's rejection, beside a review about other words, and
  without its note.
  Staff approval beside a stranger's account and a suspended one; a roster that
  shares one handle with another provider's workspace, refused, with the owner's own run as the control; the
  allow-list (an `unsure` that names a category, an outage hold re-asked by a screen that says no and by one
  that says yes, a `fail` superseded during an outage, somebody else's claim of the same name); a re-run under
  an outage as a row diff for names, a bio and a link label; the audit row's roster keys and a note with an
  address; a listing created paused after the acceptance, `--resume` with no payee and with no rail; the
  checkout-intent lane on a paused listing.
- `crates/api/tests/seller_workspace.rs`: a held link whose kind changes keeps a review of its own.
- `crates/integration-tests/tests/fixed_price_checkout.rs`: a listing paused after a checkout was prepared is
  not sold through the hosted page (the booking refuses it), and prepares no new checkout.
- `crates/cli/src/import_roster.rs` unit tests: the loopback rule of the moderation door; the digest.
- `tests/rosters/roster-schema.test.mjs`: every committed roster against the schema with negative controls,
  and that a grouped link is written only once its group is listed.
