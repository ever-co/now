# Staff acts for dev and stage

**`ever-now-admin staging take-over`** and **`ever-now-admin staging mint-credential`**: the two things a
test environment needs staff to do because it has no owner, and why both refuse production.

## Why they exist

Two acts on Ever Now belong to a workspace's owner and to nobody else:

- taking a provisioned workspace over: accepting the seller terms, onboarding the payee its sales are paid
  to, routing its accounts and resuming its listings ([spec 045](../../specs/045-roster-import/spec.md),
  [roster-import.md](roster-import.md));
- minting a workspace credential, signed in, with a second-factor code if enrolled
  ([spec 034](../../specs/034-seller-workspace-api/spec.md) FR-012, D97).

On production they stay the owner's. Dev and stage have no owner: a workspace there is provisioned by the
roster import for an owner who never signs in. So nothing on those environments could be bought (the import
puts a listing on sale only once the terms are accepted and the account is routed to a payee), and an
integration that needs a credential could not be tested. These commands are those missing acts, for those
environments only (spec 034 FR-012a, spec 045 FR-020).

## Run them where the API runs

The API's pod has the database URL and the payment rail's test keys, so the payee is onboarded on the rail
the API moves money with, and its route is written to the store the API reads it from:

```bash
kubectl exec -n <namespace> deploy/ever-now-api -- \
  ever-now-admin staging take-over --confirm-database ever_now_dev --workspace northwind-studio --dry-run
```

`--workspace` is the id `import-roster` prints on its `workspace:` line, or a handle the workspace holds: a
seller's, or its page's (`northwind-studio`, the example roster's page). Neither command applies a
migration.

## What both refuse

| Refusal | Exit | What was written to the database |
|---|---|---|
| The database's name is not the one given to `--confirm-database` | 2 | nothing |
| The database's name reads as production (`prod` or `live` in it), also when confirmed correctly | 2 | nothing |
| `take-over` only: the process holds a live payment key (a variable whose value starts `sk_live_`, `rk_live_` or `pk_live_`); the variable is named, its value never | 2 | nothing |
| No such workspace; a suspended workspace | 2 | nothing |
| `take-over` only: the rail refuses to onboard a payee (on Stripe, an account that has not signed up for Connect); the refusal is the rail's own message | 2 | nothing: the rail is asked before anything is written. See below for what the rail itself may have kept |

The first two are `seed-demo`'s guard: one function, `ever_now_api::staging::guard::check`, with the same
sentences and each command's own verb ([demo-market-seeding.md](demo-market-seeding.md)). It reads the
database's own name, so it holds only as long as production's database is named as production:
`ever_now_prod` is refused, a production database named `ever_now` would not be. The live-key refusal is a
second, independent sign for the command that reaches the payment rail.

A refusal prints `refused, nothing written to the database: …` on stderr and nothing on stdout.

"To the database" is deliberate: it is what the command can vouch for. The payment rail is not ours to roll
back, and onboarding a payee on Stripe is two calls, the account and then its onboarding link:

- **Refused at the first call** (an account without Connect, a country Stripe will not open an account in):
  nothing exists at Stripe either.
- **Refused at the second call**: the account was created and nothing here records it. The refusal says so and
  names it, ending "the Express account `acct_…` was created at Stripe by this call and is recorded nowhere
  here". Running again with the same `--country` and the same owner address is the same request, so Stripe
  hands back that same account for as long as it remembers the request's idempotency key (at least 24
  hours). Changing either makes a different request and a second account: remove the first in the Stripe
  dashboard before doing that.
- **An answer that could not be read** (Stripe answered and the answer did not parse), like a rail that
  could not be reached, is not a refusal. Whether the call took effect is not known, so the command exits 1
  with `failed: the payment rail gave no usable answer, and nothing was written to the database: …`, and
  names the account when it knows one was created. Run it again as it was.

That sentence is written for staff. The two routes a seller's console calls to start an onboarding
(`POST /v1/my/payouts/onboard`, `POST /v1/seller-workspace/payees/onboard`) answer the same refusal in the
product's own words, with no account id and nothing of the provider's wording, and put the rail's text in the
server log with the account it was for. There a refusal is `502` and "no usable answer" is `503`: an answer
that could not be read is `503`, not `502`, because asking again is safe and is given the same account.

