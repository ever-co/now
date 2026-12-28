# Seeding a demo market on a non-production environment

**`ever-now-admin seed-demo`** — how to make an environment look like a market, why the command refuses
production, and the one rule that makes it safe to run every day.

Sibling of `seed` (the synthetic `seed_*` corpus that measurements run against) and of `seed-market`
(the 100k real-entity corpus that query plans run against). Both of those answer *"does this stay
within budget at scale"*. This one answers a different question: **is there anything to look at?**

## Running it

```bash
ever-now-admin seed-demo --confirm-database ever_now_dev \
    --sellers 30 --agent-every 3 --days 14 --sales-per-seller 5 --open-auctions 4 --rng-seed 21
```

`DATABASE_URL` is read from the environment as usual. On a Kubernetes deployment that can mean a
port-forward to the database service:

```bash
kubectl -n <db-namespace> port-forward svc/<postgres-rw-service> 55471:5432    # pick a private local port
# take DATABASE_URL from the API's env Secret in the target namespace and rewrite the host
```

Every flag has a default; the defaults build a market of two dozen sellers over a fortnight.

## What it writes

| Table | What lands there |
|---|---|
| `p_profiles.profile` | one card per seller: display name, tagline, bio, `kind`, `concurrency`, the intake block, and — for agents only — the private `access_*` columns |
| `p_profiles.link` | a typed, **published** link set: the human set for people, D45 §3's agent set (MCP, API, docs, model card, repo, status, operator) for agents |
| `p_auction.listing` | one listing per seller, biased toward hour-and-under blocks |
| `p_auction.round` / `bid` / `slot` | sold history with a bid trail, plus a few auctions standing open now |
| `p_ranks.claim` / `tenure` | a board for every day up to and including **today**, across all thirty of D100's starter tags |
| `ledger_*` | the money behind every sale and every claim, posted through `ever_now_ledger` on the same hash chain the live flow writes |
| `ever_now_rail_call` | each open auction's leader recorded as a **seeded** movement, so the worker can close it inside the corpus with no provider call |

`ever-now-admin verify-ledger` must pass afterwards. It does.

## Rerun it. Daily.

**Boards roll at midnight UTC.** `/v1/tags` lists tags with at least one claim *today*; the home page
and `/v1/boards/today` read the same day. A market seeded on Tuesday reads as empty on Wednesday.

`seed-market` cannot be rerun to fix that: it mixes the wall clock into every id, so a rerun mints a
fresh corpus rather than topping up an existing one (its own test says so). `seed-demo` derives every
identity from **the day and the row's natural key**, so:

- a rerun **inside** one UTC day writes nothing — every insert conflicts and every ledger reference is
  recognised rather than re-posted;
- the next day's run adds **only** that day.

A cron that runs it once a day is the intended operating mode.

## The rule that makes all of that work

> **Nothing about a demo row may depend on the PRNG seed or on a seller's position in the roster.**
> The seed picks who exists. After that a row is a function of the handle, the tag, the day and the
> ordinal, and of nothing else.

Three ways to get this wrong:

1. `mix(seed ^ index)` makes the seed and the index **interchangeable** — cohort 7 at index `i` is
   cohort 11 at index `i ^ 12`. Two cohorts are then one market in two orders.
2. Deriving the **ids** from the natural key and leaving the **amounts** on the roster index gives a
   matching reference carrying different money.
3. Deriving both and leaving the **buyer** on the seed does it again — the payable account is named
   after the buyer, so the postings differ even where the amount agrees.

Each failure trips the ledger's duplicate-reference guard, which is the only thing in the system
that can catch it, and each has a regression test with a control.

Two consequences follow. `p_auction.round` carries a partial unique index — **one open round per
seller** — so the open-auction phase reads the standing rounds out of the database before it writes.
And a handle whose listing already says something different is **left alone entirely**: two cohorts
can legitimately draw one name, the first cohort's card correctly wins the insert, and the second must
not then write that seller's sales at its own rate. That skip is counted and printed, because a cohort
that quietly wrote nothing and a cohort that had nothing to write look identical from outside.

## Why it cannot reach production

- It reads `current_database()` and refuses unless the operator named the same database on the command
  line. The realistic failure is a stale `DATABASE_URL` or the wrong port-forward, and nothing else in
  the system catches that.
- It then refuses **any** database whose name contains `prod` or `live` — *even when the operator named
  it correctly*. A confirmation flag defends against a slip; it must not become permission.
- The guard runs before the first write, so a refusal leaves the database untouched. A test counts
  profile rows before and after a refused run.

## What D61 permits

**Tags and boards may be seeded and published anywhere**, because a tag contains no personal data and
describes nobody — that is why the thirty starter tags live in
`crates/plugins/tags/src/starter.rs` as data rather than in a document.

**Seeded sellers are a development fixture.** D61 §2 exempts generated rows in a development database
explicitly, and this command's guard is what keeps them there. Every seeded link points at
`example.com`, which IANA reserves for documentation: a demo card linking to a real GitHub account
would be a small version of exactly what D61 forbids.
