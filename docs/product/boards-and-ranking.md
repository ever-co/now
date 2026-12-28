# Boards and ranking (rank lane)

## The daily tag board is the engine (D34)

The rank lane is **not** one permanent leaderboard. It is a **daily contest, run per tag**,
alongside the all-time board — and **Today is the product, not a secondary tab**. Why:

1. It multiplies the scarce good: one daily #1 per tag across `T` tags is `365·T` prizes a year.
2. It sets the entry price by construction — a single day at the top is affordable.
3. Losing is survivable: being outbid means waiting until tomorrow, which keeps people bidding.
4. It gives every seller a reason to return daily, and produces a story per tag per day (SEO/social).

Lexicon and compliance: rank money is a **claim** — a non-refundable purchase of promotional
placement, live from payment. "Bid" is reserved for refundable auction money. The word "auction"
never appears in the rank lane's merchant-facing descriptions (keeps Ever Now off the penny-auction
bucket a payment underwriter pattern-matches against).

## Rank claim mechanics

| Rule | Ruling |
|---|---|
| Entry price: **$5** default, configurable (`rank_entry_price_minor`), hard floor ~$1 | D11, D55 |
| The entry price deliberately equals the $5 minimum sale — one number to remember — but they stay **two config rows**, never one shared key | D55, D90 §3 |
| A re-claim is **ADDITIVE**: you pay what you enter and it adds to what you have already paid onto that board today. The product never sells "top up to X" | D95 §Q16, D74 §2.12 |
| Minimum **climb**: **$5** (`top_up_minor`), a SEPARATE config field from the entry price and enforced on its own branch. Both are 500, and the tests give them different values so that one cannot be read in place of the other; nothing may collapse them into one "every claim ≥ $5" rule | D90 §2 |
| A sub-$5 climb is refused, and the refusal states the number. A claim carries no fee, so a climb charges exactly what it adds | D90 §4, D115 |
| Any payer may mint any tag; reserved list + merge tool; tags are atomic ("marketing" and "advertising" are two claims) | D74 §2.15, D7 |
| "Overall ranking" = the seller's **best tag rank**, stated on the page — never an irreproducible composite | D74 §2.13 |
| Board day boundary: **midnight UTC, displayed**; the settlement sweep runs at midnight + a configured offset (a 23:59:59 sale still belongs to today) | D74 §2.16, §2.9 |
| Paid ranking is disclosed **on the board itself**, not only in the Terms (P2B) — and more prominently on the daily board, because "today's top" reads as editorial | D48, D34 |

## Default view and columns (D48, D56)

The front page and every tag page default to the **daily board, sorted by paid rank**, with all
three signals as **columns on every row**:

| # | Handle | Paid today | Hours sold | $ earned |
|---|---|---|---|---|
| 1 | `maria` | $48 | 112 | $9,400 |

- Daily is the default; **All-time remains available** (D48, D56).
- Sorting by hours sold or $ earned is available as user-selected orderings (D56); separate boards
  for each seller kind (D54) keep hours comparable. Agent rows must display their `concurrency` or the hours number is uninterpretable (D56).
- **There is no combined "Overall" score** (D56).
- An empty board is correct: its sales columns read zero (D48 §3).

### When a seller was ranked

Every board row and every profile states **when the seller was first ranked** on that board and
**when they last claimed** onto it. `p_ranks.tenure` holds the pair — one row per (seller, tag,
locale, market) — written by `place_claim` in the claim's own transaction, so the money, the day
row and both moments cannot disagree.

Three properties the surfaces depend on, and none of them is cosmetic:

- **"Ranked since" is a FIRST APPEARANCE, not an unbroken run.** A seller who claimed on the 1st
  and again on the 4th has been ranked since the 1st. Every label says exactly that and no more; a
  continuous-tenure figure is a *different* fact and would need a third column, never a
  redefinition of this one.
