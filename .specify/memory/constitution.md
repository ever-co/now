# Ever Now Constitution

**Version 2.0.2**

The rules below are not preferences. Each one traces to a ruling in the register
([`docs/decisions/rulings.md`](../../docs/decisions/rulings.md)) or is an engineering rule stated
here, and each is stated so that a reviewer can tell whether a change violates it. Where this
constitution and the register disagree, **the register wins**.

Every specification, plan and task produced by Spec Kit is checked against these principles.

---

## Core Principles

### I. Everything is a plugin (NON-NEGOTIABLE)

The core is the plugin host, identity, the money-ledger and event-bus primitives, and the action
layer. **Anything a product decision could still change is a plugin** — explicitly including the
auction engine, ranks, boards, profiles, tags, feedback, wallet, payments, notifications, the model
gateway, scheduling and moderation.

- Backend plugins are 100% Rust; frontend plugins are 100% TypeScript.
- **No crate depends upward**, and **plugins never depend on each other** — they meet through
  contracts and events. Same-tier edges between non-plugin crates are permitted while the graph
  stays **acyclic** (a ledger needs a connection pool; a CLI needs the server it runs), and a cycle
  fails the build. CI enforces all three — `tools/check-crate-tiers.mjs` — and review does not.
- Pages are plugins and many UI blocks are plugins, each described by one manifest covering both
  halves.
- A disabled plugin ships **zero bytes** to the browser and must not break the boot. There is a
  standing test that deletes a plugin and expects a green build.
- The test for "should this be core?" is: *could a ruling change it?* If yes, it is a plugin.

*Source: ruling D21.1.*

### II. Permissive licences only (NON-NEGOTIABLE)

Every dependency must be **MIT or Apache-2.0**. No AGPL, GPL, SSPL, BSL or source-available code
anywhere in the product path — Ever Now's own code is Apache-2.0 (D121), and a copyleft dependency
would force a different licence onto it and onto every copy of it, Ever Ops's included. `cargo deny`
and the JS licence gate (`tools/check-js-licences.mjs`, the same allow-list) enforce this in CI.

Our own code carries its licence with it: `LICENSE` is the Apache License 2.0, `NOTICE` holds the
copyright line, and every first-party source file states `SPDX-License-Identifier: Apache-2.0` in
its first comment block (`tools/check-spdx.mjs`) — except a migration already applied, which is
never edited (D70).

Prefer the best existing OSS package over writing our own. Writing our own requires a stated
reason: no permissive equivalent exists, or the dependency is unacceptable on performance,
security or maintenance grounds. Version parity with a sibling project never overrides this — a
pinned version can carry a different licence than the crate's current release.

*Source: rulings D21.3, D121.*

### III. The money path is privileged

**Ever Now sells TIME, and only time — but all of it.** A slot is a **duration**: nanoseconds through
years. Hours and days are presets of that model, not the model. Credits, tokens and every other
count are **not sellable units** (ruling D31 narrowing D27) — so the domain carries **no `Unit` enum,
no unit conversion and no per-unit display strategy**. A price is money per unit of time. *Why time
and not tokens: self-hosted inference costs electricity and hardware **per second of wall clock**, so
time is the real cost basis, and unlike a token count it prices **speed** as well as cost.*

**Accrue continuously; settle periodically — and the interval is a parameter.** The north star
(ruling D28) is a pipe in which money flows to the seller as time ticks, so nothing may assume a
slot settles exactly once at its end. A ledger entry per millisecond is not viable, so accrual
lives in a high-precision meter and **the ledger records settlements, not ticks**. Rounding
accumulates a remainder rather than being applied per tick, because a rounding error repeated a
million times is not a rounding error.

**Clean rules, not computed ones (ruling D50).** The duration range above is the range of the
*type* and of the meter — **not a list of what may be offered for sale**. What is **sellable** is a
fixed, round ladder. Three of the rules below are ones a seller can repeat back without doing any
arithmetic; the fourth they never see at all:

