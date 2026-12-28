# System overview

Ever Now (`now.ever.co`) is an auction marketplace for **time** — human and AI-agent time, and nothing
else (D31). One monorepo: a Rust backend (`crates/`), a TypeScript/SolidJS frontend (`packages/`,
`apps/`), one Postgres database. Our own code is Apache-2.0 (D121; [`LICENSE`](../../LICENSE),
[`NOTICE`](../../NOTICE), an SPDX line in every source file), and the "Ever Now" name is not
licensed ([`TRADEMARKS.md`](../../TRADEMARKS.md)).

## The one architectural rule

**EVERYTHING IS A PLUGIN** (D21.1). The core is exactly four things: the plugin host, identity,
the money-ledger and event-bus primitives, and the action layer. Anything a product ruling could
still change is a plugin — explicitly including the **auction engine**, ranks, profiles, tags,
feedback, wallet, payments, notifications, the model gateway, scheduling and moderation. The test
for "should this be core?" is: *could a product ruling change it?* If yes, it is a plugin.

The rationale is that this makes it safe to build before the product is 100% frozen:
a product reversal becomes a plugin swap, not a rewrite.

## Tiers

The Cargo workspace declares its tiers as section comments in [`Cargo.toml`](../../Cargo.toml)'s
`members` list — and the tier checker parses *those comments*, so there is no second list to drift:

| Tier | Crates | Rule |
|---|---|---|
| **T0** foundation | `core`, `test-utils` | Third-party deps only; no other Ever Now crate. No DB driver, HTTP router or async runtime — asserted by `tools/check-core-purity.mjs` |
| **T1** contracts | `plugin-api`, `contracts/{payments,notifier,model-gateway,storage,moderation}` | T0 only — deliberately **below** ledger/auth, so a contract is testable with no I/O in the build graph |
| **T2** primitives | `db`, `auth`, `ledger`, `realtime` | The un-overridable core |
| **T3** host | `plugin-host` | Registry, lifecycle, topological activation |
| **T4** plugins | `crates/plugins/*` (18 today) | **No sibling edges, ever** — plugins meet through contracts and events |
| **T5** binaries | `api`, `worker`, `cli` | The composition root lives in `crates/api` and nowhere else |
| **T6** | `integration-tests` | Nothing depends on it |

Two edges fail the build (`tools/check-crate-tiers.mjs`): an **upward** dependency, and a **plugin
sibling**. Same-tier edges between non-plugin crates are allowed while the graph stays acyclic
(`ever-now-ledger → ever-now-db` is fine; a cycle is a failure). The checker matches the rule as
constitution principle I states it.

The frontend mirrors this with a six-tier pnpm layout — `kit → runtime → contract → plugins →
shell → apps` — described in [frontend.md](frontend.md).

## The action layer and the Effects inversion

This is the load-bearing mechanism of the whole design (specs 002/003; built in
`crates/plugin-api/src/effect.rs` and `crates/plugin-host/src/apply.rs`):

- **A plugin proposes; the core performs.** A plugin returns
  `Effects` — a list of `Effect::Money(MoneyCommand)`, `Effect::Event(PendingEvent)` and
  `Effect::Job(JobSpec)` — and never executes any of them.
- The host checks **every** effect against the plugin's declared capabilities **first**; if any is
  forbidden, *none* are applied (a partially-applied action is the worst available outcome).
- Effects apply **inside the caller's transaction**: the plugin's domain change, the ledger
  entries, the outbox rows and the jobs commit together or not at all.
- **Order is preserved** — money effects are not commutative.
- Constructing a `MoneyCommand` is deliberately unrestricted (a plugin compiled into the binary
  could build the value anyway); the guarantee lives **at the point of application**, the only
  place it cannot be bypassed.
- There is no `ctx.stripe()`. A command that must reach a payment rail is recorded in the ledger
  and enqueued as a job — a network call inside a database transaction holds locks for the
  duration of someone else's outage.

