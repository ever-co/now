# Quickstart: review and implement the verification gates

This is a review workflow, not proof that the gates are implemented.

## 0. Select this feature explicitly

The installed Spec Kit resolver uses explicit feature state, not the Git branch name.
`.specify/feature.json` is intentionally git-ignored, so a clean checkout has no active feature and
`check-prerequisites.sh` correctly refuses to guess. Select this directory once per shell/session:

```powershell
$env:SPECIFY_FEATURE = "008-mvp-verification-gates"
$env:SPECIFY_FEATURE_DIRECTORY = "specs/008-mvp-verification-gates"
& "$env:ProgramFiles\Git\bin\bash.exe" .specify/scripts/bash/check-prerequisites.sh --json --require-tasks
```

```bash
export SPECIFY_FEATURE=008-mvp-verification-gates
export SPECIFY_FEATURE_DIRECTORY=specs/008-mvp-verification-gates
.specify/scripts/bash/check-prerequisites.sh --json --require-tasks
```

The command must resolve `FEATURE_DIR`, `FEATURE_SPEC`, `IMPL_PLAN` and `TASKS` under
`specs/008-mvp-verification-gates/`. The generated `.specify/feature.json` is local session state;
do not commit it. A branch name does not select or rename the feature.

## 1. Review the specification before code

1. Read [spec.md](spec.md).
2. Review [plan.md](plan.md); no FR/SC may be uncovered.

## 2. Work in dependency order

1. Land the evidence schemas, validator, fixtures and requirement trace.
2. Build one clean immutable release artifact and manifest.
3. Make browser/database jobs consume only that artifact under release posture.
4. Add state, scale, provider, self-host, migration/restore and deployment fragments.
5. Enable the exact-success aggregate only after every declared blocking lane has a known-bad control.

Do not mark a task complete because an adjacent existing check is green. A task is complete only when
its own acceptance/control artifact is reproducible against the branch SHA.

## 3. Required local review commands

Run from the repository root after the first implementation slice exists:

```powershell
pnpm exec biome check specs/008-mvp-verification-gates tools/evidence
pnpm exec vitest run tools/evidence
git diff --check
```

The eventual evidence validator command is intentionally not invented in this draft; its stable CLI is defined
and tested before this quickstart is updated with an executable invocation.

## 4. Negative-control rule

For every gate, first retain a deterministic failing fixture:

- wrong SHA/digest/schema/configuration;
- zero tests or one skipped/retried required test;
- absent provider evidence;
- corpus count or skew mismatch;
- one aggregate job failed/skipped/cancelled/timed out/absent;
- backup object that cannot restore;
- runtime digest different from the accepted build.

The fixture must fail for the intended reason before the positive path is accepted.

## 5. Handoff evidence

Each implementation handoff names:

- exact source SHA and clean-tree status;
- tasks completed and requirement IDs covered;
- commands and current workflow run;
- artifacts and hashes;
- known-bad control result;
- remaining evidence levels and blockers;
- whether any live environment or data was touched (normally no until protected deployment tasks).