No message from Stripe is printed with a key in it. Stripe quotes the key back, masked to its prefix and last
four characters, in the refusals that are about the key; anything shaped like a key (a secret, restricted
or publishable key, or a webhook signing secret, at the start of a word) is replaced with `[key withheld]`
before a message is printed, logged or stored.

## `staging take-over`

```bash
ever-now-admin staging take-over --confirm-database ever_now_dev --workspace northwind-studio
```

What it does, as staff, in the order an owner would in the console:

1. **The owner's membership and the seller terms** are recorded as accepted, by the functions the accept
   route calls.
2. **The workspace's own payee** is onboarded for the owner's account on this environment's rail and granted
   to the workspace: the console route's own call, with the same idempotency key, so an owner who later
   onboards for real resumes the same receiving position.
3. **Every seller account** is routed to that payee.
4. **Every paused listing** of an account that is neither deactivated nor suspended is put on sale, with
   `listing.updated`. `--no-resume` stops after step 3. This resumes **on a route alone**, whether or not the
   payee can receive yet: on purpose, so that a test purchase can be made before a test payee has finished
   onboarding. It is the one place that does. The workspace API and the import's `--resume` both want a payee
   that can receive.

It does not enrol a second factor: that protects the owner's own sign-in, and there is none.

The rail's onboarding is addressed to the owner's account, exactly as the console's is: the rail is given
the owner's address and `--country` (default `US`). The command itself prints neither.

The rail is called first, with no transaction open. Everything the command writes itself is then one
transaction, so a take-over that fails half way leaves the workspace as it was. A second run changes
nothing and writes no audit row. `--dry-run` writes nothing and creates nothing at the rail; it prints the same
report with "would be".

A dry run does **read** the rail, and says what it found in one line, so the answer is on the screen before the
run that creates a payee. On an account that has not signed up for Connect, which is what the first run on dev
met:

```text
rail: stripe, TEST key. Can it onboard a payee: NO — Stripe accepted the key, and this Stripe account has not signed up for Connect, so it cannot create a payee: onboarding one will be refused. Stripe's answer to a read of another account: "Only Stripe Connect platforms can work with other accounts. If you specified a client_id parameter, make sure it's correct. If you need to setup a Stripe Connect platform, you can do so at https://dashboard.stripe.com/account/applications/settings." Sign the account up for Connect in the Stripe dashboard, then run this again
```

- `yes`: Stripe accepted the key and the platform already has a connected account.
- `NO`: Stripe **answered** and refused: the key; or the list of connected accounts; or **the account has not
  signed up for Connect**. Stripe has no field that says so, but only a platform may read another account, and
  Stripe refuses that read to anybody else with `platform_account_required` before it looks the id up. The dry
  run reads an account id that is nobody's (nothing is created by asking) and prints Stripe's own sentence. It
  is the refusal the first onboarding would get.
- `NOT PROVEN`, the account passes that check: the key is accepted and the read of nobody's account came back
  as a platform's does (a 200, `account_invalid` or `resource_missing`), but there is no connected account yet,
  so only the first onboarding can show that one can be created. If Stripe refuses it, the run is refused
  (exit 2) with Stripe's own message and has written nothing to the database.
- `NOT PROVEN`, no answer: a read timed out, did not reach Stripe, could not be parsed, or came back 429 or
  5xx; or the read of nobody's account was answered with any other code. None of these says anything about the
  key or about Connect, so nothing is concluded from it: not `NO`, and not "passes the check". The line says
  which read it was and what came back. Run the dry run again.

Signing up for Connect is done in the Stripe dashboard, by the account's owner. Until it is, no deployed
environment on that account can put an imported listing on sale: `--resume` needs a routed payee, and there is
no way around that.

```text
database: ever_now_dev
workspace: 01K… (Northwind Studio)
owner: account [01K…]
membership: accepted for the owner, by staff
seller terms: accepted for the owner, by staff (version 2026-12-06)
payee: onboarded on the rail and granted to the workspace [payee_…]
payee standing: CANNOT RECEIVE YET. Sales complete and the sellers' share stays owed until the rail's onboarding is finished
onboarding link (the rail's TEST onboarding; it expires, and a re-run prints a new one): https://connect.stripe.com/setup/e/…
accounts: 5 — routed 5 (0 already); listings resumed 5 (0 already selling, 0 left paused, 0 with no listing)
  mara-l                       human  route set      resumed: selling
  …
```