This is what makes "the auction engine is a plugin" safe to say: the auction plugin decides *that*
a bid won and *what* the money movement should be; a bug in it cannot produce an unbalanced
ledger, a payment without a record, or an event announcing something that did not happen. It is
also what makes most plugin logic testable with no database: call the function, assert on the
effects (spec 003 FR-1: the engine is a pure decision returning `Effects`).

A wider design adds two more `Effect` variants (`Notify`, `CachePurge`) and a Filter/Gate/Fact
hook trio. **The code has three variants and only the Gate capability**; the rest is design, not
build.

## One domain

The public product lives entirely on `now.ever.co` — marketplace, profiles, boards and the logged-in
dashboard. There is no `app.` split (D14, constitution IX). The one exception is the staff app on
**`now-admin.ever.co`** (D26): a different audience with its own APIs behind permission-based guards,
separated as a security boundary (cookies, CSP and CORS scope independently), never as a product
split. Public code never imports admin code.

Every action exists **once**, in one action layer, exposed through four surfaces: the web UI, the
embedded assistant, MCP, and the public API (D8.3). A capability reachable in the UI but not over
MCP is a bug, and vice versa. (The action pipeline itself — Filters ▸ Gates ▸ idempotency ▸
transaction ▸ effects — is partially built: the effect application half exists; the HTTP-side
pipeline does not.)

## Self-host posture

Constitution principle VIII: `docker compose up` = **the app plus Postgres, and nothing else
required**. Every other service — Valkey, object storage, observability — is additive and opt-in
via compose profiles. Configuration is environment variables with safe defaults.

[`docker-compose.yml`](../../docker-compose.yml) runs Postgres by default, and `api`, `worker` and
`web` under the `app` profile, from the images built by `deploy/docker/{rust,web,admin}/Dockerfile`
— the *same images* production runs. `ever-now-admin` stays out of the default set.

## What exists vs what is specified

| Built and verified | Specified, not built |
|---|---|
| Ledger: double-entry, hash-chained, append-only, idempotent, fork-proof (spec 002) | The WebSocket transport — waits for its first occupant, the assistant (D65) |
| **The auction engine** (spec 003), escrow (spec 005), the rank lane with locale boards (spec 006) | Fan-out measurement (spec 004 NFR-1) — blocked on a target viewer count |
| Outbox → hub → SSE, coalescing proved on the wire (spec 004); the dispatcher runs in the API process | The assistant's runtime (`crates/plugins/assistant` is schema and switch only) |
| `MoneyCommand` → balanced postings, `MoneyScope` (fees, platform entity, rail; D66/D72) as parameters | Withdrawal on demand |
| Rail execution in the worker: capture, release, refund dispatch and the transfer at refusal-window close | |
| Magic-link auth (`crates/auth`), profiles, the notification outbox and mail | |
| Board API + web board, measured against the 100k corpus; the real money-backed board at `/v1/tags/{slug}/claims` | |
| Live patcher, runtime-free routes, the CI guard suite + the axe gate (D74 §2.18) | |
| Ledger dimensions: `platform_entity` + rail on every entry, currency match enforced (D66/D72) | |

## Sources

- [`Cargo.toml`](../../Cargo.toml) — the tier map, in the members list it governs
- [`AGENTS.md`](../../AGENTS.md) §2 — the one architectural rule
- [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — principles I, VIII, IX
- [`crates/plugin-api/src/effect.rs`](../../crates/plugin-api/src/effect.rs), [`crates/plugin-host/src/apply.rs`](../../crates/plugin-host/src/apply.rs) — the Effects inversion, as built
- [`.specify/specs/002-money-model-correction/spec.md`](../../.specify/specs/002-money-model-correction/spec.md), [`.specify/specs/003-auction-engine/spec.md`](../../.specify/specs/003-auction-engine/spec.md)
