# Decisions

[`rulings.md`](rulings.md) is the register of the product and engineering rulings this repository
cites. Code comments, tests, specs and docs refer to a ruling by its id (`D26`, `D74 §2.22`), and the
register has one entry for every id they cite.

- **Present tense.** An entry states the rule as it stands. When a later ruling changed an earlier
  one, the earlier entry states the rule in force and names the ruling that amended it.
- **Cited sections.** Every section, item or consequence the repository cites (`§2.22`,
  `consequence 1`) is listed under its entry with the same number.
- **One change, both places.** The code follows the register. A pull request that changes a rule
  updates its entry in the same pull request, and a new rule takes the next free number.
- **Checked.** `node tools/check-rulings.mjs` (part of `tools/preflight.sh`) fails when a file cites
  an id that has no entry.

What a ruling requires and what is built are not always the same thing: an entry can describe a
rule the code does not perform yet, and says so. The specs and [`docs/architecture/`](../architecture/README.md)
describe what is built.
