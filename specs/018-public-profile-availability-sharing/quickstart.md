# Quickstart: Feature 018 Verification

Run commands from the repository root. This is an implementation handoff; authoring the spec does not claim these future lanes pass.

## 0. Dependency gate

Before implementation or release, generate `contracts/dependency-lock.schema.json` evidence with exact source SHA plus package/contract digest for Features 003, 006, 007, 009, 010, 011, 012, 015, 016, 017, 019, 020, and 024. The collector must refuse a stale or absent dependency and must record each dependent subsystem as `compatible`, `blocked_missing_contract`, `blocked_incompatible_contract`, or `not_applicable`, never infer green from another lane. Feature 004 outbox delivery and Feature 008 evidence aggregation are verified in their required release lanes; Feature 022 is not a dependency because external-calendar ingestion is excluded rather than partially enabled.

The reviewed generation has five explicit blockers:

1. F011 has no reciprocal profile mutation manifests, so mutation and OAuth-continuation operations are unmounted/`feature_dependency_unavailable`.
2. F012 predates D89, so purchase action links are null rather than carrying invented legal copy.
3. F015 publishes no concrete public track-record schema, so `track_record` is null.
4. F019 has no canonical package, so governed counters/moderation/public feedback are unavailable.
5. F024's reduced renamed profile-card schema is incompatible with the one F018 serializer, so the portable card is disabled.

The dependency checker must prove each affected surface disabled; otherwise a blocked dependency is a release failure.

## 1. Structural contract checks

```powershell
$pkg = 'specs/018-public-profile-availability-sharing'
Get-ChildItem "$pkg/contracts" -Filter '*.json' -Recurse | ForEach-Object {
  Get-Content -Raw $_.FullName | ConvertFrom-Json | Out-Null
}
pnpm dlx @redocly/cli@2.12.2 lint --config "$pkg/contracts/redocly.yaml" "$pkg/contracts/openapi.yaml"
```

Strict AJV must compile every schema with draft 2020-12, `strict: true`, `allErrors: true`, and `ajv-formats`; positive fixtures must pass and negative fixtures must fail for their expected reason. With AJV 8.17.1 and `ajv-formats` 3.0.1 exposed through `NODE_PATH`, run:

```powershell
node "$pkg/contracts/verify-contracts.mjs"
```

Run the package's semantic evidence controls as well:

```powershell
node "$pkg/contracts/verify-release-evidence.mjs" `
  "$pkg/contracts/examples/feature018-evidence.valid.json" `
  --sha aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa `
  --dependency-lock "$pkg/contracts/examples/dependency-lock.valid.json" `
  --self-test
```

## 2. Targeted implementation lanes

```powershell
cargo test -p ever-now-plugin-profiles --test profiles -- --nocapture
cargo test -p ever-now-plugin-link-verification --test contract -- --nocapture
cargo test -p ever-now-api profile -- --nocapture
cargo test -p ever-now-integration-tests profile -- --nocapture
pnpm --filter @ever-now/web test -- profile
pnpm --filter @ever-now/web exec playwright test e2e/profile.spec.ts e2e/root-handles.spec.ts e2e/agent-readable.spec.ts e2e/og-cards.spec.ts
```

These lanes must run against real Postgres where persistence, concurrency, outbox, or query plans are asserted. `EVER_NOW_ALLOW_NO_DB` or a skipped suite is not release evidence.

## 3. Required contract probes

### One version everywhere

1. Create one published human and one operated agent seller.
2. Mutate name, description, link order, verification, schedule, listing, exact slot, rank, and fulfilment facts one at a time.
3. Fetch HTML, negotiated Markdown, `.md`, REST, MCP transport fixture, JSON-LD, OG manifest, SVG manifest, and share-kit manifest.
4. Assert the exact profile version/digest and every included semantic field. Assert intentional subset declarations for image/share surfaces.

### Concurrency and restart

1. Release 32 independent connections with the same expected profile version and different payloads.
2. Require one commit, 31 `412 profile_version_conflict` responses, one new profile version, and one outbox event.
3. Stop the dispatcher after commit, restart, and prove one idempotent invalidation reaches every consumer.

### Signed redirect

```powershell
curl.exe -sS -D - -o NUL --max-redirs 0 "http://127.0.0.1:8891/out/<id>?ever_now_v=2&ever_now_ctx=<context>&ever_now_sig=<signature>"
```

