# The plugin system

The contract lives in [`crates/plugin-api`](../../crates/plugin-api/src/lib.rs) — deliberately the
smallest and most stable crate in the workspace. It depends on `ever-now-core` only, and on no
database, HTTP or runtime crate at all, which is what lets a plugin's logic be unit-tested with no
I/O in the build graph. The host lives in
[`crates/plugin-host`](../../crates/plugin-host/src/lib.rs).

## The shape of a plugin

```text
configure  → validate operator config      (sync, runs for EVERY plugin before ANYTHING starts)
migrations → declare owned schema + SQL    (data; the db tier applies it)
init       → build clients, resolve deps   (async, fallible — everything risky happens here)
register   → contribute routes/pages/jobs  (sync bookkeeping, never I/O)
stop       → release                       (async; contributions are revoked by the host)
```

Boot is **all-or-nothing**: configuration is validated for every plugin before any initialises; a
missing service is a boot error naming the service; a dependency cycle is a boot error printing
the cycle. A system that starts half-configured is harder to diagnose than one that refuses.

`PluginContext` is intentionally thin — identity plus operator config. Adding a field to it is an
architectural act (it widens what *every* plugin can reach), so the type is deliberately awkward
to extend casually. The database handle, publisher, job queue and HTTP client arrive with the
tiers that implement them, each gated on the matching capability.

## Identity, services, capabilities ([`manifest.rs`](../../crates/plugin-api/src/manifest.rs))

- **`PluginId`** — one id, many derivations: the crate `ever-now-plugin-auction`, the schema
  `p_auction`, the feature `plugin-auction`, the route prefix `/p/auction` and the topic namespace
  `auction:` all come from `auction`, so a partial rename cannot half-succeed silently.
- **`ServiceId`** — plugins depend on **services, never on each other**. `auction` requires
  `payments`; whether that is `payments-stripe` or `payments-fake` is a composition decision made
  at the root (`crates/api/src/plugins.rs`). This indirection is what lets the tier rule forbid
  sibling dependencies outright. The host builds a **topological activation order** from these
  declarations.
- **`PluginManifest`** — `&'static` data compiled into the plugin: id, name, version, description,
  and the exhaustive capability list. The host denies anything not declared.
