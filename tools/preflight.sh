#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Everything CI runs, in one command, failing on the first problem.
#
# This exists because of a repeated, specific mistake: running the checks and the commit as
# separate shell statements, so a failing check printed while the commit proceeded anyway. Twice.
# A gate that is observed but not enforced is not a gate — so the checks live here, `set -e` makes
# the first failure fatal, and the pre-push hook calls this rather than trusting anyone's memory.
set -euo pipefail
cd "$(dirname "$0")/.."

fail() { printf '\n\033[31m✗ preflight failed at: %s\033[0m\n' "$1" >&2; exit 1; }
step() { printf '\n\033[36m▸ %s\033[0m\n' "$1"; }
warn() { printf '\033[33m%s\033[0m\n' "$1"; }
bad()  { printf '\033[31m%s\033[0m\n' "$1" >&2; }

# Find a database before running the tests, rather than letting them skip themselves.
#
# The pre-push hook runs in its own shell with none of an interactive session's exports, so a
# script relying on them would report "preflight passed" while every Postgres-backed test
# quietly skipped. That is the same failure the tests themselves guard against, one level up: a
# gate that cannot see the thing it is gating.
#
# The default is `ever_now_test`, NOT the dev database `ever_now`: the dev database usually has a live
# API (outbox dispatcher) and worker (job claimer) attached, and a suite sharing their database
# fails nondeterministically — rows get dispatched and jobs get claimed under the tests' feet.
# The e2e suite has its own `ever_now_e2e` for the same reason.
if [ -z "${DATABASE_URL:-}" ]; then
  CANDIDATE="postgres://ever_now:ever_now@localhost:${POSTGRES_PORT:-55440}/ever_now_test"
  if docker exec ever-now-dev-pg pg_isready -U ever_now >/dev/null 2>&1; then
    docker exec ever-now-dev-pg psql -U ever_now -d ever_now -Atc \
      "SELECT 1 FROM pg_database WHERE datname='ever_now_test'" 2>/dev/null | grep -q 1 ||
      docker exec ever-now-dev-pg psql -U ever_now -d ever_now -c "CREATE DATABASE ever_now_test OWNER ever_now" >/dev/null
    export DATABASE_URL="$CANDIDATE"
    warn "! DATABASE_URL was unset; using ever_now_test on the local container at ${POSTGRES_PORT:-55440}"
  fi
fi