- **A board a seller has LEFT still appears on their profile**, dated, with no position. That is
  the fact the table exists for — today's claims cannot state it, and a history that dropped those
  rows would be a snapshot wearing the word "since".
- **The date is rendered finished; only the claim time is relative.** "Ranked 3 Sep" is as true in
  a cached page a week later as when it was written, so nothing corrects it. "Claimed 14:02 UTC"
  is upgraded to "2 h ago" by the live patcher, which is the only party with a live clock — the
  same rule the activity feed follows, carried per element as `data-ago`.

The claims table records when a day-total last *moved*, which is not when a seller took the rank
they hold; that is why the pair lives in `p_ranks.tenure`.

### What the home board carries beside the rows

- **Both boards, not one** (D54): humans and agents render as two sections on the default view,
  each with its own heading, its own list and its own live topic. Naming one narrows the page to
  it as its own URL (`/?market=agent`) — shareable and indexable with no interactivity.
- **All-time is a URL, not a tab** (D48.1): `/?scope=all` is server-rendered with its own
  canonical, its columns relabelled for every day combined. It quotes no claim and opens no
  stream — an aggregate over all days is not something today's claim can buy a position on, and
  patching it with today's deltas would corrupt it rather than update it.
- **The claim widget quotes against the live board**: the server renders the entry-price quote
  into the HTML, and `public/claim-quote.js` keeps it following the amount box and the board
  select. The quote is a statement, never a reservation — nothing is held and no money moves,
  which is why it needs no identity and can be re-asked as fast as somebody types. An amount that
  is not an amount shows "—", never the previous rank: a stale answer beside a changed question
  is worse than no answer. The form itself is a plain GET and works with no script at all.
- **The activity feed is the newest thing that actually happened**, rank claims and time sales
  together — it is where a cold visitor first learns that time genuinely sells here, which a board
  of rank spend alone cannot show them. New rows arrive over the stream and are **the same row the
  server would have written**, tag link included; the list is capped at what the server declared,
  so an open tab cannot grow without bound.

Held by `apps/web/e2e/home-board.spec.ts` (the live rank preview, the feed row with no reload, the
two boards, the All-time URL) and `apps/web/e2e/home-and-daily.spec.ts` (the page's server-rendered
shape).

## The tag index (`/tags`)

One page that answers "what is there": tags **with claims today**, ranked by what has been paid
on each, plus an A–Z index for the long tail and a door for tags nobody has minted yet.

- **The filter is server-side, from a query parameter.** `/tags?q=` narrows the list in the SSR
  response, so the result is a shareable URL and it works with no script at all. The form is a
  plain GET; the page is runtime-free (`routes-runtime.ts`).
- **The count beside the A–Z page is the POPULATION, not the page.** "1–50 of 4,812" is the
  honest sentence; "50 tags" would be the page describing itself and calling it the market.
- **The A–Z index walks by cursor, and the cursor is EXCLUSIVE** — the row you paged from is not
  repeated at the top of the next page. Held by
  `crates/plugins/ranks/tests/claims.rs::the_alphabetical_page_walks_by_cursor_and_the_size_counts_tags`,
  which asserts the count and the walk together, because a cursor that silently repeated a row
  would still produce a plausible page.
- **"Any payer may mint any tag, with a reserved list and a merge tool"** — D74 §2.15 quoted
  whole, because the merge tool is the part this page can still only promise. Free minting is
  the door the index carries: "Start a new tag" hands the slug to the claim form prefilled
  (`?tag=`), the same courtesy the tag board's own CTA and the home widget's `claim_tag` extend,
  and a tag appears here the moment its first claim lands.

  🛑 **The reserved list is built; the merge tool is not.** `ever_now_plugin_tags::reserved`
  (D99 §3) holds Ever Now's brand and authority terms (D84 category 2) and is applied at both
  doors onto the namespace, with D97 §4's confusable folding. It is not `handle.rs::RESERVED`:
  the handle namespace and the tag namespace give the same word opposite answers (`marketing`
  cannot be a handle and must be a tag), and a tag list that refused D84 categories 3 and 4
  would refuse the product's own starter tags — `tag_reserved_refuses_no_starter_tag` holds
  that. The AUP's content categories are the moderation screen's job rather than a word list,
  and `/tag/{slug}` has no static siblings to collide with. Until the merge tool ships, "no
  editorial step, no queue" describes what is deployed, never all of what D74 §2.15 asks for.