- **`Capability`** — `DbOwnSchema`, `DbReadCore` (core's published read views, never another
  plugin's tables), `HttpOutbound`, `Storage`, `JobsEnqueue`, `NotifySend`, the privileged money
  trio (`MoneyPropose` / `MoneyExecute` / `MoneyRead` — proposing, executing and reading are
  different levels of trust), `PluginRoute`, `PublicPage`, `AdminUi`, `McpTool`, `Gate`,
  `ScheduleCron`. `manifest.privileged()` exists so "which plugins can touch money?" is a list to
  read, not a codebase to audit.

Two properties are **enforced rather than documented** (tests in `plugin-api` pin both): a plugin
cannot contribute a surface it did not declare a capability for (the `Registrar` checks every
contribution against the manifest), and **a contribution disappears when its token is dropped** —
which is what makes disabling a plugin a real operation instead of a restart.

## Effects — the single most important boundary

A plugin **proposes**; the core **performs**
([`effect.rs`](../../crates/plugin-api/src/effect.rs)). `Effect` has three variants today:
`Money(MoneyCommand)`, `Event(PendingEvent)`, `Job(JobSpec)`; `Effects` preserves order because
money effects are not commutative. The applier
([`crates/plugin-host/src/apply.rs`](../../crates/plugin-host/src/apply.rs)) enforces, in order:
capability check on **every** effect before **any** is applied; application inside the caller's
transaction; order preserved. It deliberately never talks to a payment gateway — a `MoneyCommand`
that must reach Stripe becomes a ledger entry plus a job row. Details in
[ledger-and-money-path.md](ledger-and-money-path.md).

## Gate / Filter / Fact

Research 21/25 design three hook kinds with three registration signatures, so a listener
physically cannot be attached to the wrong kind:

| Kind | Timing | May refuse? | May mutate? |
|---|---|---|---|
| **Filter** | pre-commit, ordered, first | no | yes |
| **Gate** | pre-commit, ordered, before `BEGIN`, bounded budget, fail-closed on money | **yes, with a reason** | no |
| **Fact** | post-commit, via outbox → dispatcher | no | no |

A Gate is not a subscriber — "subscribe to `bid.placed`" is structurally too late to refuse a bid.
**In code today:** `Capability::Gate` and `Contribution::Gate` exist
([`registry.rs`](../../crates/plugin-api/src/registry.rs)); Filters and Facts as registration
kinds do not yet (Facts exist operationally as outbox events). `crates/plugins/risk` is the named
future Gate user (D10 wash-trade linkage, D4 agent caps).

## D70 — plugin-owned migrations, one ordered runner

**Plugins own their migrations; the host owns the order.** A plugin that cannot create its own
tables is not removable, and removability is the property the tier system exists to protect.

As built: a plugin declares a `MigrationSet` ([`migration.rs`](../../crates/plugin-api/src/migration.rs))
owning schema `p_{id}`; [`crates/db/src/migrate.rs`](../../crates/db/src/migrate.rs) applies each
set under a Postgres **session-level advisory lock** (concurrent k8s replicas serialise instead of
racing), stores each applied migration's SQL with a **checksum**, and fails the run naming the
file if an applied migration changed. Versions must be strictly ascending. Compiling a plugin out
means its set simply is not applied — which a single shared set could not do.

Two hard-won corollaries ([`crates/db/migrations/README.md`](../../crates/db/migrations/README.md)):

- **An applied migration is immutable — including its comments.** sqlx checksums the whole file;
  "fixing" a stale `$10` in a comment turns every database test red. A number in an
  applied migration is stale by design; corrections belong somewhere mutable.
- **`CORE_MIGRATIONS` is a hand-written registry, not a directory scan**
  ([`crates/db/src/outbox.rs`](../../crates/db/src/outbox.rs)). A `.sql` file not registered there
  is never applied, *silently*. A guard test fails naming any unregistered
  file, and cross-checks the registered count against the directory.

## D71 — the named exception

A contract crate that cannot name the types it passes is not a contract, so D71 permits
`ever-now-plugin-api` to depend on `ever-now-core` **and `ever-now-ledger`**, recorded as an explicit
exception in the tier checker — because a rule with one documented hole is still enforceable,
while a relaxed rule is not. Any further exception is a spec change, not a checker edit.

**State today:** the exception is ruled but **not yet materialised**. `crates/plugin-api` depends
only on `ever-now-core`, and [`tools/check-crate-tiers.mjs`](../../tools/check-crate-tiers.mjs)
carries no allowlist — its self-test currently *expects* a `plugin-api → ever-now-ledger` edge to
fail. Whoever adds the dependency must add the named exception (with its reason) and extend the
self-test to prove an *unlisted* upward edge still fails.

## Enforcement — `tools/check-crate-tiers.mjs`

Reads the tier map from the section comments in `Cargo.toml`'s members list (no second list to
drift) and each crate's own manifest, then fails on: an **upward edge**, a **plugin sibling
edge**, or a **cycle** among same-tier edges. Run with `--self-test` to prove it can fail — the
checker exists so the rule is not "claimed in four documents and enforced in none".
`tools/check-core-purity.mjs` separately guards T0's third-party purity (no sqlx/axum/tokio in
`ever-now-core`).

## The frontend half, and zero bytes

The design (D21.1) is one manifest describing **both halves** of a plugin — a
Rust crate under `crates/plugins/` and a TypeScript package under `packages/plugins/` — with a
disabled plugin shipping **zero bytes** to the browser and never breaking the boot. In code today:
the Rust manifest exists as above; the frontend contract is the `@ever-now/plugin-contract` stub
(`definePlugin, routes, slots, islands, topics, flags` per its description) with
`@ever-now/plugin-hello` as the reference package. The **backend** zero-cost claim is tested:
`crates/api/src/plugins.rs` carries a standing test that a build with **no plugins** still starts,
and that stopping the host withdraws every contributed surface. The frontend zero-byte proof
arrives with build-time composition in `@ever-now/plugin-host`.

## A plugin that talks to a seller's own system — the Gauzy connector (spec 041)

`crates/plugins/gauzy` (`ever-now-plugin-gauzy`, T4) writes each seller's sold time into the
seller's own Gauzy: one feed per workspace, or per account without one (D125). It is the first
plugin whose outbound calls reach a system the SELLER owns, so it is built to the strictest version
of every rule above:

- **Its HTTP client is its own crate, below it.** `crates/clients/gauzy` (`ever-now-gauzy-client`) is a
  T1 crate with no `ever-now-*` dependency at all — Ever Ops is meant to reuse it — and carries the
  in-process fake Gauzy (feature `fake`) every test writes to.
