# Importing a provider's roster

**`ever-now-admin import-roster`** — how an operator lists a provider's sellers from a file, what the command
writes and never writes, and what is left for the provider's owner. Spec:
[`specs/045-roster-import/spec.md`](../../specs/045-roster-import/spec.md).

## Why it exists

A provider fills its seller workspace through `/v1/seller-workspace` with a workspace credential, and minting one
takes the owner's session and a code if enrolled. The import is the operator's way to list a provider before its owner
has signed in: one file in, the workspace and its sellers out, written as staff through the
same functions the routes call.

## Running it

Run it in the API pod of the environment. The pod has the database URL, the moderation key and the object
store's settings, so the screen that judges a card and the bucket that takes a picture are the API's own. The
roster reaches the pod on standard input.

```bash
# 1. What would change. Writes nothing.
kubectl exec -i -n <namespace> deploy/ever-now-api -- \
  ever-now-admin import-roster --file - --owner-email <owner-email> --paused --dry-run \
  < deploy/rosters/example.json

# 2. The run.
kubectl exec -i -n <namespace> deploy/ever-now-api -- \
  ever-now-admin import-roster --file - --owner-email <owner-email> --paused \
  < deploy/rosters/example.json
```

`deploy/rosters/example.json` is a made-up provider, Northwind Studio, with three sellers and two teams; a
real roster has the same shape (`deploy/rosters/roster.schema.json`).

Carry `--paused` until the provider's owner has accepted the seller terms. The import pauses every listing by rule
until then (next section); with the flag on the command, a run made after the owner accepts does not put listings
on sale by leaving the pause "as it stands".

The image must carry the command and its migration (`20261208120000_workspace_staff_provisioned`), which the API applies at
boot; the command itself applies no migration.

**Do not roll the API image back below that migration after an import.** A workspace the import provisioned has no
seller-terms acceptance on record, which the migration made possible (two columns became nullable). A binary from
before it reads those columns as required and cannot read the workspace's row: every route that touches the
workspace fails for it.

Exit code 0: the roster is fully listed. 1: a seller has a skipped or failed step, a line waiting for staff or a
line staff rejected; each is printed with its reason. 2: the run was refused, nothing was written, and the first
line says why.

## Paused until the owner has accepted the seller terms

A listing takes a sale the moment it exists and is not paused. A workspace whose owner has not accepted the
seller terms has nobody who agreed to sell, nobody who is told about a sale (seller mail goes to a workspace's
owner and admins, and a pending owner is not one yet) and no payee. So **while the terms are not accepted, every
listing the roster names is paused, whatever flags the run carries**: the profile shows the card and the price,
and a purchase is answered "the seller is not selling right now". The header says so, and every seller's line
ends its listing step with `[paused]` or `[selling]`, read back from the listing.

- A plain run, a re-run, a run after staff approve a held handle: all paused.
- `--resume` before the acceptance is refused whole, and writes nothing.
- A listing somebody un-paused by another road is paused again by the next run.

After a run, check what the database says:

```sql
SELECT l.seller, l.paused
  FROM p_auction.listing l
  JOIN account a ON a.handle = l.seller
 WHERE a.workspace_id = '<workspace id>'
 ORDER BY l.seller;
-- before the owner has accepted: every row is paused = true
```

Once the owner has accepted (the header then reads `seller terms: accepted by the owner`), `--paused` pauses
every listing the roster names and a run with neither flag leaves each as it stands.

**A listing the import creates is always created paused**, accepted terms or not. Selling starts by an explicit
`--resume` and nothing else, and `--resume` puts a listing on sale only where the money has somewhere to go:

- the seller terms are accepted (else the run is refused whole);
- the account is routed to a payee that can receive payouts (else that account is skipped: `this account's payee cannot receive payouts yet …`, or with no route at all: `no payee is routed for this account`);
- the account is not deactivated (else it is skipped: it is reactivated first).

The route is read from the payment rail, so `--resume` runs where the API runs; a process with no rail composed
refuses it.

On a test environment nobody can accept as the owner, so under this rule nothing would sell there. A staff
command for test environments does the owner's take-over instead (terms, payee, routes, resume) and refuses a
production database: `ever-now-admin staging take-over`, in [staging-commands.md](staging-commands.md). On
a live deployment the take-over is the owner's.

## Staff approval, when the screen cannot answer

Every handle and every line of a card goes through the pre-publication screen (D85), and the screen fails
closed: when the model gateway does not answer, every submission is held for a person. For what a stranger
submits that is right. For a roster staff have read it leaves the import with no way forward but one decision per
line in the console.