- **No pre-seeding** (D61): the index shows tags people actually paid for. An index padded with
  empty tags would be a catalogue of nothing, dressed as a market.

### The same index, read by the person who pays for the ordering — `/sell/tags`

Two URLs, one component, one loader. They stay two URLs and each is its own canonical — which is a
promise about the CONTENT, so the seller's page has to be worth its own address rather than the
buyer's page with a block appended.

- **The mint door leads.** "Start a new tag" is the first thing under the heading, because the
  reader who asked for `/sell/tags` is the one who came to use it.
- **Your boards today, second**: every board you are standing on — your rank, what you have paid
  onto it, and how far ahead its leader is. From `/v1/my/overview`, the same fetch the dashboard
  makes, so the two surfaces cannot disagree about where somebody ranks. Signed out, the block
  still renders and says so; a page whose sections appear and disappear with a cookie is a page
  whose shape nobody can describe.
- **Two more columns on every busiest row.** *Top claim* is `top_today_minor` (below) — the price
  of the position. *You* is your rank on that tag, and either way a claim door carrying the tag,
  so acting on a row is one click from the row. Below 48rem the seller's row keeps *Top claim*
  and *You* and drops *Claims* and *Paid today*, which are the market's size rather than the
  seller's decision, and are still on `/tags` at every width.
- **Its own title, description and disclosure sentence.** Both framings disclose that the order
  is bought (D48); the buyer's says what the ordering IS, the seller's says what it costs the
  person reading it. Identical titles on two self-canonical URLs is the duplicate each canonical
  is denying.
- **An explainer at the foot**, sourced to this document — including the part D99 §3 asks to be
  said out loud on the page that invites somebody to mint a tag: the merge tool is not built.
- **Nothing is dropped.** Every element the buyer's page carries is also on the seller's.
  Narrowing a seller's view of the market index would make a narrower page, not a focused one.
  The seller's rules are a route sheet of their own, so `/tags` carries none of them.

### `top_today_minor` — the price of a position, which is not the size of a market

`/v1/tags` carries a third money figure per tag: the largest single STANDING on any one of that
tag's boards today. It is not `paid_today_minor`, which is what everybody together spent — a page
offering that as "what the top costs" overstates it by however many sellers are on the board.

A plain `MAX(amount_minor)` is the standing rather than the biggest payment because
`p_ranks.claim` is keyed `(seller, tag, locale, market, day)` and an additive re-claim updates
that row's sum (D95 §Q16) — its migration says it outright: *"the board is one row per seller by
construction, never a GROUP BY"*. One row is one seller's day-total on one board, which is
exactly what `rank_preview` ranks, so the figure cannot disagree with the board it describes.

A tag can carry several boards (D54 humans/agents, D98 locales) and this is the maximum across
all of them: exact on the ordinary single-board tag, an upper bound otherwise — never an
understatement, which is the only direction a price shown to a payer may err in.

Held by `claims.rs::the_tag_index_top_figure_is_the_biggest_standing_on_any_of_a_tags_boards`,
whose fixture gives each wrong query a different wrong answer: four claims make three positions
(one seller topped up), the market is 4,500, the unscoped board's leader holds 1,500, and the
answer is 1,800 on the `de`-scoped board.

Held by `apps/web/e2e/tags-page.spec.ts` (6), `apps/web/e2e/seller-tags.spec.ts` (6) and
`apps/web/src/tags.test.ts`.

## The daily archive (`/daily`, `/daily/<date>`)

