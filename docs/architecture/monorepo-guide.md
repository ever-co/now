# Monorepo guide

## The tree, as it actually is

```text
ever_now/
├── AGENTS.md                # the repo law; CLAUDE.md is a pointer to it
├── Cargo.toml               # Rust workspace — tier map lives in its members comments
├── crates/                  # backend (see backend-crates.md)
│   ├── core/ test-utils/                    # T0
│   ├── plugin-api/ contracts/{payments,notifier,model-gateway,storage,moderation}/  # T1
│   ├── db/ auth/ ledger/ realtime/          # T2
│   ├── plugin-host/                         # T3
│   ├── plugins/<18 plugins>/                # T4 — no sibling edges, ever
│   ├── api/ worker/ cli/                    # T5 — composition root in api/
│   └── integration-tests/                   # T6
├── packages/                # frontend tiers: kit/ runtime/ contract/ sdk/ shell/ plugins/
├── apps/                    # web/ (built), admin/ (stub) — pnpm globs packages/*/* + apps/*
├── migrations/              # reserved, empty — core migrations live in crates/db/migrations/
├── docs/                    # architecture/ (this set) · product/ · measurements/ · decisions/
├── tools/                   # preflight.sh, measure.mjs, the check-*.mjs guards, git-hooks/
├── .specify/                # Spec Kit: memory/constitution.md · specs/001–004 · templates · workflows
├── justfile · deny.toml · clippy.toml · rustfmt.toml · rust-toolchain.toml
├── package.json · pnpm-workspace.yaml · turbo.json · biome.json · tsconfig.base.json
└── docker-compose.yml       # Postgres; the app images under the `app` profile (the self-host path)
```

Deliberate absences: there is **no `_unsorted/` in this repository, ever** — every file lands in
its final module (AGENTS.md §7). There is no per-repo `.deploy/` for
production — its manifests live in a separate GitOps repository; `deploy/` here holds the public
self-host story.

## Naming

- **Crates:** `ever-now-<name>`; plugin crates `ever-now-plugin-<id>`; contracts `ever-now-<name>-api`.
- **Packages:** `@ever-now/<name>` (e.g. `@ever-now/ui`, `@ever-now/plugin-hello`).
- **One plugin id, many derivations** (`crates/plugin-api/src/manifest.rs`): from `auction` come
  the crate `ever-now-plugin-auction`, the schema `p_auction`, the feature `plugin-auction`, the route
  prefix `/p/auction` and the topic namespace `auction:` — so a partial rename cannot
  half-succeed. Ids are `[a-z0-9-]`, ≤ 32 bytes, letter-first.
- **Workspace versioning:** everything is `0.1.0`, `publish = false`,
  `license = "Apache-2.0"` (D121; every crate inherits it and `cargo deny` checks that it does),
  edition 2024, `rust-version 1.98`. Every `package.json` says `"license": "Apache-2.0"` and keeps
  `"private": true`.
- **Licence lines:** every first-party source file starts with `SPDX-License-Identifier: Apache-2.0`
  (`tools/check-spdx.mjs`); an applied migration never gets one (D70).

## The Spec Kit flow (D22, constitution VI)

Work goes **spec → plan → tasks → code**, and a maintainer approves a specification before its
implementation begins. An ambiguous spec is a question for the maintainers, never a decision for the
implementer — no agent invents a product decision.