step "rustfmt";     cargo fmt --all --check                                || fail "rustfmt (run: cargo fmt --all)"
step "clippy";      cargo clippy --workspace --all-targets -- -D warnings  || fail "clippy"
step "cargo test";  cargo test --workspace --quiet                         || fail "cargo test"
# The API with the assistant COMPILED OUT (AGENTS §2: a plugin can be removed and the product still
# boots). The two steps above build the default feature set only, so the `not(feature = "assistant")`
# half of `crates/api/src/plugins.rs` — the composition that has no `p_assistant` schema, no plugin
# and no handle — was compiled by nothing and could rot unseen. `stripe` stays on because it is the
# deployed image's other default and is not what this build is about.
step "api without the assistant"; cargo clippy -p ever-now-api --no-default-features --features stripe --lib --bins --tests -- -D warnings && cargo test -p ever-now-api --no-default-features --features stripe --lib --quiet plugins:: || fail "api without the assistant (the build that compiles the assistant plugin out no longer builds, lints or boots)"
step "licences";    cargo deny check licenses bans sources                  || fail "cargo deny (licence/ban/source policy)"
# Does every first-party source file say it is Apache-2.0, in its own first comment block? Files
# travel without LICENSE — Ever Ops copies whole crates (D121 §5) — so the line in each file is the
# statement that survives the copy (spec 035 FR-004/FR-005). Applied migrations are excluded by a
# frozen list, because sqlx checksums the whole file (D70) and a header would change an applied
# checksum. Self-test first: a file without the line must fail and an applied migration without it
# must pass, or the check proves nothing.
step "spdx self-test"; node tools/check-spdx.mjs --self-test                || fail "spdx self-test (the checker itself is broken)"
step "spdx"; node tools/check-spdx.mjs                                      || fail "spdx (a first-party source file or a new migration lacks SPDX-License-Identifier: Apache-2.0 — the message names the line to add)"
# The JavaScript half of the licence gate, which constitution II claimed existed and did not (spec
# 035 FR-006). Same allow-list as deny.toml — the self-test reads deny.toml and fails if the two
# drift — and per-package exceptions with a reason. The self-test needs nothing installed (a planted
# GPL-3.0 dependency must fail); the gate itself reads installed manifests, so it runs below, with
# the other checks that need node_modules.
step "js licences self-test"; node tools/check-js-licences.mjs --self-test || fail "js-licences self-test (the gate itself is broken, or its allow-list drifted from deny.toml)"
# Do the files that state our licence still say Apache-2.0, and nothing that contradicts it (spec 035
# A3)? "Proprietary / closed source" wording comes back the cheap way — a paragraph restored
# from an old branch — so its absence is gated. Also pins LICENSE to the apache.org text and every
# package.json and Cargo.toml to Apache-2.0. Self-test first: a planted "Proprietary" line must fail.
step "licence wording self-test"; node tools/check-licence-wording.mjs --self-test || fail "licence-wording self-test (the checker itself is broken)"
step "licence wording"; node tools/check-licence-wording.mjs                || fail "licence wording (a licence statement contradicts Apache-2.0, LICENSE was edited, or a manifest lost its licence — D121)"
# Every ruling id cited anywhere (`D26`, `D74 §2.22`) has an entry in docs/decisions/rulings.md.
step "rulings self-test"; node tools/check-rulings.mjs --self-test         || fail "rulings self-test (the checker itself is broken)"
step "rulings"; node tools/check-rulings.mjs                               || fail "rulings (a cited ruling id has no entry in docs/decisions/rulings.md)"
# The notices generator runs inside the image builds (spec 035 FR-012), which CI only does on a push
# to an environment branch — so a broken generator would surface after the merge, as a failed image.
# Its self-test (a planted cargo graph and node_modules: dev crates left out, NOTICE carried, texts
# deduplicated, output order-independent) runs here instead, on every push.
step "third-party notices self-test"; node tools/gen-third-party-notices.mjs --self-test || fail "third-party-notices self-test (the generator the Dockerfiles run is broken)"
step "crate tiers"; node tools/check-crate-tiers.mjs                        || fail "crate tiers (an upward edge, a plugin sibling, or a cycle)"
step "tier self-test"; node tools/check-crate-tiers.mjs --self-test         || fail "tier self-test (the checker itself is broken)"
step "core purity"; node tools/check-core-purity.mjs                       || fail "core purity"
step "purity self-test"; node tools/check-core-purity.mjs --self-test      || fail "purity self-test (the checker itself is broken)"
step "kind not ranked"; node tools/check-kind-not-ranked.mjs                || fail "kind not ranked (D50)"
step "kind guard self-test"; node tools/check-kind-not-ranked.mjs --self-test || fail "kind guard self-test (the checker itself is broken)"
# A migration file that nothing includes is invisible on every machine whose database already has
# the columns — which is everybody's — and takes down the write path on the first fresh one. It
# happened to `profiles/20260905160000_seller_access.sql`: the file landed, the `Migration { … }`
# entry did not, and `PUT /v1/my/profile` answered 503 `column "access_endpoint" does not exist`
# on any database created after that commit.
step "workflow shape"; node tools/check-workflow-shape.mjs               || fail "workflow shape (an empty mapping key makes GitHub refuse the file — the run then fails with NO jobs and no diagnostics — or a job a fork pull request can start reaches a repository secret or a non-GitHub-hosted runner, spec 035 A4)"
step "test id shape"; node tools/check-test-id-shape.mjs               || fail "test id shape (a counter ADDED to a clock is not unique — it surfaces as an idempotency failure in an unrelated assertion)"
step "migrations registered self-test"; node tools/check-migrations-registered.mjs --self-test || fail "migrations-registered self-test (the checker itself is broken)"
step "migrations registered"; node tools/check-migrations-registered.mjs    || fail "migrations registered (a migration file is never applied, so a fresh database is missing its schema)"
# The self-host quick start (`docker compose --profile app up`) must boot: a service that picks the
# fake rail without EVER_NOW_DEMO_MODE=1 refuses at boot and restarts forever, and nothing in CI boots
# the compose file to notice. An API block without the flag is exactly that.
step "compose demo posture self-test"; node tools/check-compose-demo-posture.mjs --self-test || fail "compose-demo-posture self-test (the checker itself is broken)"
step "compose demo posture"; node tools/check-compose-demo-posture.mjs   || fail "compose demo posture (a docker-compose service sets EVER_NOW_RAIL without the EVER_NOW_DEMO_MODE it needs to boot)"
# A design corpus kept outside this repository, if one sits beside the MAIN checkout (or at
# `EVER_NOW_DOCS_DIR`). With no corpus at all the checker prints a loud "NOT a pass" banner and
# still exits 0, which is the one case you must read the output for; CI has none.
step "doc drift"; node tools/check-doc-drift.mjs                            || fail "doc drift (a design doc names code that does not exist)"
# 🔑 THIS REPO'S OWN design docs, which the step above has never once opened.
#
# `docs/product/` holds fourteen documents that name crates, modules and functions — the exact
# thing this checker exists to catch — and they were invisible to it: the resolution above points
# at the SIBLING CORPUS, so a repo with a corpus beside it checked the corpus and a repo without
# one checked nothing and printed a banner. Either way the fourteen documents in this tree went
# unread, in CI too, where they are the only ones present.
#
# A second invocation rather than a widened default, because the two sets answer different
# questions and must fail separately: the corpus is the design record and may legitimately be
# ahead of the code, while these ship IN the repo and describe what it does today.
step "doc drift (this repo)"; EVER_NOW_DOCS_DIR="$(pwd)/docs/product" node tools/check-doc-drift.mjs || fail "doc drift in docs/product (a design doc in THIS repo names code that does not exist)"
step "doc drift self-test"; node tools/check-doc-drift.mjs --self-test      || fail "doc drift self-test (the checker itself is broken)"
# Does any file that serves bytes name a public origin as a literal? When the public origin
# changes, every hard-coded host keeps writing the old one out, so every canonical, every sitemap
# and /docs/mcp's instruction to agents points at somebody else's site. Nothing 404s and no test
# goes red, which is precisely why it needs a gate rather than a note. Self-test first: it
# plants each forbidden shape AND a correct control, because a scanner that walks zero files
# reports green forever.
step "canonical origin self-test"; node tools/check-canonical-origin.mjs --self-test || fail "canonical-origin self-test (the checker itself is broken)"
step "canonical origin"; node tools/check-canonical-origin.mjs             || fail "canonical origin (a file that serves bytes hard-codes a public host instead of reading EVER_NOW_WEB_URL)"
# Does any page say "(D34)" or "(spec 003 US4.2)" to a reader? A ruling id means nothing to a reader, so a
# citation that escapes into a rendered string is a sentence that stops making sense at the exact
# point it was trying hardest to be trusted — and it was live above the bid button. Comments may
# cite anything; that is where 900 of these correctly live, and the checker knows the difference.
step "reader copy self-test"; node tools/check-reader-copy.mjs --self-test  || fail "reader copy self-test (the checker itself is broken)"
step "reader copy"; node tools/check-reader-copy.mjs                        || fail "reader copy (a rendered string cites an internal ruling or spec id)"
# Does any page call an operated agent by another company's two-word product name? The category is
# "operated agents" and the mark is the label "Ops", read as "Operated". Self-test
# first: it plants a dirty fixture tree beside clean files and must get exactly the dirty ones back.
step "managed-agent copy self-test"; node tools/check-managed-agent-copy.mjs --self-test || fail "managed-agent copy self-test (the checker itself is broken)"
step "managed-agent copy"; node tools/check-managed-agent-copy.mjs          || fail "managed-agent copy (a rendered string names operated agents by a brand that is ruled out — say \"operated\")"
# Only the self-test: the check itself needs a Playwright report, which exists after an e2e run and
# not in a fresh tree. CI runs the real check right after the suite; preflight proves it can fail.
step "e2e-run self-test"; node tools/check-e2e-run.mjs --self-test          || fail "e2e-run self-test (the checker itself is broken)"
# Only the self-test, for the same reason: the measurement itself needs a seeded stack and forty
# minutes. This proves the rollover diagnosis the harness prints can still tell a corpus that is a
# day behind from one that is merely empty — the sentence a reader gets instead of an hour — and,
# against a fake cpu.stat, that a sample the job was CPU-throttled during is retaken once and a
# quiet one never is.
step "measure self-test"; node tools/measure.mjs --self-test                || fail "measure self-test (the rollover diagnosis or the contended-sample rule is broken)"
# Only the self-test, and never the check: the live OpenRouter check costs money, needs a key of its
# own and shares the moderation screen's upstream rate pool (D104 constraint 4), so it refuses to run
# when CI is set and nothing in this script starts it. The self-test uses no network and no key. It
# proves the guards on that paid run still hold: the opt-in and CI refusals, the refusal of the
# moderation key and of an account balance that cannot absorb the ceiling, the zero-retention
# filters on every request, a served host or model that fails the run, Luna's 429 cap, the audio
# gate read just before each call, the spend ceiling, and that no key reaches output.
step "openrouter live-check self-test"; node tools/openrouter-live-check.mjs --self-test || fail "openrouter live-check self-test (a guard on the paid live check is broken)"
step "Feature 024 D89"; node --test tests/architecture/feature024-d89.test.mjs tests/release/feature024-evidence.test.mjs || fail "Feature 024 D89/evidence controls"
step "Feature 024 D89 absence"; node tools/check-feature024-d89.mjs         || fail "Feature 024 D89 absence inventory"
# The roster files `ever-now-admin import-roster` reads (spec 045): every committed roster against
# deploy/rosters/roster.schema.json, with broken copies that must be refused. The import's own rules
# are held by `cargo test` above (`crates/api/src/roster.rs`).
step "rosters"; node --test tests/rosters/roster-schema.test.mjs        || fail "rosters (a committed roster disagrees with its schema)"
# Spec 007's package gate, which nothing ran. It requires `.specify/specs/007-identity-magic-link/` to
# be a generated byte copy of the canonical package (only research.md's `](../../docs/` link depth
# differs), and it goes red whenever canonical edits land without the copy. To regenerate, copy every file
# of `specs/007-identity-magic-link/` over its mirror path, rewriting `](../../docs/` to `](../../../docs/`
# in research.md and nothing else. It has no --self-test flag: its known-bad discovery omission, fixture
# polarity and evidence-mutation controls run inside every invocation and fail the run when one misses.
step "007 package"; node specs/007-identity-magic-link/tools/validate-package.mjs >/dev/null || fail "007 package (the .specify mirror drifted from the canonical package, or an id, fixture, link or OpenAPI split disagrees)"
# Feature 016's four public-discovery schemas against their own fixtures — eleven of which are
# deliberately invalid and pin a named product rule each. It needs `ajv` from the root
# package.json; a validator no script runs is a validator nobody knows is broken. Self-test first,
# for the usual reason: the script's loop over an empty examples directory would otherwise print
# success.
step "016 contracts self-test"; node specs/016-public-marketplace-discovery/contracts/validate-contracts.cjs --self-test || fail "016 contract self-test (the validator itself is broken)"
step "016 contracts"; node specs/016-public-marketplace-discovery/contracts/validate-contracts.cjs || fail "016 contracts (a public-discovery schema or one of its named fixtures disagrees)"
# The webhook event catalogue's schemas (spec 033): every `contracts/events/<type>.v<n>.schema.json`
# strict-compiles, every recorded and negative fixture gets the verdict its name states, every
# version is a superset of the one before it, and /docs/api names every type at its newest version.
# Self-test first: a recorded fixture with a required field deleted, an unknown sale type, a money
# field as text and a v2 that dropped a v1 field must each be caught. The rows the product actually
# writes are validated against the same files by `cargo test` above (`event_catalogue.rs`).
step "event schemas self-test"; node contracts/events/validate-events.cjs --self-test || fail "event-schema self-test (the validator itself is broken)"
step "event schemas"; node contracts/events/validate-events.cjs           || fail "event schemas (a webhook event schema, fixture, version superset or /docs/api catalogue row disagrees)"
# Feature 021's package gate, added with its reconciliation against rulings D104–D109.
# Beyond schemas and fixtures it re-runs the two greps D105 names (so guest chat or an
# every-reader shell cannot drift back in), closes FR/SC/T/CK ids across the maps, and checks that
# every ruling the package reconciles is cited. Self-test first, for the usual reason.
step "021 package self-test"; node specs/021-assistant-conversation-voice/contracts/validate-contracts.cjs --self-test || fail "021 package self-test (the validator itself is broken)"
step "021 package"; node specs/021-assistant-conversation-voice/contracts/validate-contracts.cjs || fail "021 package (a schema, fixture, id, D105 grep, ruling citation or OpenAPI reference disagrees)"
# Feature 015's stored appeal-evidence record, as D109 revised it. D109 lifted D87's upload ban for
# dispute evidence, and its binding constraint 4 says the specs enforcing that ban are revised, not
# switched off: the schema now admits a server-issued Feature 027 upload id and must go on refusing a
# client-supplied storage locator (a locator field, or a key or URL in `upload_id`), inline bytes, a
# "verified" label on the record, a file or a link, and link content fetched, stored or scanned. The
# verifier ships with that revision, and unless something runs it, it documents the rule instead
# of enforcing it — a D87 "no files" clause put back into the schema, or an `object_key` let back into
# a file reference, would stay green. Self-test first: it derives every rule from the schema (each
# `const`, `enum`, `pattern`, bound, `maxItems`, `uniqueItems` and closed object), deletes them one at
# a time, and fails unless a named fixture catches each deletion, so neither a verifier that stopped
# reading fixtures nor a schema rule nobody pinned can pass. Not claimed: `type`, `required`, `format`
# and string lengths.
step "015 appeal evidence self-test"; node specs/015-purchased-time-fulfilment-recovery-reputation/contracts/verify-appeal-evidence.mjs --self-test || fail "015 appeal-evidence self-test (the verifier is broken, a schema rule has no fixture that catches its removal, or the real schema no longer verifies)"
step "015 appeal evidence"; node specs/015-purchased-time-fulfilment-recovery-reputation/contracts/verify-appeal-evidence.mjs || fail "015 appeal evidence (the stored-record schema disagrees with a named fixture — D109: files by server-issued upload id only; no locator, bytes, verified label, or fetched, stored or scanned link content)"
# Spec 010's traceability gate (FR/SC/task/checklist/OQ closure, the reviewed task-identity digest,
# OpenAPI operation ids, and the D110 genesis section with its settled-open postures). It was run by
# hand and by nobody else, so the ID-swap and posture controls inside it only fired when someone
# remembered. It has no `--self-test` flag and needs none: those mutation controls run inside every
# invocation and fail the run when one of them misses, so this single step is both halves.
step "010 trace"; node specs/010-durable-payment-rail/tools/validate-trace.mjs || fail "010 trace (a spec 010 id, trace row, task identity, OpenAPI contract or genesis gate drifted — see the TRACE_ERROR lines)"

