# Contributing

1. Read [`AGENTS.md`](AGENTS.md) first — it is the rules-of-engagement file.
2. Work is spec-first: `.specify/` (Spec Kit) holds constitution → spec → plan → tasks. A spec is
   approved by the maintainers before its implementation begins.
3. Base pull requests on `develop`. Branches cascade `develop` → `stage` → `main`; no
   cherry-picking between them.
4. A change is done when it has: its spec, its docs, and its tests (E2E if it touches money or
   trust). CI enforces formatting, lints, licence policy, types, tests and performance budgets.
5. Every dependency must be MIT or Apache-2.0. Prefer reusing a good OSS crate over writing one.
   `cargo deny` and `tools/check-js-licences.mjs` enforce it; an exception names one package and
   says why.
6. **Licence of contributions: inbound = outbound.** This repository is licensed under the
   [Apache License 2.0](LICENSE). Anything you submit for inclusion is licensed under the same
   terms, as section 5 of that licence provides — there is no separate contributor licence
   agreement. Do not submit code you cannot license that way (code copied from a project under
   another licence, or that you do not hold the rights to).
7. Every new first-party source file starts with `SPDX-License-Identifier: Apache-2.0` in its first
   comment block (line 2 after a shebang); `tools/check-spdx.mjs` tells you the exact line. Never
   add it to a migration that is already applied — sqlx checksums the whole file (D70).
8. The name "Ever Now" and its marks are not licensed; see [`TRADEMARKS.md`](TRADEMARKS.md).
9. Report a security vulnerability privately, as [`SECURITY.md`](SECURITY.md) describes, never in
   a public issue or pull request.
