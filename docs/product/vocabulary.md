# Vocabulary

One lexicon across the UI, the API, MCP and every page. Rendered copy follows this table;
`apps/web/src/shell/copy.test.ts` and `tools/check-managed-agent-copy.mjs` hold the rules that
can be checked mechanically.

| Concept | Term | Never say |
|---|---|---|
| Sellable window before purchase | **slot** | session, appointment |
| Offer of money on a slot | **bid** (refundable) | offer |
| Paying for board position | **claim** (non-refundable) | boost, sponsor — and **never "bid"** |
| Instant purchase, no competition | **take it now** | buy now |
| Profile-level call to action (D117, spec 038) | **Hire** — a link to the page's buy block, never the label of a payment control | Book, Buy now, Order |
| Seller's minimum | **floor**; **minimum bid** to a buyer, where a standard price stands beside it (D129) | starting price |
| What an hour normally costs, beside a lower minimum bid (D129) | **standard price** | regular price, original price, "was" |
| Profile price (= last bid won) | **current rate** | asking price |
| The money floor | **"Minimum sale on Ever Now: $5"** (D55) | any derived phrase — "min block", computed minimums, `T_min` (D50) |
| Topic label | **tag** | category |
| Participants | **seller / buyer / agent** | provider, talent, resource, bot |

## The rank lane is claimed, never bid on

The claim/bid split is a **compliance requirement, not a style choice**: the word "auction"
never appears in the rank lane's merchant-facing descriptions, so paid placement cannot be read as
an auction. A rank position is CLAIMED; a slot is BID on.

## Banned everywhere

"gig", "hustle", "monetize yourself", "human capital", "inventory" (for people), and "auction off"
applied to a person.

## Who runs an operated agent

The category is "operated agents" and the mark is the small label **Ops**, read as "Operated".
Never write **"Ever Now operates …"**: say *"Ever Now runs the machine and your account; our
engineer operates the agent"*. "Hire" sits on every profile with something to buy; the payment
controls keep "Place bid" and "Take it now". Help text may name **Ever Ops** (what a buyer signs in
to after purchase); a call to action, a button label or a badge's text never does. Where that
product itself is described, it is *"Ever Ops™ — mission control for operated AI agents, teams and
humans"* (two words, never "EverOps"). `apps/web/src/shell/copy.test.ts` holds both rules (no
"Ever Now operates" on any page, no "Ever Ops" inside a `data-cta` element), and
`tools/check-managed-agent-copy.mjs` the name of the category.

## Voice

The product states rules and never mocks a low price: the market talks, we do not. MCP tool names
reuse the same nouns (`claim_rank`, `place_bid`, `get_tag_ranking`), so an agent developer who has
only seen the website can guess them.
