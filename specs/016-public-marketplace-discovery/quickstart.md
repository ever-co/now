# Quickstart: Implementing and Verifying Feature 016

All commands run from the repository worktree root. Do not implement from a different source SHA, do not copy product data into `seed_*`, and do not enable any open approval gate.

## 1. Confirm source and gates

```powershell
git rev-parse --show-toplevel
git branch --show-current
git rev-parse HEAD
git status --short
```

Before implementation, read `spec.md` gates G-001, G-002, G-003, G-004, G-006, G-007, G-008, and G-009. There is no G-005: D88 makes the retired-handle 410 mandatory. A missing remaining ruling keeps only that seam disabled and blocks release if the surface requires it.

## 2. Establish the pinned baseline

Use the repository's existing setup instructions and secret-safe local configuration. Do not print connection strings or tokens.

```powershell
pnpm install --frozen-lockfile
cargo test --workspace
pnpm --dir apps/web test
pnpm --dir apps/web exec playwright test
```

Capture baseline failures separately. Do not weaken, skip, gate away, or rewrite an unrelated failing test to make Feature 016 green.

## 3. Validate the specification contracts

```powershell
$pkg = 'specs/016-public-marketplace-discovery'
Get-ChildItem "$pkg/contracts" -Recurse -Filter '*.json' | ForEach-Object {
  Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json | Out-Null
}
npx --yes @redocly/cli@2.12.2 lint "$pkg/contracts/openapi.yaml"
```

Strict draft 2020-12 AJV validation must compile all schemas, accept every `*.valid*.json` fixture under `contracts/examples`, and reject every `*.invalid-*.json` fixture against the schema named by its prefix. Use AJV 8 with `strict: true`, `allErrors: true`, and `ajv-formats`; loading a schema without formats or in a non-strict mode is not evidence.

## 4. Prove known-bad controls fail first

Before production implementation, add and run the contract tests. At minimum, prove the following controls fail on the pre-fix implementation:

- a public row/event containing buyer email or provider id;
- an unscoped coordinate carrying a locale;
- a combined tag count linked to a narrower board;
- a closed board whose fact digest changes after a later sale;
- an ordinary event that mutates a closed revision, an unauthorized expungement, or a valid expungement that patches a row instead of forcing a revision re-read;
- a 404/500 carrying a canonical;
- a reserved/unclaimed handle distinguishability leak, a retired 410 containing a reason/date/category, or a reissued handle inheriting prior facts;
- a canonical or sitemap URL selected by `Host`, `Forwarded`, `X-Forwarded-*`, credentials, query, fragment, or a stored foreign URL rather than trusted deployment configuration;
- a sitemap chunk with 50,001 URLs or more than 52,428,800 uncompressed bytes;
- a `lastmod` with no authoritative provenance;
- a Feature 004 event with a duplicate/per-topic sequence gap, wrong topic/coordinate, unsupported data version, watermark gap, or private projected field.

A control that unexpectedly passes is a broken test, not proof of already-correct behavior.

## 5. Build in dependency order

1. Contract types and strict decoders.
2. Coordinate-correct API composition.
3. SSR adapters, pages, and action integrations.
4. Versioned live/cache/counter/activity consumption.
5. Shell, errors, Markdown, and crawlers.
6. Analytics, privacy, accessibility, and layout.
7. Large-corpus, fault, self-host, rollout, and rollback evidence.

Do not build claim, payment, legal-consent, fulfilment, or analytics writers in this feature. Integrate their published contracts.

## 6. Focused API and web checks

```powershell
cargo test -p ever-now-api --test discovery_contract
cargo test -p ever-now-api --test discovery_coordinates
cargo test -p ever-now-api --test discovery_real_truth
cargo test -p ever-now-api --test discovery_closed_days
cargo test -p ever-now-api --test discovery_cache
cargo test -p ever-now-api --test discovery_privacy
cargo test -p ever-now-api --test discovery_input_security
cargo test -p ever-now-api --test discovery_compatibility
pnpm --dir apps/web test -- discovery-format counter-strip routes-runtime
```

The exact Cargo package name must match the workspace manifest when implemented; update this quickstart and the release collector together if the current package alias differs.

## 7. Truth and coordinate smoke test

Seed synthetic measurement tables and real product entities in the same test database. Then run:

```powershell
node tools/check-public-discovery.mjs --assert-real-only --matrix all
```

The matrix is:

```text
span:   daily | all_time
market: human | agent
scope:  unscoped | each explicitly enabled locale
```

Controls must prove that every foreign-coordinate row and total is zero. Unscoped is never a locale roll-up. The tag index's count/spend and its board links must name the same coordinate.

## 8. HTTP, representation, and crawler checks

```powershell
pnpm --dir apps/web exec playwright test `
  e2e/discovery-contract.spec.ts `
  e2e/public-home.spec.ts `
  e2e/public-tags.spec.ts `
  e2e/public-daily.spec.ts `
  e2e/public-meta.spec.ts `
  e2e/public-seo.spec.ts `
  e2e/public-crawlers.spec.ts