The owner is named by account id; no address is printed.

### The payee on Stripe test mode, and what a test purchase needs

Dev and stage run `EVER_NOW_RAIL=stripe` on test keys, so the payee is a real **test** connected account.
Nothing is invented about its standing: the report asks the rail and says whether it can receive.

- **Buying works at once.** A buyer pays on the hosted checkout with a
  [Stripe test card](https://docs.stripe.com/testing) (`4242 4242 4242 4242`, any future date, any CVC). The
  charge is the platform's, so the sale books whatever the payee's standing is.
- **The seller's share is a later movement.** `payout.transfer` falls due at the close of the sale's refusal
  window plus the seller's tier guard (72 hours at tier 0). To a payee that has not finished onboarding,
  Stripe refuses that transfer: the worker records the refusal, reverses the transfer's own ledger entries
  and parks the job, so the share stays on the seller's balance, owed and unpaid, and the job shows in
  `ever-now-admin parked-jobs`.
- **So finish the onboarding before the first transfer falls due**: open the link the command prints and walk
  Stripe's hosted onboarding with its test data. Run the command again: it prints `payee standing: can
  receive` and no link. While the payee cannot receive, every run prints a fresh link.

### What it writes

The acceptance on `workspace` and `workspace_member`; the workspace's grant of the payee and each account's
route, in the rail's own tables; `paused = false` on each resumed listing with its `listing.updated`; and one
`workspace_audit` row per write, with the routes' own actions (`member.accept`, `payee.onboard`,
`account.payee`, `account.resume`). Every row's actor is `staff` / `cli:staging take-over`, and the first two
carry `on_behalf_of` (the owner's account id) and `environment` (the database): the log a provider reads does
not say its owner did this.

## `staging mint-credential`

```bash
ever-now-admin staging mint-credential \
    --confirm-database ever_now_dev \
    --workspace northwind-studio \
    --name ever-ops \
    --scopes webhooks.write,events.read,payouts.read
```

Ever Ops is the case this was built for: it registers its webhook endpoint and reads the workspace's sales.

The token is the **only line on stdout**. Everything an operator reads goes to stderr:

```text
database: ever_now_dev
workspace: 01K… (Northwind Studio)
credential: 01K… `ever-ops` ever_now_ws_AbCd…
scopes: webhooks.write, events.read, payouts.read
the token is the one line on stdout. It is shown once and stored nowhere: put it in the secret store now.
```

So a capture holds the secret and nothing else, and the terminal shows everything but the secret:

```bash
TOKEN="$(kubectl exec -n <namespace> deploy/ever-now-api -- ever-now-admin staging mint-credential …)"
```

The token is shown once. The database stores its SHA-256, as for every credential, and no log line or audit
row carries it.

It also refuses, with exit 2 and nothing written: a scope that is not a workspace scope, no scope, a name
that is empty or longer than 60 characters, and a name the workspace already has a live credential under.

### One live credential per name, and `--rotate`

The token cannot be read back, so a blind second run would leave two live credentials and nobody able to
say which one is deployed. A second run under a live name is therefore refused. `--rotate` revokes the live
credential of that name and mints the new one in the same transaction; the old token stops working at once.
On an environment with no owner to revoke anything, that is how a lost token is retired.

### What it writes

One `workspace_credential` row and one `workspace_audit` row, in one transaction, through the same functions
the console's route calls. The audit row is a `credential.mint` with the console's own detail keys (`name`,
`prefix`, `scopes`); its actor is `staff` / `cli:staging mint-credential`. `--rotate` adds a
`credential.revoke` row per credential it retires, by the same actor.

`workspace_credential.created_by` references an account and the command line has none, so it holds the
workspace's owner, the account the credential answers to. Who minted it is what the audit log says: staff.

The credential itself is an ordinary one: the scopes it was given and no others, refused on every route
FR-012 closes to credentials, revocable by the owner in the console like any other. Minting accepts nothing
on the owner's behalf and puts nothing on sale.