# The TypeScript side is skipped when dependencies are absent, and says so loudly — a silent skip
# would let a broken frontend through a green preflight.
if [ -d node_modules ]; then
  step "js licences"; node tools/check-js-licences.mjs || fail "js licences (a JavaScript dependency is outside the MIT/Apache-2.0 policy and no exception names it — constitution II)"
  step "image modules"; node tools/check-image-modules.mjs || fail "image modules (a server entrypoint imports a file its Dockerfile does not COPY — the image will build and then CrashLoopBackOff at boot)"
  step "biome";     pnpm exec biome check .   || fail "biome"
  step "typecheck"; pnpm turbo run typecheck  || fail "typecheck"
  # Frontend unit tests. They also build the live patcher, which fails if it exceeds its 2 KB
  # gzipped budget — so the size budget is enforced here rather than merely documented.
  step "web tests"; pnpm turbo run test      || fail "web tests (or the live-patcher size budget)"
  # Whether every built stylesheet still fits under the ceiling `serve.mjs` inlines below. Over
  # it, the server silently leaves a render-blocking <link> on every page — which is exactly how
  # the dev-toolbar CSS switched inlining off site-wide, undetected, until a Lighthouse trace was
  # read by hand. `--if-built` because preflight does not build the web app: with no `dist` the
  # checker prints a loud banner and exits 0, and CI (which does build) runs it without the flag.
  step "css inline self-test"; node tools/check-css-inline.mjs --self-test   || fail "css inline self-test (the checker itself is broken)"
  step "css inline"; node tools/check-css-inline.mjs --if-built              || fail "css inline (a stylesheet is over the inline ceiling — first paint now waits on a CSS request)"