```bash
kubectl exec -i -n <namespace> deploy/ever-now-api -- \
  ever-now-admin import-roster --file - --owner-email <owner-email> \
  --staff-approve --approved-by "<your name>: Northwind Studio roster, read <date>" \
  < deploy/rosters/example.json
```

`--staff-approve` and `--approved-by` go together; either alone is refused. With them the run decides, as staff,
the open reviews about **the roster's own lines** that the screen holds (`unsure`) or cannot answer for
(`unavailable`):

- Each decision is the console's own: the held version is published through the feature that owns it and stamped
  approved. The import is on record as the reviewer, `--approved-by` is the decision's reason, and the workspace's
  audit log gets a `moderation.approve` row per decision (the note, never the content).
- A review an earlier run left open is decided, not filed again. What an approval unblocks is finished in the
  same run: an approved name becomes an account, whose card the screen may hold in turn, which the run approves
  too.
- It approves exactly two kinds of hold: the screen **could not answer** (`unavailable`), or it **would not
  say and named no category** (`unsure`). When the screen answers, the run asks it again about every line held
  for an outage before it approves anything, so the flag stays out of the way of a screen that works.
- It never approves a line the **screen judged** (`REJECTED by the screen, not approved`): a `fail`, an `unsure`
  that names a category, or a line the screen ever answered `fail` for. A person overturns that in the console
  with the content in front of them.
- It never approves a line a **person rejected** (`REJECTED by staff`).
- It decides nothing for a seller the run refused to write: a handle held outside the workspace, or an account
  staff suspended. And it leaves what is not its own (`held, not this run's to decide`): an open review whose
  words are not the roster's, and a claim of the same name that somebody else filed.
- `--approved-by` names a person and a reason. It is stored on the workspace's audit log, which the provider's
  owner and admins read, so a note that contains `@` is refused. Each audit row also carries the roster's name
  and the SHA-256 of the file the run was given.
- `--dry-run` decides nothing and does not ask the screen: it lists the reviews that are open now as
  `would be approved by staff`.

Use it for a roster staff have read line by line, and for nothing else. Without the flag nothing changes: the
screen runs and holds.

## What it prints

One line per seller with its four steps, after the owner, the workspace and the state of the seller terms:

```text
roster `northwind-studio`: 5 sellers
database `ever_now_dev`, platform entity `<platform entity>`
owner      created o***@example.com [01M99WEK3829HNBPEPGCY1VBK4]
workspace  created [01M99WEK3829HNBPEPGCY1VBK5]
  seller terms: NOT accepted. The owner accepts them when they take the workspace over (…)
  listings: PAUSED, every one, until the owner has accepted the seller terms. A rule of the import, not a flag: a listing nobody agreed to sell takes no sale
  owner: has not taken the workspace over, so they read nothing, change nothing and get no seller mail yet
  payee: not something an import attaches. Where sales are charged, an account stays off sale until its owner routes it to a payee
mara-l           human  account created | card created | listing created [paused] | picture created
…
stack-smiths     team   account created | card created | listing created [paused] | picture not in the roster
summary: 5 sellers; 5 with a change, 0 unchanged, 0 with a skipped or failed step; 0 selling, 5 paused; 0 line(s) approved by staff; 0 field(s) held for review on this run, 0 more still waiting for staff, 0 rejected by staff
```

The owner is named by a masked address and the account id, never by the address. A second run of the same file
prints `unchanged` for every step and writes nothing. A changed line prints the fields it changed:
`card updated (tagline)`, `listing updated (price)`.

A `note:` line under the workspace says how it was found when that is not the obvious way. A workspace that
already owns sellers of the roster is used when it is the roster's: the address given is its owner's, or those
accounts were created by this roster. So a run that names another address, or comes after a rename or an
ownership transfer, works on the same workspace, says so, and creates no account for the address it did not use.
A roster that shares a handle with a workspace that is NOT its own is refused, the workspace named: one name in
common does not write a roster into another provider's workspace. A roster whose sellers belong to two
workspaces is refused too.

## What it writes

