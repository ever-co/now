# AGENTS.md — rules of engagement for this repository

Read this before touching anything. It applies to humans and agents equally.
`CLAUDE.md` is a pointer to this file.

## 1. What this repository is

Ever Now — the open market for time (`now.ever.co`). **Our own code is Apache-2.0** (ruling D121):
[`LICENSE`](LICENSE) is the Apache License 2.0, [`NOTICE`](NOTICE) carries the copyright line, and
every first-party source file starts with `SPDX-License-Identifier: Apache-2.0`
(`tools/check-spdx.mjs`). The name "Ever Now" is not licensed
([`TRADEMARKS.md`](TRADEMARKS.md)). Nothing is published to a registry (`publish = false`,
`"private": true`). One monorepo: Rust backend (`crates/`), TypeScript frontend (`packages/`,
`apps/`), one domain (no `app.` split).

## 2. The one architectural rule

**EVERYTHING IS A PLUGIN.** The core is the plugin host, identity, the money-ledger and event-bus
primitives, and the action layer. If a product decision could still change it, it is a plugin —
that explicitly includes the **auction engine**, ranks, profiles, tags, feedback, wallet,
payments, notifications, the model gateway, scheduling and moderation.

Concretely:

- Backend plugins are **100% Rust**; frontend plugins are **100% TypeScript**.
- **No crate depends upward** (see the tier comments in `Cargo.toml`), and **plugins never depend
  on each other** — they meet through contracts (`crates/contracts/*`) and through events.
  Same-tier edges between non-plugin crates are fine while the graph stays acyclic. All three are
  enforced in CI by `tools/check-crate-tiers.mjs`, not by review.
- Pages are plugins; many UI blocks are plugins, with a backend and a frontend half described by
  one manifest.
- A disabled plugin must ship **zero bytes** to the browser and must not break the boot.

## 3. Non-negotiables you cannot trade away

| | |
|---|---|
| **Licences** | Every **third-party** dependency must be **MIT or Apache-2.0**. No AGPL/GPL/SSPL/BSL/source-available anywhere in the product path. `cargo deny` enforces it for Rust and `tools/check-js-licences.mjs` for JavaScript, with the same allow-list; an exception names one package and its reason. **Our own code is Apache-2.0 (D121)** and every new source file carries the SPDX line — except a migration that is already applied, which is never edited (D70). Prefer the best existing OSS crate over writing our own; writing our own needs a stated reason. Never copy code from a project under another licence, or that you do not hold the rights to. |
| **Performance** | UI/UX is goal #1, measured performance goal #2. Lighthouse is gated at performance ≥ 98 and accessibility 100 on mobile and desktop (`tools/measure.mjs`) and targeted at 100; script and stylesheet byte budgets fail the build (`apps/web/tools/build-*.mjs`, `tools/check-css-inline.mjs`). A regression from 100 is investigated, not waved through. |
| **Real-time** | 🔴 **Every page is live (ruling D64 — hard requirement).** There are no static pages; a route shipping a frozen counter is a defect. **SSE** where the server only pushes (boards, counters, ranks), **`tokio-tungstenite` WebSockets** where the client also sends (bidding, chat) — same hub, transport chosen by direction. **Live ≠ hydrated:** server-render complete, then patch from the stream with a ~2 KB client; the framework runtime makes a page re-derivable on the client, which a read surface does not need. **Values patch in place; row order never moves under a pointer.** Fan-out is **coalesced and measured**, never assumed. **And:** every page works fully with the stream down (degrading to an honest *"as of {time}"*, never a stale number shown as current), and money actions never ride the stream. |
| **Money** | `i64` minor units in Postgres, `rust_decimal` for intermediate arithmetic, never `f64`. Domain change + ledger entry + outbox row commit in **one transaction** or not at all. `unwrap()` is denied by lint. |
| **Time is the only unit** | Ever Now sells **duration** and nothing else. No credits, no tokens, no counts (ruling **D31**). So: no `Unit` enum in the domain, no unit conversion, no unit column on a board. A price is money per unit of time. If you find yourself writing code that asks "which unit is this?", stop — the design has drifted. **And no validator reads `kind`** (ruling **D50**): it drives presets, ordering, copy and bot disclosure, never a refusal. The test is *no `kind` in `WHERE`/`ORDER BY`* — **not** "no `kind` in the query", because bot disclosure requires selecting it for display. |
| **Minimum sale & price precision** | **Minimum sale is $5** (ruling **D55**, revaluing D50's $10) — the floor sits on the **sale**, never on the rate: one round number for humans and agents alike, at every slot size, currency-dependent in implementation because the rail's minimum charge is a per-currency lookup. **The same $5 is the rank-entry price**, so the product has one number, not two. **Rates are quoted to at most 4 decimal places** (smallest expressible rate `$0.0001/hour`), and sellers pick from a fixed round ladder — **people from 15 minutes to a month** (rulings **D53**, **D50** §4), **agents from 6 minutes to a day** (D50 §5); every sale is a block, with no per-minute pricing or billing (D53 §2, **D89**) — unreachable options greyed out with their reason, never a computed minimum, because *if a seller-facing rule needs arithmetic to state, it is the wrong rule*. |
| **Self-host** | `docker compose up` = app + Postgres and nothing else required. Every other service is additive. |
| **Definition of done** | Spec (Spec Kit) + docs + tests. E2E is mandatory on money and trust flows. A plugin without its spec, docs and tests is not done. |

## 4. Before you write code

1. **Spec first.** `.specify/` holds the constitution, specs, plans and tasks. Features go
   spec → plan → tasks → code. The maintainers approve the spec before its build begins.
2. **Follow the rulings.** Specs and docs cite product rulings by id (`D31`), and
   [`docs/decisions/rulings.md`](docs/decisions/rulings.md) explains every id; a ruling supersedes
   every other document, this file included, where they conflict.
3. **Never invent a product decision.** If a spec is ambiguous, ask — do not choose and proceed.

## 5. Testing discipline

- Every absence assertion needs a **known-good control** — a test that proves the check can fail.
  The workspace lints ship with exactly such controls (a temporary `unwrap()` and a temporary
  `unbounded_channel()` must both fail).
- Money paths get deterministic ledger tests, idempotency tests and concurrency tests
  (double-bid, race-to-buy-now).
- Tests run against **real Postgres**, never SQLite — a SQLite-backed check hides Postgres-only
  bugs.

## 6. Branches and deployment

Pull requests target `develop`. Branches cascade `develop` → `stage` → `main`; never cherry-pick
across them. A push to an environment branch builds and publishes the images
(`.github/workflows/k8s-build.yml`); deploying them happens outside this repository, and nothing
here changes a running environment.

## 7. House style

- Match the surrounding code. Comments explain constraints the code cannot show — not what the
  next line does and not where the change came from.
- No `println!`/`eprintln!` in libraries (lint-denied); use `tracing`.
- Every file lands in its final module. There is **no `_unsorted/`** in this repository, ever.