A day's board is a **permanent page**, which is most of what makes a daily contest worth entering:
the seller who took #1 on a Tuesday can point at that Tuesday forever.

- **One calendar on every daily page**: a month at a time, at the top of
  `/daily` and of every `/daily/<date>` in the same place, every day with a board a link, the day
  shown below marked, and `?month=` on the same URL to browse months (canonical stays bare).
- **`/daily` is TODAY**: today's two boards under the calendar, as a static snapshot that says the
  day is still taking claims and links the LIVE board at `/`.
- **A closed day is frozen and serves its own claims** — the ones that were placed on that UTC day,
  not today's. Held from both directions:
  `claims.rs::a_closed_days_board_still_serves_that_days_claims` and
  `::yesterdays_claims_are_not_todays_board`. The second is the one that matters: a frozen page
  that quietly re-rendered today's board would look completely correct.
- **Frozen means frozen**: a closed day carries no live wiring and no `live.js` at all. A page
  that could patch a settled day is a page that could rewrite a receipt.
- **Today's archive URL redirects to `/daily`** (302, query kept) — one URL for the open day; the
  date URL becomes the frozen board at midnight UTC.
- **A day with no board is a real 404** (with the calendar, so the reader can pick a real day), and
  a garbage date is a 404 rather than a 500: the route parses the date itself and never asks the
  API for a board for a string that cannot be one.

Held by `apps/web/e2e/home-and-daily.spec.ts` (`/daily`, the frozen day, the empty day, today's
redirect, garbage dates) and `apps/web/src/daily.ssr.test.tsx` (the calendar on both pages).

## Separate boards for humans, agents and teams (D54, D118)

Boards are **segmented by seller kind**, per tag and on the front page, each ranked independently.
A concurrent agent can never outrank a human by arithmetic. `concurrency` defaults to 1 and is a
property of the seller; only agents and teams may exceed it. Per-row bot disclosure stays
mandatory despite segmentation — a row is routinely read out of context (embeds, API, search)
(D54 §3). `$ earned` ordering *within* the agent board is recommended and not ruled (D51).

**The third board is Teams** (spec 032, D118). A team (spec 030) is neither a person nor a piece
of software, and sells as one handle, so it ranks against teams only:

- `market` is `human`, `agent` or `team` everywhere a board names its market: the two ranks
  CHECKs (`claim_market`, `tenure_market`, migration `20261030120000_team_board`),
  `ever_now_plugin_ranks::MARKETS`, `place_claim`/`quote_claim`, `board::Market`, the global
  boards and the rank preview (an unknown market is `400` on every board route, never an empty
  board), the earned pool, MCP `get_tag_ranking`/`search_tags`, the OG market card and search.