Require 302, `Cache-Control: no-store`, `Pragma: no-cache`, `X-Robots-Tag: noindex, nofollow`, and an HTTPS `Location` derived from the stored eligible destination. After bounded syntax checks, repeat with bad signature, expired context, swapped id/tag/profile version, revoked link, unsafe destination, unknown id, and unknown version; require one identical semantic-failure status/body/header class and no public count. Duplicate/oversize syntax may fail earlier but must not query link existence.

### OAuth continuation

Validate `oauth-continuation.schema.json` and run real callback tests for GitHub and Google. Require exact fixed origin/path, state digest, existing F011 run, seller/link/version/fingerprint, provider, audience, nonce, PKCE S256, expiry, and one-time consumption. State swap, action-run swap, provider swap, redirect override, duplicate `code`+`error`, replay, and expired state must fail before badge publication. Every success/error response is `private, no-store` and redirects only to an inventoried same-origin SolidStart route; the current route inventory contains `/dashboard`, not `/account/profile`.

### No network in Feature 018

Run the verification-intent/result tests with a network-deny harness and a known-good control that fails if the profiles plugin attempts DNS or HTTP. Only the registered Feature-018 link-verifier adapter may perform bounded provider/domain I/O; deterministic fakes exercise its result contract.

## 4. DST and schedule matrix

Use at least `America/New_York`, `Europe/Madrid`, `Australia/Lord_Howe`, and a no-DST zone. Cover:

- spring gaps, autumn folds with both explicit choices;
- cross-midnight input, overlapping/adjacent ranges, date overrides, leap day, timezone change;
- zero lead, lead equal to block, lead greater than block;
- absent schedule while GATE-018-003 remains open.

No test may accept a guessed local instant.

## 5. Privacy and hostile-input matrix

Scan every response, event, cache fixture, renderer manifest, log fixture, and asset metadata for buyer/account/session/credential/provider-token/provider-subject/IP/raw-UA/payment/stable-visitor fields. Include a known-leak control proving the scanner fails.

Hostile URLs must include unsafe schemes, userinfo, encoded/decimal/octal/IPv6 private targets, localhost aliases, IDN confusables, bidi/control whitespace, excessive redirects, DNS rebinding, mixed-case/default-port/dot-segment normalization, and query collisions.

## 6. Scale and crawler lane

```powershell
cargo run -p ever-now-admin -- seed --seed 18018 --profiles 100000 --max-links-per-profile 8
cargo test -p ever-now-plugin-profiles --test scale -- --nocapture
pnpm --filter @ever-now/web exec playwright test e2e/profile-scale.spec.ts e2e/profile-sitemaps.spec.ts
```

Require deterministic chunks at 9,999/10,000/10,001 and 99,999/100,000/100,001, protocol byte/count bounds, exact coverage, and source-derived `lastmod`. Capture `EXPLAIN (ANALYZE, BUFFERS)` for profile, link, proof, schedule, redirect, and sitemap queries. Record cold/warm cache, stampede, fanout, restart, rolling restart, soak, renderer CPU, and `/out` p50/p95/p99; p95 must be below 50 ms.

Run this corpus only in the isolated verification database. The lane must prove that `seed_*` provenance cannot satisfy a public profile or sitemap read.

## 7. Accessibility and no-JavaScript

Run axe plus manual keyboard/screen-reader checks at 320 CSS pixels and 400% zoom for published, paused, profile-only, listing-only, 404, 410, and degraded-live states. Add `under_review` only after an exact F019 moderation contract is compatible. Prove the served root profile omits the framework runtime. Disable JavaScript and verify complete content, disclosure, links, canonical/alternate metadata, freshness, and ordinary server navigation.

## 8. Release evidence

Evidence must validate against `feature018-evidence.schema.json` and name one repository, exact git SHA, package fingerprint, dependency-lock/decision/corpus digests, corpus seed/count, schema/OpenAPI/tool versions, approval-gate state, database/browser/runtime versions, commands, run id, start/end time, result, artifact digests, and negative controls. All required lanes must share repository/SHA/run id. Skipped, pending, stale, retried-only, wrong-SHA, wrong-corpus, missing-control, enabled unresolved gate, incompatible enabled dependency, or simulated real-Postgres/real-browser evidence fails release.