- **It reads no other plugin's tables.** It consumes committed outbox rows (`time.slot_ended`,
  `escrow.resolved`, `time.slot_cancelled`, and `usage.accepted` once Feature 039 publishes it),
  marked one by one in `p_gauzy.seen`; the slot behind an event comes from the auction plugin's
  store through a `SlotLookup` the worker — the composition root — implements.
- **Off is a real state.** Without `EVER_NOW_GAUZY=1` the plugin registers its schema and nothing else:
  no route is mounted and the worker runs no loop. On without `EVER_NOW_GAUZY_SECRET_KEY`, it is
  dormant: its routes answer, connecting is refused with a sentence naming the key, and nothing is
  written.

### Runbook: switching it on, and connecting a production Gauzy

1. Generate the sealing key once per environment (`openssl rand -base64 32`) and set it as
   `EVER_NOW_GAUZY_SECRET_KEY` on BOTH the API and the worker, beside `EVER_NOW_GAUZY=1`. A malformed value
   stops the boot. To rotate it, set the new key and keep the old one as
   `EVER_NOW_GAUZY_SECRET_KEY_PREVIOUS` until every credential has been used once (each is re-sealed
   under the new key on its next use). A credential no key opens sets its connection
   `needs_credentials` and mails the workspace's owner; it never stops the other sellers' writes.
2. A seller connects in the console (`/dashboard/workspace` for a workspace's owner or admin,
   `/dashboard/settings` for a seller without a workspace) with the refresh token of a dedicated
   connector user in their Gauzy organisation. The test call spends that token (Gauzy rotates it;
   the form says so), so a refused connect needs a fresh one. It also
   needs `ALLOW_MANUAL_TIME`, `ALLOW_MODIFY_TIME`, `ALLOW_DELETE_TIME` and
   `CHANGE_SELECTED_EMPLOYEE` (logging time for the mapped employees) on that user's role. The URL
   must be `https` to a public address; private, loopback and link-local addresses are refused, on
   the URL and on every connection, and redirects are not followed. `EVER_NOW_GAUZY_ALLOW_LOOPBACK=1`
   (plain `http` to loopback, for the fake Gauzy) is a development door: both binaries refuse it
   unless the payment rail they composed is the in-memory fake (`EVER_NOW_RAIL=fake` with
   `EVER_NOW_DEMO_MODE=1` — the demo flag alone is not enough, since a real rail ignores it), and the
   API also unless it binds loopback.
3. **Connecting a production Gauzy is an operator action** (spec 041 FR-013, D125).
   Builds, tests and stage runs write only to the fake Gauzy or to a stage or test tenant; nobody
   points a test, a script or a stage deployment at a production Gauzy.
4. **The console reads Gauzy too, not only the worker.** The mapping picker lists the
   organisation's employees through the stored connection (`GET …/gauzy/employees`, `employees.rs`).
   That read refreshes the connector user's token like the writer does, so its refresh runs under
   the same per-connection planner lock (taken without waiting: while the writer holds it the read
   answers `409 gauzy_busy` and the console falls back to a typed employee id) and seals the token
   Gauzy rotated to on that one database connection before the lock goes; the listing itself holds
   neither. The read runs as a task of its own, so a page that stops waiting cannot cancel it between
   the rotation and the seal, and at most four run at once per API process (`409 gauzy_busy` past
   that). Access tokens — the API's and the worker's — are kept only for the URL, tenant,
   organisation and credential generation they were issued for, so a reconnect to another Gauzy
   never receives the old organisation's token. A token Gauzy refuses there sets the connection
   `needs_credentials` and mails the workspace's owner, exactly as a refusal in the writer does.

## Sources

- [`crates/plugin-api/src/`](../../crates/plugin-api/src/lib.rs) — the contract: `lib.rs`, `manifest.rs`, `effect.rs`, `registry.rs`, `migration.rs`
- [`crates/plugin-host/src/`](../../crates/plugin-host/src/lib.rs) — registry, lifecycle, `apply.rs`
- [`crates/db/src/migrate.rs`](../../crates/db/src/migrate.rs), [`crates/db/migrations/README.md`](../../crates/db/migrations/README.md), [`crates/db/src/outbox.rs`](../../crates/db/src/outbox.rs)
- [`tools/check-crate-tiers.mjs`](../../tools/check-crate-tiers.mjs), [`tools/check-core-purity.mjs`](../../tools/check-core-purity.mjs)