node tools/check-route-manifest.mjs
node tools/check-html-markdown-parity.mjs
node tools/check-crawler-manifest.mjs --profiles 100000 --boundary
node tools/check-public-fields.mjs
```

Verify raw response status and headers with redirects disabled. A browser following a redirect is not status evidence. Count canonicals; do not merely check for one. Compare Markdown and HTML semantic facts from the same snapshot version.
Run the same manifest against a non-`now.ever.co` configured origin and inject hostile forwarded-host headers; every emitted absolute URL must stay under the configured origin. Reserved/unclaimed handles must be absent as 404s, retired handles absent as 410s, and a reissued handle must begin a new independent eligibility identity.

## 9. Live, cache, and failure ordering

```powershell
pnpm --dir apps/web exec playwright test e2e/public-live.spec.ts e2e/public-layout.spec.ts
node tools/load-public-discovery.mjs --scenario event-duplicate
node tools/load-public-discovery.mjs --scenario event-gap
node tools/load-public-discovery.mjs --scenario wrong-coordinate
node tools/load-public-discovery.mjs --scenario cache-stampede
node tools/load-public-discovery.mjs --scenario stale-overwrite
node tools/load-public-discovery.mjs --scenario api-restart
node tools/load-public-discovery.mjs --scenario cache-loss
```

Expected invariants:

- initial SSR remains a complete committed snapshot;
- duplicates have at most one projection effect;
- gaps and unsupported versions re-read and show degraded/as-of state;
- a newer watermark cannot be overwritten by an older cache fill;
- ordinary current-day events cannot mutate a closed revision; a committed D74 §2.20 expungement causes a full new-revision read and preserves the prior digest;
- Stats fails rather than fabricating zeroes; About prose survives optional-counter failure;
- instrumentation failure never changes the public response.

## 10. Accessibility and mobile checks

```powershell
pnpm --dir apps/web exec playwright test e2e/public-a11y.spec.ts e2e/public-layout.spec.ts
node tools/check-public-a11y.mjs --viewport 320x640 --zoom 400
```

Run WCAG 2.2 AA automation on every success, empty, error, degraded, and live-update state. Attach manual evidence for keyboard order, visible focus, status announcements, deferred reorder, reduced motion, touch targets, and 320px/400% reflow. A pending or skipped manual case fails the release gate.

## 11. Large-corpus plans, cache, fanout, and soak

```powershell
cargo run -p ever-now-admin -- seed --profiles 100000 --tags 5000 --claims 250000 --bids 500000 --rng-seed 42 --truncate
cargo run -p ever-now-admin -- seed-market --plan public-discovery --rng-seed 42
node tools/check-discovery-plans.mjs --format json --out artifacts/discovery-plans
node tools/measure.mjs --matrix public-discovery --out artifacts/discovery-measure
node tools/load-public-discovery.mjs --scenario all --out artifacts/discovery-faults
node tools/soak-public-discovery.mjs --config config/public-discovery-slo.json --out artifacts/discovery-soak
```

Do not interpret `100k+` as 100,000 of every entity: use the exact Feature 008 corpus manifest and record its shape. The public read must still ignore `seed_*`; real-domain seed rows exist to exercise the product path. The soak command must refuse to start if G-006 numeric budgets are absent.
Include claims immediately before and after midnight UTC and run the settlement sweep at multiple configured offsets; classification must never move. Assert one global row per seller and that its disclosed overall position is exactly its best eligible tag rank, with no composite score.

## 12. Compatibility, self-host, and rollback rehearsal

```powershell
node tools/check-public-self-host.mjs
node tools/check-public-rollout.mjs --mode observe-only
node tools/check-public-rollback.mjs --from 016.v1 --to pinned
```

The rehearsal order is producer first: stop new event/schema production, disable new consumers and caches, then serve the retained compatible response. Re-run status/canonical/privacy/SSR controls after rollback. Do not delete domain data, closed snapshots, evidence, migrations, or seed tooling.

## 13. Completion command set

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
pnpm --dir apps/web lint
pnpm --dir apps/web test
pnpm --dir apps/web exec playwright test --project=chromium
pnpm --dir apps/web exec playwright test --project=firefox
pnpm --dir apps/web exec playwright test --project=webkit
npx --yes @redocly/cli@2.12.2 lint specs/016-public-marketplace-discovery/contracts/openapi.yaml
node tools/check-public-discovery.mjs --assert-real-only --matrix all
node tools/check-route-manifest.mjs
node tools/check-html-markdown-parity.mjs
node tools/check-crawler-manifest.mjs --profiles 100000 --boundary
node tools/check-public-fields.mjs
node tools/check-discovery-plans.mjs --format json --out artifacts/discovery-plans
node tools/measure.mjs --matrix public-discovery --out artifacts/discovery-measure
node tools/load-public-discovery.mjs --scenario all --out artifacts/discovery-faults
node tools/soak-public-discovery.mjs --config config/public-discovery-slo.json --out artifacts/discovery-soak
node tools/check-public-self-host.mjs
node tools/check-public-rollout.mjs --mode observe-only
node tools/check-public-rollback.mjs --from 016.v1 --to pinned
node tools/verify-mvp.mjs --feature 016 --schema specs/008-mvp-verification-gates/contracts/feature-evidence.schema.json --require-source-sha (git rev-parse HEAD)
```

Completion requires one Feature 008 schema-valid manifest bound to the exact source SHA and immutable artifact digest, Feature 016 contract and trusted-origin configuration digests, deterministic corpus seed/shape, database and Chromium/Firefox/WebKit/tool versions, resolved required gates, raw runs, medians, query plans, fault/restart results, soak, self-host, compatibility, rollout, and rollback. Any skipped, pending, retried, unselected, absent, stale, foreign-run, unresolved-required-gate, wrong-digest, or wrong-SHA evidence is failure.