- [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — v2.0.2; every
  spec/plan/task is checked against it. Amendments require a ruling and a version bump.
- [`.specify/specs/`](../../.specify/specs/) — `001-static-routes-ship-no-hydration` (the
  runtime-free split, amended for D64/D65), `002-money-model-correction` (built,
  control-verified), `003-auction-engine` (**approved shape, not built** — the auction plugin is
  a stub), `004-realtime-every-page` (the server half of D64).
- A spec includes a **Plugin surface** section naming which plugin owns the change and which
  contracts it touches.

## `justfile` tasks

| Task | What it does |
|---|---|
| `just preflight` | Everything CI runs ([`tools/preflight.sh`](../../tools/preflight.sh)); the pre-push hook calls this |
| `just hooks` | `git config core.hooksPath tools/git-hooks` — install the pre-push hook for this clone |
| `just db` | Start the local Postgres (`docker compose up -d postgres`; port 55440, creds `ever_now:ever_now`) |
| `just scale` | Build the 100k+ corpus and measure the board queries against it (`EVER_NOW_SCALE=1 cargo test -p ever-now-db --test scale`) |
| `just measure` | Seed **first**, start the stack, assert the SSR contract, run Lighthouse ([`tools/measure.mjs`](../../tools/measure.mjs)) |
| `just ssr-check` | Assert the SSR contract against a running app ([`apps/web/ssr-check.mjs`](../../apps/web/ssr-check.mjs)) |
| `just deny` | `cargo deny check licenses bans sources` |
| `just fmt` | `cargo fmt` + biome format |

Local setup: `docker start ever-now-dev-pg`, export
`DATABASE_URL=postgres://ever_now:ever_now@localhost:55440/ever_now`, `pnpm install && cargo build
--workspace`, then `bash tools/preflight.sh`.

## Where docs live

| Kind | Where |
|---|---|
| Repo rules | [`AGENTS.md`](../../AGENTS.md); the constitution under `.specify/memory/` |
| Architecture | `docs/architecture/` — this set (derived; the rulings and the code win) |
| Product digest | [`docs/product/`](../product/overview.md) — overview, auctions, boards, money, agents, trust |
| Measurements | [`docs/measurements/`](../measurements/latest.json) — `latest.json` is the number a performance claim cites |
| Money-path invariants | [`ledger-and-money-path.md`](ledger-and-money-path.md#money-path-invariants) — each one held by a test with a control |
| Migration law | [`crates/db/migrations/README.md`](../../crates/db/migrations/README.md) — immutable once applied, comments included |

Doc drift is mechanically checked: [`tools/check-doc-drift.mjs`](../../tools/check-doc-drift.mjs)
fails when a design doc names code that does not exist.

**Where it looks for the corpus.** By default the checker resolves the corpus beside the **main
checkout** — `git rev-parse --git-common-dir`, then `../product` — and not beside the current
directory, so a worktree checks the same corpus its main checkout does. Set
**`EVER_NOW_DOCS_DIR`** to a directory of documents to override it — `docs/product` in this
repository, for example (CI, a second clone, a reviewer's layout). With no corpus reachable at all
the run is still not a failure — a code-only checkout is legitimate — but it prints a loud boxed banner saying **nothing was
checked**, rather than one grey line that reads like a pass.

## Definition of done (D23, constitution VII)

**Spec + docs + tests.** A unit of work — especially a plugin — is done only with its Spec Kit
spec, its documentation and its tests. **E2E is mandatory on money and trust flows**: claim →
rank; bid → outbid → refund; buy-now → win → payout; the moderation gate; authentication. Money
paths additionally get deterministic ledger tests, idempotency tests and concurrency tests
(double-bid, race-to-buy-now). A plugin without its spec, docs and tests is not done.

## Where a new plugin lands

1. **Spec first** — `.specify/specs/NNN-name/spec.md`, approved, with its Plugin surface
   section.
2. **Backend half:** `crates/plugins/<id>/` + one member line in `Cargo.toml` under the T4
   heading (the tier checker reads that heading) + one `host.add(...)` line in
   [`crates/api/src/plugins.rs`](../../crates/api/src/plugins.rs). The plugin declares its
   manifest, capabilities, services and its own `MigrationSet` owning `p_<id>` (D70). If it needs
   a new seam, the trait goes in a T1 `contracts/` crate — never in another plugin.
3. **Frontend half:** `packages/plugins/<id>/` implementing `@ever-now/plugin-contract`
   (`definePlugin`: routes, slots, islands, topics, flags). A disabled plugin ships zero bytes.
4. **Removal must stay a two-line diff** — that property is what the tier checker, the
   no-sibling rule and plugin-owned migrations all exist to protect; `crates/plugins/hello` is
   the permanent executable example.

## Sources

- [`Cargo.toml`](../../Cargo.toml), [`pnpm-workspace.yaml`](../../pnpm-workspace.yaml), [`turbo.json`](../../turbo.json), [`justfile`](../../justfile)
- [`AGENTS.md`](../../AGENTS.md) §4 (spec first), §7 (house style); [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — principles VI, VII, X
