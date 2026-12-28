# Implementation Plan: Apache-2.0 now, and the self-host edition

**Spec**: [spec.md](spec.md)

**Input**: the spec, filed as **D121**; defaults OP-035-1, -2, -4 and -5 as written; `develop` as the baseline.

**Approval gate**: the spec is approved, so Part A is built now. **Merging Part A is the relicence
(FR-011, D121 §4)** — no task in this plan changes repository settings. Part B starts after Feature 034 and Feature 039 land (spec §Assumptions; D120, D123).

## Summary

**Part A (Stage 1, the licence).** Replace the proprietary `LICENSE` with the unmodified Apache
License 2.0; add `NOTICE` ("Copyright 2026 Ever Co. LTD and contributors", the trademark sentence, the bundled
third-party works) and `TRADEMARKS.md` (D73). Set `license = "Apache-2.0"` and the correct repository
in `Cargo.toml`, and `"license": "Apache-2.0"` in every `package.json`, keeping `publish = false` and
`"private": true`. Put `SPDX-License-Identifier: Apache-2.0` in the first comment block of every
first-party source file, never in an applied migration (D70), and gate it (`tools/check-spdx.mjs`).
Build the JS dependency licence gate the constitution already promised (`tools/check-js-licences.mjs`,
deny.toml's allow-list). Rewrite the "proprietary / closed source" wording everywhere it describes our
code and gate its absence (`tools/check-licence-wording.mjs`, A3). Refresh the provenance record
(FR-007). Add the release checks (FR-010): a full-history secret scan, a content review, a fork-PR
workflow gate (`tools/check-workflow-shape.mjs`, A4) and the provenance pointer. Ship `LICENSE`, `NOTICE` and generated third-party notices inside every image
(FR-012).

**Part B (Stage 2, the self-host edition)** is outlined in phase B below and planned in detail when it
starts.

## Technical Context

**Language/Version**: the pinned Rust workspace (no Rust code changes in Part A beyond a comment line
per file); Node ≥ 24 for the checkers (the notices generator also runs on Debian bookworm's Node 18
inside the Rust image build).

**Primary Dependencies**: none added. The checkers are plain Node with no packages, like every
`tools/check-*.mjs`; the secret scan uses gitleaks (MIT), run by hand, not added to the build.

**Storage**: none. **No migration is touched** — the 65 migrations on `develop` at the relicence are
excluded from the SPDX rule by a frozen list (D70).

**Testing**: every new checker has a `--self-test` with a dirty control and a clean control (spec
A1–A4); `cargo deny check licenses` with a known-bad control (the old licence identifier fails);
`cargo fmt --all --check`; biome; a web build before and after the headers (identical content-hashed
assets prove the CSS ceiling is untouched); a web image build proving the notices land in the image.

**Target Platform**: the repository (files, gates, docs) and the three container images.

**Performance Goals**: no byte reaches a browser. The SPDX comments are ordinary comments, which
esbuild and Vite's minifier drop: a build before and after must produce the same content-hashed
assets, and the inlined CSS stays under its ceiling unchanged.

**Constraints**: no secret value printed or committed (the scan report records
file, commit and rule only); never touch an applied migration; never change repository
settings; third-party allow-list unchanged (D21.3) — exceptions name one package with a reason.

**Scale/Scope**: ~700 files gain one comment line; ~20 manifests one field; four new tools; one
extended tool; ten documents reworded; three Dockerfiles.

## Constitution Check

*GATE: must pass before Part A merges, and again before Part B starts.*

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Part A touches no plugin's behaviour: licence files, comments, tools, docs, Dockerfiles. | PASS |
| II. Permissive licences | The principle's dependency rule is unchanged and now fully enforced: the JS gate it promised is built, with deny.toml's allow-list held level by a self-test. Its reason clause is reworded for D121 (PATCH 2.0.0 → 2.0.1). | PASS |
| III. Money path is privileged | Untouched. | PASS |
| IV. Real-time, never hydrated | Untouched; no byte added to any page (identical built assets). | PASS |
| V. Measured performance | Build before/after compared; CSS inline ceiling re-checked. | PASS |
| VI. Spec first, approved | Spec 035 approved (D121); this plan follows it. | PASS |
| VII. Done = spec + docs + tests | Every gate has a self-test with a control; docs ship in the same PR. | PASS |
| VIII. Self-hostable | Part A: unchanged. Part B is the self-host edition itself. | PASS |
| IX. One domain, one action layer | Untouched. | PASS |
| X. Honesty in the artefact | Closes a standing X defect (the constitution named a JS gate that did not exist); every checker prints what it excluded and why. | PASS |
| No invented decisions | Every open point uses its documented default (OP-035-1, -2, -4, -5). | PASS |

## Architecture (Part A)

```text
LICENSE (Apache-2.0, sha-pinned) ─┐
NOTICE ── TRADEMARKS.md           ├─► check-licence-wording.mjs  (A3 + FR-001/002/003)
Cargo.toml / package.json ────────┘
crates/ apps/ packages/ tools/ deploy/ ── SPDX line ─► check-spdx.mjs  (A1, FR-004/005)
                                          applied migrations: frozen exclusion list (D70)
Cargo.lock ──► cargo deny (our crates now checked too) ─┐ one allow-list
pnpm-lock.yaml + node_modules ──► check-js-licences.mjs ┘ (A2, FR-006; D69 dev-only proven)
.github/workflows ──► check-workflow-shape.mjs  (fork PR → no secret, no self-hosted runner; A4)
image build ──► gen-third-party-notices.mjs ──► /app/{LICENSE,NOTICE,THIRD-PARTY-NOTICES.txt} (FR-012)
history (all GitHub refs) ──► gitleaks (MIT) ──► .gitleaksignore (reviewed) ──► release check (FR-010)
```

All five tools are wired into `tools/preflight.sh` (self-tests always; the JS gate with the other
`node_modules` checks), which CI runs on every pull request.

## Project Structure

### Documentation (this feature)

```text
specs/035-apache-self-host/
├── spec.md          # approved (D121)
└── plan.md          # this file
docs/architecture/stack-and-licensing.md       # FR-007 provenance record; the two gates
```

### Source surfaces (Part A)

```text
LICENSE  NOTICE  TRADEMARKS.md  .gitleaksignore  .dockerignore
Cargo.toml  deny.toml  **/package.json
tools/check-spdx.mjs            (new)   tools/check-js-licences.mjs     (new)
tools/check-licence-wording.mjs (new)   tools/gen-third-party-notices.mjs (new)
tools/check-workflow-shape.mjs  (extended)   tools/preflight.sh (wired)
tools/sdk/generate.mjs, tools/gen-ts-packages.mjs, tools/gen-crate-stubs.sh (emit the licence)
deploy/docker/{rust,web,admin}/Dockerfile
apps/web/public/fonts/LICENSE-Geist.txt  apps/web/src/ui/LICENSE-Lucide.txt  (third-party notices that were missing)
AGENTS.md  CLAUDE.md  README.md  SECURITY.md  CONTRIBUTING.md  .specify/memory/constitution.md
docs/architecture/{README,overview,monorepo-guide,stack-and-licensing}.md
```

## Decisions taken inside the spec's room

1. **Applied migrations by frozen list, not by date or git history.** FR-004 asks for an explicit
   list; a list is also the only rule CI can evaluate without full history. A migration that fails
   the check on its pull request has not been applied anywhere shared, so it can still take the line.
2. **Our crates stop being skipped by `cargo deny`** (`private.ignore = false`): they are Apache-2.0
   now, inside the allow-list, so checking them turns "every crate inherits the licence" into a gate.
3. **Generated files carry the line from their generator** (`tools/sdk/generate.mjs`) rather than an
   exclusion; only tracked minified bundles are excluded.
4. **A file of ours that holds a permissively licensed third-party portion says so** in its SPDX
   line (`Apache-2.0 AND ISC AND MIT` for the Lucide-derived icon paths); an `OR` is refused.
5. **The JS gate reads licences from installed manifests**, because the lockfile does not record
   them; platform-specific and optional-only packages not installed on the running platform are
   listed, not failed (CI reads the Linux ones).
6. **Third-party notices are generated at image build time**, from the exact tree each image ships;
   a committed notices file would drift from the lockfile silently.
7. **The secret scan covers every ref GitHub holds**, `refs/pull/*` included (a mirror clone), because
   those become public with the repository.

## Phase B outline (Part B — the self-host edition; planned in detail when it starts)

- **B1 Configuration** — read every FR-014 key once at boot with a refusal in words; `.env.example`
  and `docs/self-host.md`; real rail without `EVER_NOW_PLATFORM_ENTITY` refuses to boot (D66).
- **B2 Brand and legal** — `EVER_NOW_BRAND_NAME`, `EVER_NOW_BRAND_LOGO_URL`, `EVER_NOW_STATEMENT_DESCRIPTOR`,
  `EVER_NOW_LEGAL_*` through header, mails, receipts, OG cards and JSON-LD (US5), including the footer's
  copyright line.
- **B3 Providers** — `EVER_NOW_NOTIFY_PROVIDER`, `EVER_NOW_MODERATION_PROVIDER`, `EVER_NOW_RESERVED_SLUGS_FILE`
  (add-only, D84), `EVER_NOW_SEED`.
- **B4 Fees** — `ever-now-admin fees set` appends effective-dated `fee_schedule` rows (D115); no fee keys.
- **B5 Bundle** — compose `app` profile + `.env.example`; Helm chart `deploy/helm/ever-now`;
  `selfhost-smoke` CI (fake rail, Stripe TEST when keyed, `kind` for the chart) (FR-016).
- **B6 Rendered-output scan** — FR-015 with a hard-coded `https://now.ever.co` fixture as the control.

## Rollout and rollback

- **Rollout:** merge Part A's PR to `develop` (the relicence, D121 §4); it cascades to `stage` and
  `main` with the usual promotion. The images built after the merge carry the notices.
- **Rollback:** revert the merge commit. Nothing in Part A changes runtime behaviour, data or
  configuration; no migration is involved. (Reverting would not un-grant the licence for copies
  already taken — Apache-2.0 is irrevocable for what was distributed under it.)

## Complexity Tracking

| Item | Why it is needed | Simpler alternative rejected because |
|---|---|---|
| Four new checkers | Each FR-005/006/A3/A4 gate needs a self-test that can fail | A one-off grep in CI proves nothing tomorrow and has no control |
| A lockfile reader in the JS gate | The production closure decides D69 (dev-only MPL) | `pnpm licenses list` varies by pnpm version and cannot prove dev-only |
| A notices stage in the Rust Dockerfile | `cargo metadata` and the crate sources exist only in the builder | Committing the file goes stale on every lockfile change |
