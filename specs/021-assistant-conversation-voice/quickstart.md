# Verification Quickstart: Feature 021

All commands run from the repository root and MUST be recorded with the exact git SHA. They are acceptance gates, not proof that implementation exists today.

## 1. Validate specification contracts

```powershell
pnpm run verify:feature021:contracts
npx --yes --package ajv-cli@5 --package ajv-formats@3 ajv compile --spec=draft2020 --strict=true -c ajv-formats -s specs/021-assistant-conversation-voice/contracts/feature021-evidence.schema.json
npx --yes @redocly/cli@2.12.2 lint specs/021-assistant-conversation-voice/contracts/openapi.yaml --format=stylish
pnpm exec biome check specs/021-assistant-conversation-voice
```

Expected: zero warnings/errors, every fixture classified as expected, no unchecked checklist item used as release evidence. `verify:feature021:contracts` runs `contracts/validate-contracts.cjs --self-test` first, then the gate: strict schemas, named fixtures with their pinned reasons, id closure, both D105 greps, filed-ruling citations and OpenAPI references.

The two D105 greps can also be run by hand; every match must carry a D105 marker or appear, with its reason, in the validator's allowlist:

```powershell
git grep -n -i -E 'guest|OG021-04' -- specs/021-assistant-conversation-voice/
git grep -n -i -E 'every route|every page|user-invariant|route-manifest|route manifest|shell manifest|first html|first-html|landmark|a visitor' -- specs/021-assistant-conversation-voice/
```

## 2. Rust and database gates

```powershell
cargo test -p ever-now-model-gateway-api -p ever-now-plugin-model-openrouter -p ever-now-plugin-assistant -p ever-now-api
cargo test -p ever-now-integration-tests assistant_ -- --nocapture
cargo test -p ever-now-integration-tests assistant_budget_race -- --nocapture
cargo test -p ever-now-integration-tests assistant_history_100k -- --nocapture
```

Expected: exact F007 carrier admission, signed-out refusal before lookup (Withdrawn (D105): guest non-authority), scope isolation, idempotency, ordered resume, preview/F011 delegation, integer-micros cap races, crash-stage lease recovery and ambiguity reconciliation all pass against Postgres.

## 3. Protocol and parity

```powershell
pnpm test:assistant-protocol
pnpm check:action-parity --feature 021
pnpm test:assistant-known-bad
```

Expected: duplicate/reordered/reconnected frames cause no duplicate effects; there is no WS confirm/money/audio frame; every preview matches F011/F020 digests; money remains blocked by `DEP021-010-01`; all eighteen known-bad mutations make their intended gate fail.

## 4. Browser, accessibility and performance

```powershell
pnpm --filter @ever-now/web test:e2e --project=chromium -- assistant-shell assistant-actions assistant-money-guard assistant-isolation assistant-lifecycle assistant-voice-disabled
pnpm --filter @ever-now/web test:e2e --project=firefox -- assistant-shell assistant-actions assistant-money-guard assistant-isolation assistant-lifecycle assistant-voice-disabled
pnpm --filter @ever-now/web test:e2e --project=webkit -- assistant-shell assistant-actions assistant-money-guard assistant-isolation assistant-lifecycle assistant-voice-disabled
pnpm --filter @ever-now/web test:a11y
pnpm seed:scale --marketplace 100000 --assistant-messages 100000
pnpm measure --profile seeded-100k --feature assistant
```

Inspect artifacts, not only exit codes: every route loaded signed in has a first-HTML textarea and every route loaded signed out has no assistant markup (D105); pre-runtime typing survives; account carrier and signed-out refusal matrices run; mobile bar/sheet works; board is LCP; CLS is 0.00; voice route/parser/mic/dependency is absent; money handoff is absent; 100k history uses bounded indexed cursors in every engine.

## 5. Provider lane (conditional, never skipped)

```powershell
pnpm test:assistant-provider-evidence --mode (if ($env:EVER_NOW_ASSISTANT_PROVIDER_APPROVED -eq '1') { 'live' } else { 'disabled' })
```

When OG021-01 is approved — which needs D104 plus a ruling on hosts and provider order — `live` MUST execute protected real OpenRouter requests to both `deepseek/deepseek-v4.1-flash` and `openai/gpt-5.6-luna`, record the serving hosts, reconcile integer-micros usage and fail if credentials are unavailable. While blocked, `disabled` MUST prove zero outbound dispatch. `skip`, `pending` and mocked-live evidence are failures.

## 6. Seal release evidence

```powershell
node tools/release/collect-feature021-evidence.mjs --sha (git rev-parse HEAD)
node tools/release/validate-feature021-evidence.mjs docs/measurements/assistant/latest.json
```

The validator MUST reject skipped/pending lanes, lane-local SHAs, dependency/decision/applicability drift, missing browser engines/journeys, a provider mode inconsistent with OG021-01, missing approval gates/known-bad proofs or corpus counts below 100,000.

## Required manual browser observations

- Desktop, tablet and 375 px mobile with JavaScript disabled, then enabled.
- IME composition and selection preservation during lazy attach.
- Checkout sheet opening closes the mobile assistant sheet without losing draft.
- Provider breaker produces deterministic search/manual links.
- Account A/B in separate contexts cannot infer each other's conversation existence.
- Production/default build shows no mic control, audio parser/dependency/route/frame or STT call from Feature 021 (voice is Feature 028).

No feature status becomes verified from this quickstart text; attach the exact command logs, browser artifacts, query plans, schema digests and package fingerprint to the evidence document.