| Where | What |
|---|---|
| `account` | the owner's account when the address has none (an address, no password), and one account per seller with its handle, owned by the workspace |
| `workspace`, `workspace_member` | the workspace, with **no seller-terms acceptance** and the owner's membership **pending**; its page handle (held by an account that is not a seller) and its page name |
| `workspace_account_request` | each seller's kind as declared at creation (write-once) |
| `p_profiles.profile`, `link`, `team_member` | the card, its links and a team's members, through the card save |
| `p_auction.listing` | a fixed-price listing: one-hour blocks at the hourly rate, prepaid blocks at no discount, sold from the queue. With `minimum_bid_minor`, an auction from that floor that states the hourly rate as its standard price |
| the object store | the picture, under the avatar policy (PNG, JPEG or WebP, at most 512 KB) |
| `p_moderation.*` | what the screen was asked, as on any save |
| `ever_now_outbox` | `listing.updated`, as on any listing write |
| `workspace_audit` | every write, as `staff` / `cli:import-roster`: `workspace.provision`, `account.create`, `profile.write`, `listing.write`, `avatar.write` (with the picture's SHA-256), and `moderation.approve` under `--staff-approve` |

The owner's account and the workspace are written in one transaction, and everything that can refuse the run as
a whole is decided before it: "refused, nothing written" is true of every refusal.

A picture is stored once. The run compares the bytes it fetched with the stored ones and with the SHA-256 its
last write recorded; equal on both is `unchanged`. Equal bytes with no digest on record is a write that stopped
half way (or one from before the digest was recorded) and is finished as `picture updated (picture record)`.
Another encoding of the same picture, as a resizer may serve it on another day, is not stored again.

## What it never does

It accepts no terms, attaches no payee, mints no credential, retires no handle and moves no money. Those stay
the owner's own acts, signed in. It resumes a listing only when asked, and only once the owner has accepted. It
approves held content only under `--staff-approve`, and then only the roster's own lines.

## Selling by bids from a lower minimum

A seller whose listing has `minimum_bid_minor` is sold by the hour to bidders, from that amount, and the hourly
rate is shown beside it as the standard price ([spec 049](../../specs/049-minimum-bid-and-standard-price/spec.md)):

```json
"listing": { "hourly_rate_minor": 4900, "currency": "USD", "minimum_bid_minor": 1500 }
```

It has to be under the hourly rate and at or above the $5 minimum sale, or the file is refused. The seller's prepaid
hour blocks are not on sale while it is set. After a sale the floor follows the price paid. A later run never goes
under that sale and says so on the seller's line: only the seller lowers it again. Taking the line out of the file
puts the fixed price back.

## Taking a seller off

A seller who has left the roster is not removed by the import: it writes the sellers the file names and touches no
other. **`ever-now-admin deactivate-seller`** takes one off, in the API pod:

```bash
kubectl exec -n <namespace> deploy/ever-now-api -- \
  ever-now-admin deactivate-seller --handle <handle> \
  --reason "<why>" --operator "<your name>" --dry-run
```

Without `--dry-run` it does what the workspace's own "deactivate" does, in one transaction with its audit row: the
listing stops, and the seller leaves the provider's page, the search, the sitemap and the picture route. Nothing is
deleted, sales already made stand and the handle stays held. A round people are bidding in still closes and its
leader wins the hour; the command says when there is one. A picture was served as cacheable for a year, so a copy in
front of the API (a CDN) goes only when its address is purged there. `--reactivate` undoes it and leaves the listing
paused.
Take the seller out of the roster file too: a run keeps writing the card of every seller the file names, and
never reactivates one.

## Renaming a seller

Changing a seller's handle in the roster file does not rename it: the import finds sellers by handle, so the new
name would be a new account and the old one would stay listed. A seller listed under the wrong name is renamed
with **`ever-now-admin rename-seller`**, in the API pod (the API's database and moderation screen), and the roster
file names the new handle only after the rename has run: an import of the corrected file before it would create a
second account, and an import of the old file after it skips the retired name.

The command checks everything it needs before it writes, and refuses with the reason when it cannot run (the list
is below). Pause the listing first: `PATCH /v1/seller-workspace/accounts/<account id>` with `{"paused": true}`, and
resume it under the new name with `{"paused": false}` (resuming needs the account routed to a payee that can
receive payouts). Do not use `import-roster --paused` for this: it pauses every seller of the roster. Wait about a
minute after pausing, so a buyer who was already in the checkout has finished or given up.

`GET /v1/profiles/<retired name>` answers 410, so deploy a web version that reads both 404 and 410 as "no such
seller" before the first rename.

### The run

```bash
# 1. What would change: the same statements, the moderation screen included, rolled back.
#    The screen is a real, paid call to the moderation model, dry run or not.
kubectl exec -n <namespace> deploy/ever-now-api -- \
  ever-now-admin rename-seller --from <old> --to <new> --reason "<why>" --operator "<who>" --dry-run

# 2. The run.
kubectl exec -n <namespace> deploy/ever-now-api -- \
  ever-now-admin rename-seller --from <old> --to <new> --reason "<why>" --operator "<who>"
```

**When the screen cannot answer**, every new name is held (a gateway that is down, unconfigured or refusing the
call, such as for billing), and without a flag the run files the hold for staff and writes nothing else. Add
`--staff-approve --approved-by "<who and why>"`, as for the import: the run approves the new name's handle review
as staff, through the staff console's own decision and the same code the import uses, with `decided_by =
cli:rename-seller` and the note as its reason, on the workspace's audit log as `moderation.approve`, and renames,
all in one transaction. The dry run with the flags does the same and rolls it back, so its output is the run's. A hold an
earlier run filed is asked of the screen again first and approved only if it still cannot answer. The flag
approves only what nobody judged (`unavailable`, or `unsure` naming no category, never bytes the screen ever
failed): a hold the screen judged, a person's rejection and a claim of the name somebody else filed still refuse.
The record tells them apart: each review's screen row keeps its verdict, and an `unavailable` one its
`failure_class`.

The flag needs two things of the records, and refuses without them, writing nothing:

- **The seller's account belongs to a workspace**: the approval is audited on that
  workspace's log, as the import's is, so a seller with none cannot be approved this way.
- **A handle review of the new name that is already waiting belongs to that workspace**: an earlier run's hold, or the import's. A review somebody
  else's claim filed, or one with no owner, is decided in the console. With none waiting, the run files the hold
  itself, under that workspace.

The failure class in the output is what the screen answered on THIS run. On a hold an earlier run
filed, that is the answer to asking again, and it can differ from the class the review was filed with, which its
screen row keeps.

`--reason` and `--operator` are stored twice: as the old name's retirement note, which no public read projects,
and on the workspace's audit log (`account.rename`, actor `staff` / `cli:rename-seller`), which the workspace's
owner and admins can read. Write nothing there they should not see, and no e-mail address.

In one transaction it moves the account's handle, the card with its links, click counts and team memberships,
the listing with its block offers and lanes, the seller's tier, the Gauzy worker mappings that name the seller,
and the workspace's record of the account (its creation key too, so the next import of the corrected roster
finds the same account); and it retires the old name (D88). The account id does not change, so the workspace, a
payee and sessions are untouched. The picture is not copied: the card keeps the object key it was stored under,
and `/v1/avatars/<new>` serves it from there. The new name goes through moderation as a claim's would.

It refuses:

- a new name that is not claimable, held, retired, a look-alike of a held one, or left behind in any table the
  command reads;
- a new name moderation does not pass: a handle review of it waiting for staff or rejected, or the screen holding
  it. In a real run a screen hold files the review for staff, as a claim would, and writes nothing else (with
  `--staff-approve`, a hold the screen could not answer is approved instead, above);
- a seller with history: a round, a bid, a slot, an operator hold, feedback, a rank claim or tenure, a checkout
  (abandoned ones too), a Gauzy record (as the seller, or as the worker of a team's record, written or not: an
  unsent one finds its employee through the mapping the rename moves), an appeal or a ledger account. History
  stays under the name it happened under; a seller with some is renamed by a reviewed migration;
- a seller with anything waiting for staff: its fields, its links, or a team's members;
- a seller whose listing is on sale. Pause it first: a paused listing quotes no checkout, and the run holds the
  listing locked, so no buyer can start one while the rows move. Resume it under the new name;
- a workspace's page account (a provider page is not a seller).

A second run of a rename already made prints `already done` and writes nothing. Exit 0 renamed or already
renamed, 2 refused.

**The old name afterwards is retired for good.** `/@<old>`, its Markdown twin and `GET /v1/profiles/<old>` answer
410 with no reason given (the bare `/<old>` too while it answers; `/t/<old>` 301s to `/@<old>`); the name leaves
the sitemap and search, and nobody can claim it again: there is no release surface (D88). There is no redirect to
the new name. Moderation history stays recorded under the old name. A connected payment account's business
website, if the seller has one, is not updated: change it at the rail.

## What is left for the owner

All of it is on one page, `/dashboard/workspace` (spec 047):

1. **Sign in** at `/login` with the address the import was given. The account exists; the magic link proves the
   mailbox.
2. **Take the workspace over.** The page shows "{name} is yours to take over" with the Terms of Service linked
   and a box to tick. Until the owner accepts, they see nothing of the workspace and none of its seller mail
   reaches them.
3. **Finish setting up**, by attaching a payee. Use **Route all** accounts to it (only a payee that can receive payouts
   is offered), and then **Resume selling on all**: the import leaves every listing paused, and the button
   resumes the accounts that are routed to a payee. While none is, there is no such button and the page says
   what the listings wait for. Optional two-factor authentication is available separately. Scan the QR code
   in your authenticator app, save the ten recovery codes and confirm with a six-digit code.

**An account goes on sale only once it can be paid.** This is the API's rule, not the import's alone,
because a buyer must never be charged for a sale whose seller's share has nowhere to go. It holds on every way
a workspace account comes to be on sale: a resume, a reactivation that restores a sale, `paused: false` in a
listing write and a first listing that is not `paused: true` are each refused, with nothing written, unless the
account is routed to a payee that can receive payouts at that moment: `409 payee_required` with no payee,
`409 payee_cannot_receive` while its onboarding is unfinished. It binds in every process, because a sale can
always be taken somewhere: by the checkout where the API has a rail, by the direct lanes where it has none.

The import's own `--resume` follows the same rule: an account with no
route, or routed to a payee that cannot receive payouts yet, is skipped with that reason (`this account's payee
cannot receive payouts yet …`), the run goes on to the other accounts, and the summary line counts what is
selling and what is paused. `staging take-over` resumes on a route alone: it runs on test environments only,
behind the database-name guard, so that a test purchase can be made before a test payee has finished
onboarding.

An account that is ALREADY on sale with no payee is not touched. A buyer can
still buy it; the checkout charges them, the slot is sold, and the seller's share stays owed and is paid on the
first pass after the route exists. It leaves that state the first time it is paused or deactivated.

## Held for review

A held handle creates no account and the row is skipped; a held line keeps the card's previous value. Under each
seller the report says where the roster's lines stand with staff, read from the review queue by the bytes
themselves:

| Line | Meaning |
|---|---|
| `HELD for review: bio` | this run filed it |
| `held, unchanged: bio` | it was already waiting; nothing was filed again |
| `REJECTED by the screen, not approved: bio` | waiting, and the screen matched a prohibited category |
| `REJECTED by staff: bio` | a person said no to these exact words |
| `approved by staff: bio` | this run approved it (`--staff-approve`) |
| `held, not this run's to decide: profile.bio` | an open review about words that are not the roster's, or a claim of the same name somebody else filed |

A line held because the screen **could not answer** is asked about again by the next run: that is how it gets
judged once the screen is back, with nobody approving anything. While the screen still cannot answer, the run
files nothing new for it and it reads `held, unchanged`.

**Do not run the import again while lines wait for staff.** A re-run files nothing new for them, asks the screen
nothing and changes nothing until staff have decided; it exits 1 and says so. Staff decide in the admin's
moderation queue (or the run is made with `--staff-approve`), and the next run completes the card: an approved
line is answered from the decision, with no second screening.

A rejected line stays rejected: the import does not ask again and does not converge by itself. Change the line
in the roster, then run again.

## The provider's own page

A roster's `workspace.handle` gives the workspace a public page at `/@{handle}` (spec 046), under the workspace's
name: Northwind Studio's is `northwind-studio`. The import claims the handle and screens the name, and prints one
line for it:

```text
page       created
```

The handle is in the sellers' handle space and is set once. If the name is held for review the line says so, the
handle is still claimed, and the page becomes public when staff approve the name. The page lists every seller the
workspace owns that has a published card and is neither deactivated nor suspended; a paused seller is listed with
its rate and "Not selling right now". Each seller's own page says "Listed by" the provider, linked back.

The page's handle is not a seller: it has no profile, market or listing, and a roster row that names it as a
seller is skipped with "the handle is this workspace's page, and a page is not a seller". Staff take a page down
by suspending the workspace or the account that holds the page's handle: the page answers 404, no seller says
"Listed by", and the sitemap drops the handle, until the suspension is lifted. Suspending the page's account
changes nothing else about the workspace or its sellers.

A page shows at most 200 sellers of a kind and says how many more there are; `GET /v1/providers/{handle}` reads
the rest by cursor (`?kind=agent&after={handle}`).

## A link to a page that is not there yet

A link in the roster may name a `group`. The import writes a grouped link only when the roster's top-level
`link_groups` lists that group. So a roster can carry every seller's link to a page that does not answer yet in a
group it does not list, and the first import publishes no link to a page that does not exist. When those pages
answer, add the group to `link_groups`, commit the roster and run the import again: each card gains the link, as
one `card updated (links)`.

## The Operated mark

Per environment. Add an `ops` block to the roster for the run that knows the Ever Ops instance:

```json
"ops": { "instance_url": "https://ops.example.com", "provider_ref": "<provider id>", "refs": { "<handle>": "<agent id>" } }
```

Every seller the roster marks `operated` then carries the mark and its private link; a seller with no entry in
`refs` is linked under its own handle. A run without the block writes neither and removes neither.
