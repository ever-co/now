# Testing and verification

## 🛑 The four postures — read this before judging any test result

**A test result on this repository is meaningless until you know which of these four ran it.**

| Posture | CI job | What runs it | Database | Proof it ran |
|---|---|---|---|---|
| **Guest** | `end-to-end` | `apps/web/playwright.config.ts`, debug binaries | its own | `tools/check-e2e-run.mjs` |
| **Launch** (`EVER_NOW_REQUIRE_AUTH=1`) | `end-to-end (launch posture)` | the same config, **release** binaries | a separate one | `tools/check-e2e-run.mjs` |
| **Checkout against Stripe TEST** | `checkout against Stripe TEST` | `apps/web/playwright.checkout.config.ts`, on ports 8892/8893 | `ever_now_e2e_checkout` | `tools/check-e2e-run.mjs` |
| **Staff desk** | `end-to-end (staff desk)` | `apps/admin`'s own suite | its own | its own `check-e2e-run.mjs` invocation |

Three properties of that table are load-bearing and are easy to get wrong:

- **The guest posture does not mean what its name says.** D77 closed it: `EVER_NOW_REQUIRE_AUTH`
  defaults shut and refuses to boot on any value but `1`, so there is no reachable deployment with
  an open guest door, and the `end-to-end` job runs the *same* posture as `end-to-end (launch
  posture)`. The two differ where it counts — **debug binaries and its own database** here,
  **release binaries and a separate database** there — so one is the fast run and the other the
  shipping-artefact run. The guest specs assert the **refusal**.
