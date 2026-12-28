# Feature 035: Apache-2.0 now, and the self-host edition

**Status**: Approved. Two parts with different timing: **Part A — the licence** (it also lets Ever Ops copy Ever
Now crates), and **Part B — the self-host edition** (after Features 034 and 039). Merging Part A's build is the
relicence (FR-011). Defaults OP-035-1…5 are taken as written (OP-035-1: "Copyright 2026 Ever Co. LTD and
contributors").

**Rulings** ([register](../../docs/decisions/rulings.md)): **D121** — Ever Now is self-hostable under Apache-2.0, like Ever Ops; the self-host
configuration (domain, Stripe, mail, auth) and a deploy bundle are part of Ever Now; Ever Ops may share Ever Now
crates. D121 sets the licence wording of constitution II and `AGENTS.md` §1.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **MAINTAINER ACTION** (only a maintainer does it) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

### Licence before Part A

The following inventory records the starting point for Part A. For the current license,
package metadata and CI checks, see [the licensing guide](../../docs/architecture/stack-and-licensing.md).

- The licence is stated in `LICENSE`, `Cargo.toml`, `deny.toml`, `AGENTS.md`, constitution II, `README.md`,
  `SECURITY.md` and the architecture docs; every place says the same licence. No `package.json` declares one.
- `cargo deny` checks Rust dependencies: MIT, Apache-2.0 (+ LLVM exception), BSD-2/3, ISC, Zlib,
  Unicode-3.0, Unlicense, one CDLA exception (`webpki-roots`). JavaScript dependencies need the same gate.
- Code reused from Ever's own earlier code has the same copyright holder as this repository (D63).
- **Applied migrations are immutable** (D70: sqlx checksums the whole file, comments included), so no
  licence header may be added to an applied migration. CONFIRMED.

### Self-host, as built

These observations describe the baseline for Part B. The requirements below describe the
intended self-host edition. See [the Docker guide](../../deploy/docker/README.md) for current deployment steps.

- `docker-compose.yml`: `docker compose up` = Postgres; `--profile app` adds api + worker + web, built from
  `deploy/docker/*`, demo money posture (`EVER_NOW_RAIL=fake`, `EVER_NOW_DEMO_MODE=1`). No Helm chart. CONFIRMED.
- Configuration is environment variables; the full inventory read from the code is in FR-014. Defaults that
  bind an install to Ever Now's own deployment: `EVER_NOW_PLATFORM_ENTITY` falls back to `ever-technologies-ltd`
  (`crates/plugin-host/src/apply.rs` launch defaults); the legal pages name Ever Technologies
  (`apps/web/src/routes/tos.tsx`, `privacy.tsx`, `about.tsx`); 55 non-test source files mention `now.ever.co`.
  CONFIRMED.
- **Fees are configuration rows, not code** since D115 (spec 029): the core table
  `fee_schedule (side, currency, effective_from, threshold_minor, starter_bps, pro_bps, ruling)` seeded
  with D115's rows and read at boot (`crates/plugin-host/src/fees.rs`). **Instant payouts are free to the
  seller (D91 (c))** — there is no seller-paid rate to configure. CONFIRMED.
- The `notifications-novu` plugin is a 14-line stub; mail goes through `mail-resend` or the dev mail
  table. Moderation has a rule-based provider (`moderation-policy`) and an OpenRouter one
  (`moderation-ai`). Reserved slugs live in three copies (`crates/core/src/handle.rs`,
  `apps/web/src/reserved.ts`, `apps/web/serve.mjs`) kept level by a parity test. CONFIRMED.
- CI: `ci.yml` runs pull requests on GitHub-hosted runners; `k8s-build.yml` runs on pushes only, with
  runner labels from repository variables, and publishes images to `ghcr.io`. CONFIRMED.

## Scope and ownership

### Owned by Feature 035

- **Part A**: the Apache-2.0 licence of our own code, `NOTICE`, SPDX identifiers and their CI check, the
  JS dependency licence gate, the licence wording everywhere, the provenance record, the trademark notice,
  and the release-readiness checks.
- **Part B**: the configuration keys of a self-hosted install, the removal of hard-wired Ever Now / Ever
  defaults from the product path, the deploy bundle (compose and Helm), and the CI job that boots it and
  completes a purchase.

### Imported ownership

- **Feature 040** owns the trial-fee keys (`EVER_NOW_TRIAL_FEE_MINOR`, `EVER_NOW_TRIAL_MAX_MINUTES`,
  `EVER_NOW_TRIAL_VALIDITY_DAYS`); **Feature 039** owns `EVER_NOW_REFUND_REPORT_WAIT`; this feature lists them in the
  self-host table only.
- **Spec 012 / D81 / D112** own the legal texts; this feature makes their entity, URLs and names
  configurable, not their content.
- **Spec 016 FR-078** already makes `EVER_NOW_WEB_URL` the sole public-origin input; this feature extends the
  same discipline to every absolute URL and brand string.

### Out of scope

- Repository settings (MAINTAINER ACTION) and any change of copyright holder.
- Publishing crates to crates.io or packages to npm (`publish = false` and `"private": true` stay).
- A hosted multi-tenant edition; a managed upgrade service; Ever Ops's own self-host bundle.

## Rulings this spec cites or amends

| Ruling / text | What it says | This spec | Cites / amends |
|---|---|---|---|
| Constitution II, `AGENTS.md` §1 | The licence of our own code | Our code is Apache-2.0; the dependency rule is unchanged | **Amends** the wording — PRODUCT LAW (D121); constitution PATCH bump |
| Constitution II (as written) | `cargo deny` **and the JS licence gate** enforce it | The JS gate is built (it does not exist) | Cites; closes a constitution X defect |
| D63 | Ever's own earlier code may be reused; permission follows copyright ownership | Provenance re-checked and recorded at relicence time | Cites |
| D70 | Applied migrations are immutable | SPDX check excludes applied migrations | Cites |
| D73 | Trademark is retained | `NOTICE` and `TRADEMARKS.md` state Apache-2.0 grants no trademark rights; brand is configurable | Cites |
| D66 | The merchant of record is a variable; entity on every money row | No Ever entity default when the rail is real; stored entity per row unchanged | Cites |
| D115, D32 consequence 1 | Fees are configuration rows | Self-hosters change fees by appending effective-dated `fee_schedule` rows | Cites |
| D91 (c) | Instant payouts are free to the seller | No instant-payout rate key | Cites |
| D84, D96 §3 | Reserved categories 1–2 never releasable | A self-host slug file may only add | Cites |
| D13 | Novu hosted now, self-host later | A Novu provider key exists; built-in mail is the default | Cites |
| D85 | Moderation strict-hold | Self-host default is the rule-based provider with held items queued for the admin | Cites |
| Constitution VIII | `docker compose up` = app + Postgres; env vars with safe defaults | Kept and tested by CI | Cites |
| D121 | See header | Implemented here | PRODUCT LAW (D121) |

## User scenarios and acceptance

### User Story 1 — The repository is Apache-2.0 and says so everywhere (Priority: P1, Part A)

**Acceptance scenarios**:

1. **Given** the relicence change, **Then** `LICENSE` is the Apache License 2.0 text, `NOTICE` names the
   product and copyright line, `Cargo.toml` says `license = "Apache-2.0"` and the right repository, every
   `package.json` says `"license": "Apache-2.0"`, and GitHub detects Apache-2.0.
2. **Given** `tools/check-spdx.mjs`, **Then** it passes on the tree; **Given** a new `.rs` file without
   `SPDX-License-Identifier: Apache-2.0`, **Then** it fails (dirty control); **Given** an applied migration
   without the header, **Then** it is not required (exclusion control).
3. **Given** the JS licence gate, **Then** it passes on today's lockfile, and a fixture dependency under
   GPL-3.0 makes it fail.
4. **Given** `AGENTS.md`, the constitution, `README.md`, `SECURITY.md`, `CONTRIBUTING.md`, `deny.toml` and
   the architecture docs, **Then** none says "proprietary" or "closed source" about our code (a grep with
   an allow-list for history quotes), and the constitution's version is bumped.

### User Story 2 — Ever Ops can copy Ever Now crates (Priority: P1, Part A)

1. **Given** the relicence commit on `develop`, **Then** a crate copied into another Apache-2.0 repository
   carries its SPDX line and Ever Now's `NOTICE` lines, with no other permission needed.

### User Story 3 — A release is checked before it goes out (Priority: P1, Part A)

**Acceptance scenarios**:

1. **Given** the release checks (FR-010), **Then** it lists: a secret scan of the full history with zero
   unresolved findings, the content review of the tree, the workflow review (no fork pull request
   reaches a secret or a self-hosted runner), and the provenance record, each green.
2. **Given** a release, **Then** `SECURITY.md` names a public disclosure path and `CONTRIBUTING.md` states
   that contributions are accepted under Apache-2.0 (inbound = outbound).

### User Story 4 — A clean machine runs its own Ever Now (Priority: P2, Part B)

An operator on a clean VM copies `.env.example` to `.env`, sets their domain, Stripe TEST keys and entity,
mail sender, legal URLs and brand, and runs one command.

**Acceptance scenarios**:

1. **Given** only the bundle and a `.env` from the self-host table, **When** `docker compose --profile app
   up` runs, **Then** the instance boots, applies migrations, serves its own origin, sends a sign-in link
   from its own sender, and completes a purchase on Stripe TEST under its own entity, brand and legal URLs.
2. **Given** the built images, **Then** no `now.ever.co`, `Ever Technologies` or `ever-technologies-ltd`
   string reaches a page, a mail, a receipt or a JSON-LD node that configuration cannot override (a scan of
   rendered output with an allow-list; control: a fixture with a hard-coded `https://now.ever.co` link fails).
3. **Given** a new `fee_schedule` row with different rates, effective now, **Then** the next quote charges
   the new amount (control: a quote taken before the row's effective time keeps the old amount — booked
   fees are never re-priced, D115).
4. **Given** the Helm chart on a `kind` cluster in CI, **Then** the same purchase smoke passes.

### User Story 5 — A self-hoster's own brand and legal pages (Priority: P3, Part B)

1. **Given** `EVER_NOW_BRAND_NAME`, `EVER_NOW_BRAND_LOGO_URL`, `EVER_NOW_STATEMENT_DESCRIPTOR`, `EVER_NOW_LEGAL_*`, **Then**
   header, mails, receipts, OG cards and the card statement carry them; the stored entity on each money row
   is still the entity in force at the time (D66).

### Edge cases

- **Generated files and vendored data** (lockfiles, `include_str!` fixtures, SVG/PNG, JSON, Markdown) are
  outside the SPDX requirement; `LICENSE` covers them.
- **Files under `specs/` and `docs/`** are covered by `LICENSE` and need no header.
- **A self-host instance with the real Stripe rail and no entity** refuses to boot with a sentence naming
  `EVER_NOW_PLATFORM_ENTITY` (no silent Ever default).
- **A slug file that tries to un-reserve a category-1 or -2 slug** is refused at boot (D84, D96 §3).
- **No `EVER_NOW_TOTP_KEY`**: staff routes and workspace owner-only actions stay closed (fail closed), as today.

## Functional requirements

### Part A — licence (Stage 1)

- **FR-001** `LICENSE` MUST be replaced with the unmodified Apache License, Version 2.0 text; a `NOTICE` file
  MUST carry the product name, the copyright line (default "Copyright 2026 Ever Co. LTD and contributors", OP-035-1),
  the trademark sentence, and the attribution lines third-party code requires.
- **FR-002** `Cargo.toml` `[workspace.package]` MUST say `license = "Apache-2.0"` and `repository =
  "https://github.com/ever-co/now"`; `publish = false` stays; `deny.toml`'s comment is corrected and its
  third-party policy is unchanged.
- **FR-003** Every `package.json` in the workspace MUST declare `"license": "Apache-2.0"`; `"private": true`
  stays.
- **FR-004** Every first-party source file of type `.rs`, `.ts`, `.tsx`, `.js`, `.mjs`, `.cjs`, `.sh`, `.css`
  and every **new** `.sql` migration under `crates/`, `apps/`, `packages/`, `tools/` and `deploy/` MUST carry
  `SPDX-License-Identifier: Apache-2.0` in its first comment block. Applied migrations (D70), generated
  files and vendored fixtures are excluded by an explicit list.
- **FR-005** (PROPOSED) `tools/check-spdx.mjs` MUST enforce FR-004, list what it excluded and why, run in
  `tools/preflight.sh`, and have `--self-test` with a dirty fixture (a file without the line fails; an
  applied migration without it passes).
- **FR-006** (PROPOSED) A JS dependency licence gate MUST run in `tools/preflight.sh` over the pnpm lockfile
  with the same allow-list as `deny.toml` and per-package exceptions written with a reason; `--self-test`
  with a GPL fixture.
- **FR-007** The provenance of the code MUST be stated in
  `docs/architecture/stack-and-licensing.md`: that Ever's own earlier code is reused under D63, and every
  third-party work in the tree with its licence.
- **FR-008** The licence wording MUST change in `AGENTS.md` §1, constitution II (PATCH version bump citing the
  filed D121 ruling), `README.md`, `SECURITY.md`, `CONTRIBUTING.md`,
  `deny.toml` and the three architecture docs.
- **FR-009** `TRADEMARKS.md` MUST state that "Ever Now" and its marks are not licensed by Apache-2.0 (D73) and
  that a public self-hosted deployment uses its own name (`EVER_NOW_BRAND_NAME`).
- **FR-010** Each release MUST be checked first: (a) a secret scan of the full git history with a
  permissively licensed scanner, every finding resolved (a real secret is rotated, never only deleted from
  history); (b) a review of the tree for personal and customer data; (c) a workflow review: no workflow
  triggered by a fork pull request reaches a repository secret or a non-GitHub-hosted runner
  (`tools/check-workflow-shape.mjs` asserts it, with a dirty fixture); (d) the provenance of FR-007.
- **FR-011** Merging Part A's build PR is the relicence (D121). **MAINTAINER ACTION**: repository settings
  are changed by a maintainer.
- **FR-012** Distributed container images MUST include a generated third-party notices file (from the Rust
  and JS lockfiles) beside `LICENSE` and `NOTICE`, as Apache-2.0 §4 requires for redistributed
  dependencies that ship a NOTICE.

### Part B — self-host edition (Stage 2)

- **FR-013** Every key below MUST be read once at boot, validated with a refusal in words, and documented in
  `.env.example` and `docs/self-host.md`; "new" keys default as stated so that an unset key keeps today's
  hosted behaviour unless the row says otherwise.
- **FR-014** The self-host configuration table:

| Area | Keys | Today | Self-host default |
|---|---|---|---|
| Public origin | `EVER_NOW_WEB_URL`, `EVER_NOW_ADMIN_URL` | exist; default `http://127.0.0.1:8991` (`crates/core/src/web_origin.rs`) | required in production; every absolute URL, share-kit link, mail link, OAuth redirect and JSON-LD `url` derives from them (extends spec 016 FR-078) |
| Entity and rail | `EVER_NOW_PLATFORM_ENTITY`, `EVER_NOW_RAIL`, `STRIPE_SECRET_KEY`, `STRIPE_PUBLISHABLE_KEY`, `STRIPE_WEBHOOK_SECRET`, `STRIPE_CONNECT_WEBHOOK_SECRET`, `EVER_NOW_PAYMENTS_STRIPE_CONFIG`, `EVER_NOW_STRIPE_LIVE_MODE_ACK`, `EVER_NOW_LINKAGE_PEPPER` | exist; entity falls back to `ever-technologies-ltd` | rail `fake`; entity **required** whenever the rail is real — no Ever fallback |
| Storage | `EVER_NOW_STORAGE_DIR` / `EVER_NOW_STORAGE_FS_DIR`, `EVER_NOW_STORAGE_S3_{ENDPOINT,BUCKET,REGION,ACCESS_KEY_ID,SECRET_ACCESS_KEY,PATH_STYLE}` | exist | filesystem |
| Mail | `EVER_NOW_MAIL_PROVIDER`, `EVER_NOW_MAIL_FROM`, `RESEND_API_KEY`, `EVER_NOW_DEV_MAIL` | exist | dev mail table; a real provider requires `EVER_NOW_MAIL_FROM` |
| Notifications | `EVER_NOW_NOTIFY_PROVIDER`, `NOVU_API_KEY`, `NOVU_API_URL` | **new** (the Novu plugin is a stub) | built-in mail |
| Moderation | `EVER_NOW_MODERATION_PROVIDER` (**new**), `OPENROUTER_API_KEY`, `OPENROUTER_BASE_URL`, `EVER_NOW_MODERATION_ALLOW_ALL` | provider key new; the rest exist | rule-based `moderation-policy`; held items to the admin queue |
| Fees | **no environment keys** — `fee_schedule` rows (D115); a new CLI command `ever-now-admin fees set` appends an effective-dated row and never edits one | rows seeded with D115's values | D115's values |
| Trial (Feature 040) | `EVER_NOW_TRIAL_FEE_MINOR`, `EVER_NOW_TRIAL_MAX_MINUTES`, `EVER_NOW_TRIAL_VALIDITY_DAYS` | new, owned by Feature 040 | `900`, `240`, `30` |
| Reserved slugs | `EVER_NOW_RESERVED_SLUGS_FILE` | **new** | built-in list; the file only adds, read by all three copies; categories 1–2 never removable |
| Legal pages | `EVER_NOW_LEGAL_ENTITY_NAME`, `EVER_NOW_LEGAL_TOS_URL`, `EVER_NOW_LEGAL_PRIVACY_URL` | **new** (pages name Ever Technologies) | the instance's own; the entity stored per money row is unchanged (D66) |
| Seed corpus | `EVER_NOW_SEED` (**new**), `EVER_NOW_DEMO_MODE` | `seed_*` tables, `crates/cli/src/seed_market.rs` | `none` |
| Brand | `EVER_NOW_BRAND_NAME`, `EVER_NOW_BRAND_LOGO_URL`, `EVER_NOW_STATEMENT_DESCRIPTOR` | **new** | "Ever Now" when unset (hosted); the bundle's `.env.example` sets a placeholder a self-hoster must replace (D73) |
| Unchanged | `EVER_NOW_TOTP_KEY`, `EVER_NOW_GITHUB_CLIENT_ID` / `_SECRET`, `EVER_NOW_EMBARGOED_REGIONS`, `EVER_NOW_TRUSTED_PROXY_HOPS`, `EVER_NOW_REQUIRE_AUTH`, `EVER_NOW_DATABASE_RECOVERY`, `EVER_NOW_BIND`, `PORT`, `DATABASE_URL` | exist | documented |

- **FR-015** (PROPOSED) A rendered-output scan MUST fail on any `now.ever.co`, `Ever Technologies` or
  `ever-technologies-ltd` string in pages, mails, receipts, OG images' text and JSON-LD of an instance
  configured with another origin, entity and brand (allow-list for documentation and the hosted defaults
  themselves), with a dirty fixture.
- **FR-016** The bundle MUST be: the existing `docker-compose.yml` (its `app` profile) plus a complete
  `.env.example`; a Helm chart `deploy/helm/ever-now` (api, worker, web, admin optional; external Postgres
  or a bundled one; storage fs or S3); and a CI job `selfhost-smoke` that boots the compose bundle on a clean
  runner from a generated `.env`, signs in through the dev mail table and completes a purchase on the fake
  rail, plus a gated job doing the same on Stripe TEST when its secrets are present, and a `kind` job for the
  chart.
- **FR-017** Upgrades MUST be "pull the new images and restart": migrations apply at boot as today; the
  self-host doc states the supported upgrade path (one minor version at a time) and the backup step before
  it.
- **FR-018** Optional services stay optional (constitution VIII): with none of S3, Novu, OpenRouter or
  Resend configured the instance runs fully; each missing service degrades to its documented built-in.

## Key entities

- **Licence artefacts** — `LICENSE`, `NOTICE`, `TRADEMARKS.md`, SPDX lines, third-party notices.
- **Release checks** — the four checks of FR-010.
- **Self-host configuration** — the FR-014 keys, `.env.example`, `fee_schedule` rows.

## Success criteria

- **SC-001** The SPDX and JS licence checks are green in CI and each fails on its dirty fixture.
- **SC-002** GitHub detects Apache-2.0; `cargo deny` stays green.
- **SC-003** The release checks of FR-010 are complete and green before each release.
- **SC-004** A clean VM with only the bundle and a `.env` boots and completes a Stripe TEST purchase under its
  own origin, entity, brand and legal URLs; the rendered-output scan finds no hard-wired Ever Now or Ever string.
- **SC-005** A fee row change changes the next quote and leaves booked fees untouched.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | SPDX check green on the tree | File without the line fails; applied migration without it passes |
| A2 | JS licence gate green | GPL-3.0 fixture fails |
| A3 | No "proprietary" / "closed source" about our code in the listed files | A fixture line reintroducing it fails the grep |
| A4 | Fork-PR workflows reach no secret or self-hosted runner | A dirty workflow fixture fails `check-workflow-shape.mjs` |
| A5 | Clean-VM compose boot + Stripe TEST purchase under own config | Real rail with no `EVER_NOW_PLATFORM_ENTITY` refuses to boot |
| A6 | Rendered output has no hard-wired Ever Now / Ever strings | A hard-coded `https://now.ever.co` link fixture fails |
| A7 | New `fee_schedule` row changes the next quote | A quote frozen before the row keeps its fee |
| A8 | Helm chart smoke on `kind` | — (the compose smoke is the second witness) |

## Plugin surface

- Part A touches no plugin's behaviour: licence files, headers, tools, docs, workflows.
- Part B: core configuration reading (origin, entity, brand, legal, seed, slugs), `mail-resend`,
  `notifications-novu` (provider selection), moderation provider selection, `crates/cli` (`fees set`),
  `apps/web` (brand, legal, reserved-slug file), `deploy/` (compose, Helm), CI.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-035-1 | Copyright line in `NOTICE` and SPDX headers (entity: Ever Co. LTD per D120) | **Taken (D121):** "Copyright 2026 Ever Co. LTD and contributors" |
| OP-035-2 | Contributions: CLA, DCO, or inbound = outbound | Inbound = outbound under Apache-2.0 §5, no CLA |
| OP-035-4 | Brand default when unset | "Ever Now" (keeps hosted and development unchanged); the self-host `.env.example` requires a replacement |
| OP-035-5 | Images on `ghcr.io` are public with the repository | Yes, with the third-party notices file inside |

## Design choices

1. **Fees**: no `EVER_NOW_FEE_*` environment keys. Fees are `fee_schedule` configuration rows read at boot
   (D115); a self-hoster appends a row, and `MoneyScope` reads the schedule rather than always using
   `FeePolicy::d32()`.
2. **No `EVER_NOW_INSTANT_PAYOUT_RATE`**: D91 (c) makes instant payouts free to the seller; there is no seller
   rate to configure.
3. **A JS licence gate** (`tools/check-js-licences.mjs`) enforces the constitution's licence rule for
   JavaScript dependencies.
4. **The repository URL in `Cargo.toml`** names `ever-co/now`.
5. **SPDX headers skip applied migrations**: adding a comment to one changes its sqlx checksum (D70).
6. **Release checks** (secrets, content, workflows, provenance) sit between the licence
   check and a release.

## Assumptions and dependencies

- Part A has no dependency; its merge lets Ever Ops copy Ever Now crates.
- Part B follows Feature 034 and Feature 039.
