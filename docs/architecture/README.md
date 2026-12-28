# Ever Now — architecture documentation

This set is the distilled engineering picture of the Ever Now monorepo: what the system is, why it is
shaped this way, and where each claim is enforced. It is written for the next builder — human or
agent — who needs the architecture in one place.

## The hierarchy of truth

1. **The product rulings** — cited by id (`D21`, `D70`, …). They supersede everything, including
   this set.
2. **The code** — `crates/` and `packages/` are the ground truth for *what exists*. Where a design
   document describes something the code does not contain, these pages describe the code and note
   the divergence.
3. [`AGENTS.md`](../../AGENTS.md) (the repo law) and the
   [constitution](../../.specify/memory/constitution.md) (v2.0.2, seven-plus principles) — the
   binding rules, each traceable to a ruling.

## The set

| Doc | What it covers |
|---|---|
| [overview.md](overview.md) | The system shape: tiers, the core-vs-plugin cut line, the Effects inversion, one domain, self-host posture |
| [stack-and-licensing.md](stack-and-licensing.md) | The ruled stack; MIT/Apache-2.0-only; D63 (code reuse), D67 (async-stripe), D69 (MPL tooling) |
| [plugin-system.md](plugin-system.md) | The plugin contract, capabilities, Effects, the host, plugin-owned migrations (D70), the named exception (D71), the tier checker |
| [backend-crates.md](backend-crates.md) | The actual crate map, one paragraph per crate, stubs labelled as stubs |
| [ledger-and-money-path.md](ledger-and-money-path.md) | The double-entry hash-chained ledger, idempotency claims, `MoneyCommand` → postings, the write ceiling, the money-path invariants |
| [payments-rail.md](payments-rail.md) | The `PaymentRail` contract (D30/D66/D67): the trait, its `MoneyCommand` mapping, per-entity Stripe config, the fake rail, the webhook design, what is stubbed |
| [checkout-and-webhooks.md](checkout-and-webhooks.md) | The one checkout entry (D83 Payment Element, hosted fallback), the signed Stripe webhook as account/booking authority, instrument + payee persistence, `EVER_NOW_RAIL=stripe` wiring, capture/release/refund/transfer in the worker, Connect Express, the TEST-mode gate (D81) |
| [agent-genesis.md](agent-genesis.md) | **A design, not built:** D110's answer to where an agent's first caps are typed. Three secrets that never substitute for one another, exactly two cap writers (the paying browser, the signed-in console), the claim states, the threat model, the D64 design and exception request, the open gates, and a requirement-to-test table |
| [seller-kind-and-disclosure.md](seller-kind-and-disclosure.md) | What a seller IS (D54/D62): the one precedence — declaration, then the board they first ranked on, then nothing — the four surfaces that must agree, why an unresolved kind is silent rather than `Person`, and the write-once rule plus the audited staff door that can correct it |
| [realtime.md](realtime.md) | Outbox → dispatcher → hub → SSE; committed-only delivery, bounded fan-out, honest lag, coalescing; WebSockets, deliberately unbuilt |
| [notifications.md](notifications.md) | Mail off the same outbox: the N1–N25 catalogue and what is enabled, the two dedupe markers (row vs fact), the rule that a money sentence is a function of a rail fact, the money flag as a catalogue field, and D86's contact exchange, relay and no-ULID rule |
| [frontend.md](frontend.md) | SolidJS, runtime-free routes, the ~1 KB live patcher, D20 data-layer rule, D64/D65, the measured Lighthouse numbers |
| [ui-shell-and-theme.md](ui-shell-and-theme.md) | The design tokens (light/dark, the pin), the three-zone shell on desktop and mobile, the component vocabulary, per-page changes, the two shell scripts and their budgets, the a11y approach, the test and measure commands |
| [trust-and-operations.md](trust-and-operations.md) | D82 capability scopes and their audit, D97/D99 staff 2FA, D85's strict-hold moderation gate over OpenRouter, and the `now-admin.ever.co` application — **a design, not a description of built code** |
| [testing-and-verification.md](testing-and-verification.md) | Controls for absence assertions, real Postgres, the 100k corpus, property tests, `preflight.sh`, the CI guard inventory |
| [demo-market-seeding.md](demo-market-seeding.md) | `ever-now-admin seed-demo`: making a non-production environment look like a market, why it refuses production, and why it must be rerun daily |
| [roster-import.md](roster-import.md) | `ever-now-admin import-roster`: listing a provider's sellers from a file as staff — what it writes, what it never does, and what is left for the provider's owner |
| [staging-commands.md](staging-commands.md) | `ever-now-admin staging take-over` and `staging mint-credential`: a workspace owner's acts, done by staff on dev and stage, where no workspace has an owner — what each writes, the Stripe test payee, and why both refuse production |
| [devops-and-deploy.md](devops-and-deploy.md) | Self-host, container images and the GitOps deploy path, three environments, CI gates, observability |
| [monorepo-guide.md](monorepo-guide.md) | Tree layout, naming, the Spec Kit flow, `justfile`, where docs live, the definition of done |

## Reading order

- **New to the project:** [overview.md](overview.md) → [plugin-system.md](plugin-system.md) →
  [backend-crates.md](backend-crates.md), then whichever area you are touching.
- **Touching money:** [ledger-and-money-path.md](ledger-and-money-path.md) first, its
  invariants in full, then [testing-and-verification.md](testing-and-verification.md).
- **Touching a page:** [frontend.md](frontend.md) and [realtime.md](realtime.md) together — the
  live patcher and the stream are two halves of one design (D64).
- **Deploying anything:** [devops-and-deploy.md](devops-and-deploy.md).

## Conventions used throughout

- **Rulings are cited by ID** (`D21`, `D70`, …).
- **Code is cited by repo-relative path** (`crates/ledger/src/lib.rs`). If a path in this set does
  not exist, the set has drifted — fix the doc, not the code.
- **Stubs are labelled.** Much of the workspace is deliberately scaffolded-empty (the workspace
  compiles green before behaviour lands). A crate described here as a stub contains a doc header
  and nothing else; treating a stub as built is exactly the "honesty in the artefact" failure
  constitution principle X forbids.
- Every page ends with a **Sources** section. Claims without a source line do not belong in this
  set.

## Status

Built and verified: the ledger (idempotent, control-tested, `platform_entity` + rail on every
entry, currency match enforced by the database), outbox → hub → SSE with coalescing, the
`MoneyCommand` → postings mapping, the auction engine, escrow and the rank lane, the board API and
web board against the 100k corpus, the checkout and the signed webhook, rail execution in the
worker, the live patcher, runtime-free routes, and the CI guard suite. Specified but **not built**:
the WebSocket transport. Each page says what in its own area is built and what is not.

## Sources

- [`AGENTS.md`](../../AGENTS.md) — the repo law
- [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — v2.0.2
- [`docs/product/overview.md`](../product/overview.md) — the product-side companion to this set