- **The definition of done names only the first two.** Evidence that lives in the checkout or
  staff-desk posture — the money specs and the moderation desk — cannot honestly say "green in
  both postures". `playwright.config.ts` sets `testIgnore: "checkout/**"` **deliberately**: those
  specs need a real Stripe rail and a stack the guest/launch setup never boots. The honest phrasing
  is "green in the checkout posture".
- **`tools/check-e2e-run.mjs` is what makes any of these a proof.** It asserts the suite executed
  every test it listed and refuses a report containing skips. A green Playwright run without it is
  compatible with having run nothing.

**A completed green run of record on `develop` HEAD is the prerequisite for every
definition-of-done claim.** Do not attribute a green result to a commit whose own run was
cancelled or never completed, and do not merge over red CI.

## The rule that governs all the others: absence needs a control

Constitution principle VII: **any test whose claim is "X does not happen" must be
run once with X deliberately re-enabled, and it must go red.** A passing test that cannot fail is
a false statement about the system, recorded in CI. Every guard in this repo has its control, and
when you add a guard you add its control and say in the commit what you broke to prove it fires.

The repo's reference examples, worth copying:

| Guard | Its control |
|---|---|
| `coalesce::records_of_facts_are_never_collapsed` ([`crates/realtime/src/coalesce.rs`](../../crates/realtime/src/coalesce.rs)) | The known-good case proving collapse *can* happen when permitted |
| [`apps/web/tools/check-runtime-free.mjs`](../../apps/web/tools/check-runtime-free.mjs) | Fetches a hydrating route **first, deliberately** — if the runtime cannot be found where it must be, the pass would be meaningless and the check says so |
| [`tools/check-kind-not-ranked.mjs`](../../tools/check-kind-not-ranked.mjs) `--self-test` | Proves the D50 guard still catches a violation |
| [`tools/check-crate-tiers.mjs`](../../tools/check-crate-tiers.mjs) `--self-test` | Synthetic workspaces with a known upward edge, a plugin sibling and a cycle — each must fail |
| The workspace lints | A temporary `unwrap()` and a temporary `unbounded_channel()` must both go red (AGENTS.md §5) |
| The ledger regression tests | Controls reproduce each defect **in its balancing form** — a balanced wrong entry is what slips through, so an obviously-broken control would prove nothing ([ledger-and-money-path.md](ledger-and-money-path.md#money-path-invariants)) |

A cousin rule from the same family: `check-kind-not-ranked.mjs` enforces its ruling and no more
(it allows `kind` in a `WHERE`, which D54's board segmentation legitimately needs) — a guard stricter than its ruling eventually blocks a legitimate decision,
and the pressure is then to delete it rather than correct it.

## Real Postgres, never SQLite

Tests run against **real Postgres** (AGENTS.md §5, constitution VII). A SQLite-backed check hides
Postgres-only behaviour, and three such behaviours are load-bearing here: advisory locks (the
migration runner), `FOR UPDATE SKIP LOCKED` (the job queue), and transactional DDL. This has
burned other projects before; it is a rule, not a preference.

## Measurement discipline — the 100k corpus (D24)

**A measurement taken against an empty database is not a measurement**, and a performance claim
that does not name its corpus is not a claim. The seeder ([`crates/db/src/seed.rs`](../../crates/db/src/seed.rs),
`ever-now-admin seed`) generates ~100k profiles, ~250k rank claims across ~5k tags, ~500k bids, with a
**power-law distribution** (uniform data hides exactly the hot-partition problems real markets
create) and a deterministic RNG so a regression is attributable.

[`tools/measure.mjs`](../../tools/measure.mjs) **seeds first, always**: an
ordinary `cargo test --workspace` runs the scale test, which truncates and re-seeds a tiny corpus
— so any measurement taken afterwards describes a database nobody intended. The script prints the
corpus alongside every number; current numbers live in
[`docs/measurements/latest.json`](../measurements/latest.json). `just scale` builds the corpus and
measures the board queries against it. D50's amendment to D24 adds the missing axis: the seeder
generates *inventory*, and a **cadence scenario** (configurable closes/second, concurrent with the
synchronised daily close) is still to be built — the close *rate*, not the row count, is what
saturates the money path.

## Property tests on the auction (spec 003 — verification plan)

The engine is a pure decision over `(auction state, bid, clock, policy)` returning `Effects`
(FR-1), so its rules are testable exhaustively without I/O. The spec's plan pairs every claim with
a control that must fail, and the coverage exists:

- **Highest bid wins, over arbitrary sequences**: `engine.rs::highest_valid_bid_leads_and_releases_are_exact`
  is a `proptest` over random bid sequences — the surviving leader is the highest bid that cleared
  its moment's minimum, and every displaced leader was released exactly what it was charged.
- **Lanes, close and ratchet**: `engine.rs::lanes_follow_d1`, `::a_close_with_a_leader_captures_and_settles`,
  `rounds.rs::outbid_then_close_settles_the_winner_and_ratchets`.
- **Disputes and refusal**: `rounds.rs::a_dispute_freezes_and_an_upheld_one_refunds_the_charge`,
  `::a_refusal_outside_the_window_is_refused_and_inside_it_is_not`.
- **Concurrency and retry**: `integration-tests/tests/concurrent_idempotency_race.rs` and
  `conflicting_idempotent_replay.rs`. `rounds.rs::a_close_racing_a_bid_leaves_one_consistent_state` is the
  no-double-win case, and it asserts on the winner's **pending-hold balance being zero** rather
  than on a status string.

## `tools/preflight.sh` — everything CI runs, one command

The pre-push hook (`just hooks` installs it; `just preflight` runs it). It exists because a commit
must never proceed past a failing check, which separate shell statements allow.

The sequence is the file itself: rustfmt, clippy (`-D warnings`), `cargo test --workspace`, the API
built without the assistant, the licence gates (`cargo deny`, SPDX, JavaScript licences, licence
wording, third-party notices), the rulings register, the structure guards (crate tiers, core
purity, kind-not-ranked, migrations registered, compose demo posture), the doc guards (doc drift,
canonical origin, reader copy, managed-agent copy), the e2e-run and measure self-tests, the D89
controls, and the spec-specific contract checks — each guard after its own self-test. When
`node_modules` exists it continues with image modules, biome, typecheck, the web tests (which also
build the live bundles and enforce their budgets) and the css-inline check. Every step came from a
specific failure, named in the guard inventory below. Two worth knowing by name before you push:

- **`check-image-modules.mjs`** — a server entrypoint importing a file its Dockerfile does not
  `COPY`. That is not a lint: such an image builds green and then crash-loops at boot, and nothing
  else in the pipeline catches it.
- **`check-e2e-run.mjs --self-test`** — the checker that proves a Playwright report ran everything
  it listed. Its self-test runs in preflight even though the suite itself does not, because a
  broken prover is worse than no prover.

Its sharpest behaviour: **it hunts for a database before running tests** rather than letting
Postgres-backed tests skip themselves, and if none was reachable it **fails the run** — "that is
not a pass" — unless `EVER_NOW_ALLOW_NO_DB=1` accepts a partial run deliberately. A silent skip on
the money path makes a green run meaningless.

## The CI guard inventory

[`.github/workflows/ci.yml`](../../.github/workflows/ci.yml) runs eight jobs:

| Job | What it is |
|---|---|
| `gates` | The whole preflight, above. Everything else `needs:` it |
| `Feature 024 D89 evidence` | Proves the D89 **absence** controls and collects same-SHA evidence, validated against a full expected manifest. A NOT-A-FEATURE stays not-a-feature |
| `Feature 018 contracts and release evidence` | Spec 018's contract checks and its release evidence |
| `end-to-end` | The guest-named posture (see the four-posture table) |
| `end-to-end (launch posture)` | `EVER_NOW_REQUIRE_AUTH=1`, release binaries |
| `end-to-end (staff desk)` | `apps/admin`, its own database, its own run-proof |
| `checkout against Stripe TEST` | The real-rail gate. `EVER_NOW_REQUIRE_STRIPE=1` makes a missing key **fatal inside the job**; job-level `if:` cannot read `secrets`, so the presence of the keys is decided once in a step and every later step reads that answer |
| `performance` | `tools/measure.mjs` against the seeded corpus, artefact uploaded |

The guards, and what each one holds:

| Guard | Holds |
|---|---|
| [`tools/check-crate-tiers.mjs`](../../tools/check-crate-tiers.mjs) | No upward crate edge, no plugin-sibling edge, no cycle (constitution I) — tier map parsed from `Cargo.toml`'s own comments |
| [`tools/check-core-purity.mjs`](../../tools/check-core-purity.mjs) | `ever-now-core` stays free of sqlx/axum/tokio |
| [`tools/check-kind-not-ranked.mjs`](../../tools/check-kind-not-ranked.mjs) | D50: `kind` never decides what a seller may sell — no `kind` in a money-path `WHERE`/`ORDER BY`, while disclosure still selects it |
| [`tools/check-doc-drift.mjs`](../../tools/check-doc-drift.mjs) | Design docs may not name code that does not exist, such as a crate or a `MoneyCommand` variant nobody wrote. Resolves the corpus beside the **main checkout** (or `EVER_NOW_DOCS_DIR`), because `../product` from a worktree does not exist; with no corpus it prints a loud **NOTHING WAS CHECKED** banner instead of passing quietly |
| Migration registry guard test ([`crates/db/src/outbox.rs`](../../crates/db/src/outbox.rs)) | Every `.sql` file in `crates/db/migrations/` is registered in the hand-written `CORE_MIGRATIONS` — an unregistered file is never applied, silently |
| `cargo deny` ([`deny.toml`](../../deny.toml)) | D21.3 licence policy, bans, sources |
| `apps/web/src/routes-runtime.test.ts`, `docs.spec.ts`, `home-and-daily.spec.ts` + `build-live.mjs` | Runtime-free routes stay runtime-free; each live bundle stays under its budget |
| [`tools/check-css-inline.mjs`](../../tools/check-css-inline.mjs) | Every BUILT stylesheet stays under the ceiling `serve.mjs` inlines below. Over it the server silently leaves a render-blocking `<link>` on every page, which nothing else fails on. Applies the server's own rule, imported from [`apps/web/css-inline.mjs`](../../apps/web/css-inline.mjs) rather than a second copy of the number; a missing build is a failure, not a quiet skip (`--if-built` for callers that run before a build) |
| Standing plugin tests ([`crates/api/src/plugins.rs`](../../crates/api/src/plugins.rs)) | A build with no plugins still starts; stopping withdraws every surface |
| [`tools/check-migrations-registered.mjs`](../../tools/check-migrations-registered.mjs) | Every `.sql` under `crates/db/migrations/` is in `CORE_MIGRATIONS` — an unregistered file is never applied, so a fresh database is silently missing its schema |
| [`tools/check-compose-demo-posture.mjs`](../../tools/check-compose-demo-posture.mjs) | Every `docker-compose.yml` service that sets `EVER_NOW_RAIL` carries `EVER_NOW_DEMO_MODE` beside it, defaulting to `1` when the rail defaults to `fake`; without it the self-host quick start (`docker compose --profile app up`) refuses to boot the API. In preflight, self-test first |
| [`tools/check-reader-copy.mjs`](../../tools/check-reader-copy.mjs) | No rendered string cites an internal ruling or spec id at a reader. "D79" and "spec 003" are our vocabulary, not a buyer's |
| [`tools/check-e2e-run.mjs`](../../tools/check-e2e-run.mjs) | A Playwright report executed **every test it listed**, with no skips. This is what turns a green suite into evidence; without it a green run is compatible with having run nothing |
| [`tools/check-image-modules.mjs`](../../tools/check-image-modules.mjs) | A server entrypoint may not import a file its Dockerfile does not `COPY` — the image builds green and then CrashLoopBackOffs at boot (see preflight, above) |
| [`tools/check-feature024-d89.mjs`](../../tools/check-feature024-d89.mjs) + `tests/architecture/feature024-d89.test.mjs` | D89's removals stay removed: metered settlement and partial-use refunds are NOT-A-FEATURE, and this guard keeps them so. The files of a minute pool (D123) are listed with how often they use the words |
| `apps/web/e2e/a11y.spec.ts` | **The axe-core gate** (D74 §2.18, D69), on WCAG tags only — axe's "best-practice" rules churn between releases and a gate that flakes gets deleted. It carries its own control: an assertion that the scan actually reached axe, without which the scan is a formality |

Not built: nextest profiles, Lighthouse CI as a PR gate, migration-safety and OpenAPI-drift
gates, trivy, and a `ci-all-green` aggregator that treats `skipped` as failure.

## Migrations are immutable — including their comments

As [`crates/db/migrations/README.md`](../../crates/db/migrations/README.md) records, sqlx
checksums the whole file, so editing a *comment* in an applied migration turns every database
test red. A number in an applied migration is stale
by design; genuinely wrong schema gets a *new* migration; restore edited files with
`git checkout`, never by making the database accept them.

The database tests only notice an edit on a database that ran the file before it, and CI's are
created fresh. So every migration's checksum is committed in
[`crates/api/migrations.lock`](../../crates/api/migrations.lock), and
`crates/api/tests/migration_lock.rs` fails the normal test run with "an applied migration was
edited: add a new migration instead" when a line's checksum changes or its migration disappears. A
new migration adds its line with
`EVER_NOW_WRITE_MIGRATION_LOCK=1 cargo test -p ever-now-api --test migration_lock`, which only adds.
Without it, a sweep that changes one comment line in an applied migration builds an image that
crash-loops on any database that ran the file before.

## Known gaps, stated honestly

- **E2E is mandatory on money and trust flows (D23)** — claim→rank, bid→outbid→refund,
  buy-now→win→payout, moderation gate, auth. Covered: **auth**, **claim→rank**
  (`claim-flow.spec.ts`, `rank-claims.spec.ts`), **bid→outbid→refund** (`outbid-rebid.spec.ts`,
  and against real Stripe TEST in the checkout posture) and **buy-now→win→payout** (checkout
  posture). **The moderation gate has no browser spec on the public app**;
  `apps/admin/e2e/queues.spec.ts` covers the desk in a *different* posture.
- **`apps/web/tools/check-runtime-free.mjs` is invoked by nothing** — not `tools/preflight.sh`,
  not `ci.yml`, not `measure.mjs`, not the justfile. The runtime-free property is held by the unit
  test and the e2e specs in the table above, which use the same matcher; the tool itself is
  documentation until something calls it.
- **A cross-binary flake**: `ever-now-integration-tests --test outbox_to_subscriber` can fail
  under `cargo test --workspace` — test binaries run in parallel against one database and nothing
  coordinates seeding across binaries. **Capture the failure text before re-running**
  ([ledger-and-money-path.md](ledger-and-money-path.md#known-gaps)).

## Live verification — the criterion no test satisfies

The definition of done's sixth criterion is *"observed on dev through the gate"*. It is not a test
posture; it is a person (or an agent) performing the stated check on a running environment and
writing down what they saw.

**The gate control is part of the check.** Where an environment sits behind an authentication gate,
a live observation is only evidence if the same request without credentials is refused — quoting a
`200` without having tried the `401` proves the page is public, not that you were authenticated.

**An empty market verifies nothing.** With no tags, `/v1/tags` returns `{"tags":[],"total":0}` and
most checks have nothing to observe. Populating a market
([demo-market-seeding.md](demo-market-seeding.md)) is therefore a *verification* task before it is
a product one, and many checks then need one real Stripe TEST purchase driven end to end.

Two traps:

- **A green CI run and a running image are different facts.** Attribute a live observation to the
  **digest actually serving the request**, not to `develop` HEAD. An environment can look alive
  because a previous ReplicaSet's pod was never scaled down while the new one crash-loops.
- **A live probe can be right about the deployment and wrong about the code.** When a live result
  contradicts the source, say which commit the *host* is running before concluding anything about
  the tree.

## Sources

- [`tools/preflight.sh`](../../tools/preflight.sh); [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml); the `tools/check-*.mjs` guards and their `--self-test` modes
- [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — principles V, VII; [`AGENTS.md`](../../AGENTS.md) §5
- [`.specify/specs/003-auction-engine/spec.md`](../../.specify/specs/003-auction-engine/spec.md) — the verification plan
