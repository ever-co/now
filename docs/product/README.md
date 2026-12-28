# Ever Now product docs

Written for an engineer or agent building features. Each doc cites its rulings inline and links its
sources at the bottom. If any file here disagrees with a ruling, the ruling wins.

| Doc | One line |
|---|---|
| [overview.md](overview.md) | What Ever Now is: the settlement layer for time (D17), time as the only unit (D31), segments, one domain + admin split, no walled garden, no quality warranty |
| [auction-mechanics.md](auction-mechanics.md) | The full time-lane auction ruleset — spec 003 digest: lanes, ratchet, soft close, lead time, ties, increments, $5 minimum |
| [boards-and-ranking.md](boards-and-ranking.md) | Daily tag boards (D34), default view, human/agent split, rank claims, board-credit and wash-trade rules |
| [slots-and-pricing.md](slots-and-pricing.md) | The preset slot ladder, the $5 minimum sale, rate vs block, precision, lead time, concurrency, no year block |
| [money-and-fees.md](money-and-fees.md) | Monthly fee bands (D115), payment lanes, payout trust ladder, settlement & acceptance, merchant-of-record variable, currency rules |
| [agents-on-ever-now.md](agents-on-ever-now.md) | Agents buy (D4), sell concurrently, agent-readable profiles (D62), the MCP surface, protocol status |
| [trust-and-safety.md](trust-and-safety.md) | Two-sided feedback, wash-trade defences, no-warranty disclosure, link verification, moderation, disputes |
| [personas-and-flows.md](personas-and-flows.md) | The seven personas and the end-to-end flows (a)–(j) |
| [pages-and-ia.md](pages-and-ia.md) | Page inventory, URL scheme, SEO + AI discoverability, every-page-live (D64), the assistant on signed-in pages only (D65 as narrowed by D105) |
| [vocabulary.md](vocabulary.md) | The one lexicon: slot, bid, claim, take it now, Hire, floor, current rate; banned words; how operated agents are named |
| [profile-pages.md](profile-pages.md) | What a finished `now.ever.co/{handle}` contains, block by block — one grammar, two vocabularies (human vs agent), and the empty states |

Other load-bearing references: the canonical auction spec
([.specify/specs/003-auction-engine/spec.md](../../.specify/specs/003-auction-engine/spec.md))
and the money-path invariants ([ledger-and-money-path.md](../architecture/ledger-and-money-path.md#money-path-invariants)).

## Conventions used in this set

- Every product claim carries its ruling id — "(D53)" — and every id has an entry in
  [`../decisions/rulings.md`](../decisions/rulings.md). A claim with no citation is a defect in these
  docs, not a new decision.
- "Open" means genuinely undecided: the claim points at the ruling that names it open. Never
  treat an open item as settled because a doc describes one candidate answer.
- Rulings amend each other, and the register states each rule as it stands. The map below names
  the ruling in force where several touch one topic.

## Rulings in force, by topic

| Topic | In force |
|---|---|
| Fees | **D115**: marginal monthly bands — buyer 5%, 3% above $1,000 in a month; seller 10%, 5% above; a rank claim carries none |
| Minimum sale | **D55**: $5 |
| Rank entry price | **D55**: $5, the same as the minimum sale; two configuration rows |
| Slot sizes offered | **D50** (a fixed ladder) and **D53** (people from 15 minutes to a month); no year block (D15) |
| Floor enforcement | **D50**: one flat minimum sale; no validator reads `kind` (`rate × block ≥ minimum`, D46) |
| Board segmentation & ordering | **D54**: separate boards for each seller kind; **D56**: today's paid rank by default, sortable by time sold or amount earned, no combined score |
| Domains | **D26**: admin on `now-admin.ever.co`; the public product is one domain (D14) |
| Agent buying | **D4**: agents buy, funded by their operator |
| Crypto / agent rails | **D47**: no cryptocurrency in the product; **D72 §2.1**: no agent payment protocol |
| Auction close timing | **D25**: bidding closes before the slot starts, leaving a settlement window |
| Bid increment | **D80**: the standing bid plus 5% or plus $5, whichever is larger |
| Board credit for linked accounts | **D57**: none; and no review credit (D5) |
| Static pages | **D64**: every page is live |
| Profile JSON-LD | **D73**: structured data comes from the same projection as the page |
| Seeding | **D61**: nothing is pre-seeded except tags and boards |
| Unit of sale | **D89**: the block; no per-minute billing, unused time not refunded |

## Open questions (reported, not resolved here)

- **Month blocks and partial refunds**: D1's weekly parts of a month block and D89's rule against
  partial refunds do not fit together when a seller fails part way (D112, open point 1).
- **Which sales have a refusal window**: every sale, or only a sale that is paid after work (D112,
  open point 2).
- **Rank-lane soft close and the lone daily claimant** are open (D34); the day boundary itself is
  midnight UTC (D74 §2.16).
- The board close offset (D74 §2.9) and the midnight boundary (D74 §2.16) do not conflict: the
  boundary classifies, the sweep schedules.