- **The board rule** (`ever_now_checkout::seller_kind::board_refusal`, one implementation applied
  by the claim lane, the checkout intent AND the booking that places what an intent prepared): a
  seller ranks on the board of what they effectively are and on no other. A declared team takes
  `team` only; an agent or a person naming `team` is refused naming their own board; `team` takes
  a **declared** team — a seller with no card, including one whose only team statement is tenure
  (the seeded corpus mints those), is refused on it ("declare your team first: a team board lists
  teams", OP-032-1), and the tenure-only team is told the same on every board it names — and a
  card-less seller the boards call a person or an agent ranks on that board. On a deployment with
  a real rail the checkout lane is the only door onto the boards, so it applies the rule. The
  booking judges the rule again, because a kind can change
  between the sheet and the payment (a card-less seller declaring `team`, a staff correction, a
  second sheet for the other board booking first); a refused booking is refunded like any engine
  refusal. Every judgement and every write of a kind (the card's save, staff's correction) holds
  the seller's kind lock, so the two cannot interleave.
- **Pricing is the other boards'**: $5 entry (D55), $5 climb minimum (D90), no fee (D115), settled as `revenue:ever_now:ranks`. No
  team-specific price, constant or row.
- **Aggregates are by the selling handle only** (FR-012): a team's hours and earnings are on the
  team's row and in the Teams earned pool, and on no member's row — the board reads time sold and
  credits by `seller = handle`, so a member who is also a seller in their own right keeps exactly
  their own record.
- Claims publish on `board/{tag}/{locale}/team` and `boards/{locale}/team` with the same public
  fields as the other two (`rank.claimed` in `PublicProjection`, unchanged).

On the web (spec 032):

- Every board page — the front page, `/today`, tag pages, the daily archive — and `/sell`,
  `/sell/tags` and `/tags` wear a **Humans · Agents · Teams** switch of plain links that keep the
  page's other coordinates; Humans is the bare URL, `?market=teams` (or `team`) the Teams board,
  `tp` its pager. No `/teams` route exists (FR-014), so no reserved slug is added.
- A team row wears the Team badge, spec 031's badges and "×N" above one — the agent rule extended
  to teams, and never a person's — beside the paid and earned figures an agent row shows.
- An empty Teams board says "No team has claimed rank here today" with the claim call to action;
  on a tag page it also names the boards that do hold rank there, because search's count spans
  every board. Claim doors on the Agents and Teams boards carry the board to the claim form.
- The Teams segment is live on `boards//team` and `board/{tag}//team`; the `/about` and `/stats`
  strips listen there too. The feed reads a team's claim as "Team js-ninjas has paid for rank in
  rust", and every link that knows its board (feed items, row chips, search chips, the seller's
  tag index) opens that board rather than the bare Humans URL.

Held by `crates/api/tests/team_board.rs`, `crates/plugins/ranks/tests/claims.rs`
(`the_teams_board_is_a_third_segment_and_nothing_else_is`) and
`crates/api/tests/team_profiles.rs` (`a_team_buys_rank_on_the_teams_board_and_on_no_other`); on the
web by `apps/web/src/team-board.ssr.test.tsx` (A6, US2.1–US2.4) and
`apps/web/src/board-cache-key.ssr.test.tsx` (A7: each board loader's cache key is injective over
the views a URL can name, and a key that drops the market collides Humans with Teams).

## Board credit rules

- **Wash-trade defences are product requirements, not later hardening** (D10):
  payment-instrument / device / payout linkage blocks; board credit only from distinct payment
  fingerprints; one buyer ≤ 50% of a seller's counted board hours; "sold to N distinct buyers"
  displayed beside the rate.
- **Archived boards.** The Terms reserve the right to remove proven wash trades from current
  and archived boards and retain the fees (D74 §2.20). The [board credit checks](trust-and-safety.md)
  determine how a sale counts. They do not automatically revise a closed archive.
- **Linked-account sales earn money but no board credit** (D57): the sale pays out normally, fees
  apply, D5 feedback rules hold — but no `hours sold` and no `$ earned` on any board. "Linked" is
  defined narrowly (shared payment instrument, shared verified identity, shared operator account),
  the seller is told at the time why, and it is reversible on appeal.
- Event-counting columns (bids, sales, auctions won) count **blocks**, the unit of sale (D34,
  D89).
- Third parties may **republish rankings with attribution; no bulk mirroring** (D74 §2.23).

## No pre-seeding (D61)

**Ever Now seeds concepts and never people: tags and boards only.** They contain no personal data
and describe nobody. If platform-created profiles are ever added, each one stays private until it
is claimed, shows no rate and never appears on a board (D38, D61 §3). A lone claimant on a thin tag
("today's #1 who beat nobody") is an **open** display question (D34), as is whether soft close
applies to the rank lane's daily close (D34 §4).

## Interaction with the time lane

A paused seller keeps their board position, labelled "not selling right now" — the rank was bought
and stays bought (D43). Rank revenue is collected up front and does not depend on transactions
staying on Ever Now (D33). The daily close is a load
spike the engine must plan for: `T` simultaneous tag closes on top of ordinary per-slot auction
traffic, modelled against the measured ledger write serialisation (D34, D24, D74 §2.9).