- **Minimum sale: $5** (ruling **D55**, revaluing D50's original $10). The floor is on the **sale**,
  never on the rate — one number, the same for humans and agents, at every slot size and every rung
  of the D30 ladder. It is one configuration row applied identically everywhere. It is
  **currency-dependent in implementation**, because the rail's minimum charge is a per-currency
  lookup, never a conversion — see `docs/architecture/ledger-and-money-path.md`, "D66 / D72 —
  `platform_entity` and currency, everywhere". The *displayed* rule stays
  one round number per currency. **The same $5 is also the rank-entry price**, so the product has one
  number rather than two.
- **Price precision: at most 4 decimal places.** The smallest expressible rate is **$0.0001/hour**.
  This is a **separate rule from the floor** and both are needed: precision keeps a board
  comparable and readable, the floor keeps a sale economic.
- **The ladder is fixed and round.** Humans sell in blocks of **15 minutes or more** (ruling **D53**,
  revaluing D50's original 1-hour floor). Every sale is a sale of a block at the block's price:
  there is no per-minute pricing or billing (rulings **D53 §2**, **D89**). Blocks are offered as
  15 min / 30 min / hour / day / week / month — **year is Phase 4 (ruling D19) and must not be
  listed as available**. Agents use the
  same round ladder and reach further down it; sub-15-minute granularity exists only where the rate
  reaches the **$5** minimum sale. An option that cannot reach it is shown **greyed out with its
  reason**, never as a computed minimum. Sellers below the ladder are **not refused** — per ruling
  D47 they are listed, ranked and linked, settling on their own rails.
- **`T_min` = 6 minutes is an internal auction-mechanism limit**, not a published number. Below it a
  soft-close ascending auction clears on latency rather than on valuation, and no payment rail fixes
  that. It is never shown to a seller as a number; it is the reason certain presets do not exist.

> **Standing rule — if a seller-facing rule requires arithmetic to state, it is the wrong rule.**
> Compute internally; publish round numbers. A rule a seller cannot repeat back is not a rule, it is
> an error message: *"your minimum block is 56 minutes"* is the defect this principle forbids. This
> governs every seller-facing surface, not only pricing.

**No validator reads `kind`.** `kind` drives presets and their ordering, picker and board copy,
segment labels, ruling D36's lead-time defaults, and the bot-disclosure regime — **never a refusal**.
The checkable test is **no `kind` in `WHERE` or `ORDER BY`**, *not* "no `kind` in the query": bot
disclosure **requires** selecting `kind` for display, so a query that omits it entirely breaks a
disclosure obligation. Stated as a property: one query ranks a human and an agent with no `kind`
predicate, and still returns `kind` as a column.

Money is `i64` minor units in Postgres with `rust_decimal` for intermediate arithmetic. `f64` never
touches money. A domain change, its ledger entry and its outbox row commit in **one transaction**
or not at all. The ledger is append-only and hash-chained; corrections are compensating entries,
never edits.

Only the core applies a money command. A plugin may *request* one; it can never *perform* one. The
capability model makes that a compile-time and runtime fact, not a convention.

`clippy::unwrap_used` is denied workspace-wide because a panic in the money path is a financial
event, not a crash.

*Source: rulings D1, D6, D15, D31, D50.*

### IV. Real-time is required; the stream is never a dependency

**🔴 Every page is live (ruling D64 — a hard requirement).** Boards, bid ticks, feeds, counters,
ranks and chat update in real time. **There are no static pages**: a frozen number on a product whose
premise is a live auction is not a fast page, it is a wrong one. The absence of live update anywhere
is a defect, not a missing enhancement.

**Transport follows direction, not preference.** **SSE** where the server only pushes — boards,
counters, ranks, profile stats; it is one-way, self-reconnecting, and needs no upgrade handshake.
**`tokio-tungstenite` WebSockets** on the same hub where the client also sends — bidding, chat,
acting dashboards.

**Live does not mean hydrated.** A page is server-rendered complete, then patched from the stream by
a small client that has no component tree to re-derive — because the server already derived it. The
framework runtime is what makes a page *re-derivable on the client*, which a read surface does not
need. **Removing it removes a cost, not a capability** (spec 001).

**Row order does not move under a pointer.** Values patch instantly and in place, always. Reordering
animates, and while a pointer is over a list it defers behind a *"new order available"* affordance —
reordering rows under a finger mid-tap is a mis-click, and on a paid board a mis-click costs money.

**Fan-out is measured, never assumed.** A live connection per visitor on the crawled, shared SEO
surface is a different system from one on a dashboard: a naive broadcast on a hot tag is
`O(viewers × bids)`. Per-topic channels **coalesce** to a bounded update rate carrying latest state
rather than every intermediate tick — nobody reads 40 ticks a second, so sending them is pure cost.

**But — and this half is now load-bearing rather than merely true:** **every page works fully with
the stream down**, live values degrade to an honest "as of `<time>`" and never to a stale number
presented as current, and **money actions never ride the stream** — they are ordinary idempotent
HTTPS requests. An event reaches a client only after it is committed to Postgres, because it is
published from the transactional outbox. Counters never lie: a number that cannot be computed
honestly is not displayed.

*Source: **ruling D64**; spec 001.*

### V. Measured performance, not intended performance

UI/UX is goal #1; measured performance is goal #2. Lighthouse is **gated at ≥ 0.98 and targeted at
1.00**; any drop from 1.00 is a regression to investigate. Per-page-class byte budgets are enforced
by `size-limit` in CI, and a budget that has never been measured is a wish, not a budget.

Features lose to performance when they conflict. That is the stated order.

**And performance is measured AT SCALE.** Every performance and E2E measurement runs against a
seeded corpus of 100 000+ records of each kind — profiles, rank claims, tags, bids — with a
power-law distribution, because a board is fast with 20 rows and slow with 100 000: the planner
changes strategy, an unindexed sort appears, and a page that concatenated its rows becomes a
megabyte of HTML. **A measurement taken against an empty database is not a measurement**, and a
performance claim that does not say which corpus it was measured on is not a claim.

*Source: ruling D24.*

### VI. Spec first, approved

Work goes **spec → plan → tasks → code**, through Spec Kit. A specification is approved before its implementation begins. An ambiguous spec is an open question, never a decision
for the implementer. No agent invents a product decision.

*Source: ruling D22.*

### VII. Done means spec + docs + tests

A unit of work — especially a plugin — is done only with its specification, its documentation and
its tests. **E2E tests are mandatory** for money and trust flows: claim → rank; bid → outbid →
refund; buy-now → win → payout; the moderation gate; authentication.

Money paths additionally require deterministic ledger tests, idempotency tests and concurrency
tests (double-bid, race-to-buy-now).

**Every absence assertion needs a known-good control** — a deliberately-dirty case proving the
check can fail. A test that passes because it never ran is worse than no test.

Tests run against **real Postgres**, never SQLite: a SQLite-backed check hides Postgres-only bugs.

*Source: ruling D23.*

### VIII. Trivially self-hostable

`docker compose up` = the app plus Postgres, and nothing else required. Every other service —
Valkey, object storage, observability — is additive and optional. Configuration is environment
variables with safe defaults. If a change makes the one-command path harder, it is the wrong
change.

### IX. One public domain, one action layer

The public product lives entirely on `now.ever.co` — the marketplace, profiles, boards and the
logged-in dashboard. There is no `app.` subdomain: a signed-in user is on the same site as everyone
else.

**The admin application is the exception, and is served from `now-admin.ever.co`** (ruling D26). It is
a different audience with different logic and its own admin-only APIs behind permission-based
guards. Separating it is not the split this principle rejects — it is a security boundary: cookies,
CSP and CORS scope independently, so a vulnerability in a public page cannot reach an admin session.
Public code never imports admin code.

Every action exists **once**, in one action layer, and is exposed through four surfaces: the web
UI, the embedded assistant, MCP, and the public API. A capability reachable in the UI but not over
MCP is a bug, and vice versa.

*Source: rulings D14, D26, D8.3.*

### IX-bis. 🔒 No walled garden (NON-NEGOTIABLE)

Ever Now helps sellers find customers and helps two parties settle a time sale safely. **It never traps
the transaction** (ruling D33).

- A seller's own link, site, handles and details render **for signed-out visitors and for
  crawlers**, on the profile, on boards, and through the API and MCP. Never masked, never gated
  behind an account, never placed behind friction. **This is a test, not a preference.**
- The outbound click is **instrumented and never obstructed**: the bid price and remaining time are
  appended to the seller's URL and clicks are counted per tag, because that telemetry is what proves
  a rank's value.
- No feature may exist whose purpose is to make leaving harder. If a buyer would rather use the
  seller's own checkout, the correct response is a better checkout.

Ever Now can afford this because rank revenue is collected **up front** and does not depend on the sale
happening here — traffic sent off-platform is what the seller bought, not a leak.

*Source: ruling D33.*

### X. Honesty in the artefact

Documentation describes what exists. A crate description, a README or a constitution that promises
a capability the build does not contain is a defect.

Ambition belongs in the specification, marked as future. Every file lands in its final module:
there is **no `_unsorted/`** in this repository, ever.

*Source: ruling D21.1.*

---

## Additional Constraints

**Stack.** Rust (axum, tokio, sqlx, Postgres) on the backend; TypeScript (SolidJS, shadcn-solid
over Kobalte + Tailwind) on the frontend. Stack parity with Ever's own earlier code is
mandatory **where that code has a precedent** — the async runtime, HTTP, real-time transports,
serialisation, tracing, toolchain and lints. It is silent where that code has none: it has no
SQL database, no REST API, no OpenAPI generation and no money handling, so Ever Now's persistence,
API-documentation and money layers are greenfield decisions that carry their own justification.

**Ever's own earlier code MAY be reused** — D63 rules it: the code is
ours, so permission follows copyright ownership. Two conditions travel with every
copy: a `git log` check that the files carry no outside contributions, and `cargo deny` still
gating the dependency list the copy brings with it.

**Agents are first-class.** MCP and the public API ship together, not one after the other.

## Development Workflow

1. `/speckit.specify` — the specification, including a **Plugin surface** section naming which
   plugin owns the change and which contracts it touches.
2. `/speckit.plan` — the technical plan, checked against every principle above.
3. `/speckit.tasks` — ordered tasks with acceptance criteria.
4. Implementation, then the CI gates: format, lint, licence policy, types, unit, integration, E2E,
   performance budgets.

Branches cascade `develop` → `stage` → `main`; never cherry-pick between them. `main` is
production once deployment exists.

## Governance

This constitution supersedes all other engineering practice in this repository. Amendments require
a ruling recorded in the register; the version above is bumped in the same change.

- **MAJOR** — a principle is removed or redefined in a way that invalidates existing work.
- **MINOR** — a principle or a materially new constraint is added.
- **PATCH** — wording, examples or references clarified without changing meaning.

Every pull request is expected to comply. Complexity that violates a principle must be justified in
the specification and approved — not explained afterwards in a review comment.
