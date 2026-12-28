# Research: MVP verification and release evidence gates

## Decision 1 — Use root `specs/` as the canonical lifecycle path

**Decision**: New canonical feature lifecycles live at repository-root `specs/<number>-<name>/`.

**Rationale**: The installed Spec Kit script sets `SPECS_DIR="$REPO_ROOT/specs"` and its plan/task
templates reference that path. Current `.specify/specs/001..007` files are not discoverable by that
workflow and contain only `spec.md`.

**Alternative rejected**: Continue placing new work in `.specify/specs/`. This preserves the current
appearance but leaves feature creation, planning, task generation, and prerequisite checks split.

**Migration rule**: Preserve the seven old directories as historical/as-built inputs. Reconcile them
additively into canonical root features; do not fabricate historical approvals, plans, or tasks.

## Decision 2 — Evidence is immutable and exact-input bound

**Decision**: Evidence names source SHA, artifact digest, schema/migration hashes, configuration,
corpus, provider mode, test cardinalities, workflow/run, runner/tools, and UTC time.

**Rationale**: The checked-in `docs/measurements/latest.json` predates the audited source and has no
SHA/digest. Playwright can reuse existing build output. Either can be green while proving different code.

**Alternative rejected**: Treat the newest file or generic workflow conclusion as current proof.

## Decision 3 — Build once and make downstream jobs consume it

**Decision**: One clean release job creates the artifacts and manifest. E2E, scale, self-host, and
deployment consume those exact outputs.

**Rationale**: Rebuilding independently permits dependency, flag, and source drift; reusing local
debug output permits stale-code success.

**Alternative rejected**: Let every job compile or attach to whatever is present.

## Decision 4 — Separate internal ledger truth from provider truth

**Decision**: State evidence records internal postings/jobs and external provider references/status
as separate facts and reconciles them. Only real-provider lanes may claim capture/refund/payout.

**Rationale**: A balanced internal ledger proves accounting intent, not that a card network or payout
account moved funds. Provider ambiguity is a durable state, not permission to guess.

**Alternative rejected**: Infer external success from job enqueue or ledger vocabulary.

## Decision 5 — Full-corpus validation precedes performance measurement

**Decision**: The scale job fails before Lighthouse or load work when counts, deterministic seed, or
power-law distribution do not match the approved corpus.

**Rationale**: D24 explicitly invalidates empty/tiny measurements. Uniform counts can still hide the
hot partition that dominates market load.

**Open clarification**: D24 says 100k+ of every kind, including tags, but its adopted plan says about
5k tags. The present 5k implementation is not proof of the literal wording until it is decided.

## Decision 6 — Preserve raw data and gate only approved budgets

**Decision**: Reports retain raw plans/samples plus summaries. Binding performance/accessibility/byte
budgets fail CI. Unapproved fan-out, cadence, ledger, jobs, API, RSS, and image numbers are reported as
capacity characterization until ruled.

**Rationale**: Averages hide tails and stalls; invented thresholds convert research proposals into
product law.

## Decision 7 — Exact-success aggregation

**Decision**: The aggregate uses `if: always()` and requires every declared blocking result to equal
`success`. Mutation fixtures prove skip/cancel/absence cannot pass.

**Rationale**: Checking only for `failure` admits skipped and cancelled evidence.

## Decision 8 — Restore, not backup existence, is the recovery proof

**Decision**: A blocking recovery claim requires destination presence plus isolated restore,
migrations, domain/ledger validation, sampled journeys, and RPO/RTO.

**Rationale**: A scheduled job or backup object can exist while the payload, key, or restore procedure
is unusable.
