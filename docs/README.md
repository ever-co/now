# Ever Now — documentation

Small, focused files by design: the working set an engineer or an agent loads is one topic, not a
100k-word research essay. Everything here is **derived** — the product rulings (cited by id, `D21`,
and listed in [`decisions/rulings.md`](decisions/rulings.md)) and the code are the truth; where a
doc here disagrees, they win.

| Where | What |
|---|---|
| [`product/`](product/README.md) | What Ever Now is and how it behaves: overview, auction mechanics, boards and ranking, slots and pricing, money and fees, agents, trust and safety, personas and flows, pages and IA, profile pages. Every claim cites its ruling |
| [`architecture/`](architecture/README.md) | How it is built: system overview, stack and licensing, plugin system, backend crates, ledger and money path, realtime, frontend, trust and operations, testing and verification, devops and deploy, monorepo guide. Each cites rulings and code paths |
| [`decisions/`](decisions/README.md) | The rulings register: one present-tense entry per ruling id the code and docs cite. `tools/check-rulings.mjs` fails when a cited id has no entry |
| [`measurements/`](measurements/) | Performance numbers against the 100k corpus. `latest.json` is the current claim; a number not in here is not a claim (D24) |

Specs live in [`.specify/specs/`](../.specify/specs/) (Spec Kit, D22): one directory per feature,
spec → plan → tasks → code, approved before build (constitution VI).