else
  warn "! skipping TypeScript checks: node_modules is absent (run: pnpm install)"
fi

if [ -z "${DATABASE_URL:-}" ]; then
  bad "✗ No database was reachable, so every Postgres-backed test SKIPPED itself."
  bad "  That is not a pass. Start one with:  just db"
  bad "  Set EVER_NOW_ALLOW_NO_DB=1 to accept a partial run deliberately."
  [ -n "${EVER_NOW_ALLOW_NO_DB:-}" ] || exit 1
fi

printf '\n\033[32m✓ preflight passed\033[0m\n'
# 🔑 …and say what that does NOT cover, because "every local gate is green" is a sentence people
# act on. An API change without its UI half — a clock gate on `confirm_release` while the dashboard
# still offers the control it refuses — passes every step of this script; only the Playwright
# suite (`e2e/dashboard.spec.ts`) sees it, and this script does not run that suite.
#
# Not added to this script: the suite needs a web build and three processes, and three minutes on
# every push is a different bargain from the twenty seconds above. Naming the gap costs nothing.
printf '\033[2m  (this does NOT run the Playwright suite — %s. CI runs it on every PR\n' \
  "$(ls apps/web/e2e/*.spec.ts 2>/dev/null | wc -l | tr -d ' ') spec files, ~3 min plus a web build"
printf '   and on every push to develop/stage/main. Locally: pnpm --filter @ever-now/web build && pnpm --filter @ever-now/web e2e)\033[0m\n'
