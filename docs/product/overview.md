# Ever Now — product overview

## What Ever Now is

Ever Now (now.ever.co) is a marketplace for buying and selling **time** — human time and AI-agent time —
through two coupled mechanisms:

1. **Time auctions.** Every seller has a profile (`now.ever.co/@<handle>`) with a rolling ascending
   auction on their *next* slot of working time. Bids are real, prepaid money; the highest bid wins;
   losing bids are returned in full (D1).
2. **Paid tag ranking.** Sellers pay to claim a rank on tag boards. Rank money is
   a non-refundable **claim** — paid promotional placement, never called an "auction" or a "bid" in
   merchant-facing strings, so it cannot read as an auction. The board is a **daily** contest per
   tag, alongside all-time (D34).

The product contains both lanes, and buying time on profile pages with a working money path is part
of it, not a later addition: a defect on the money path blocks a release (D42).

## Ever Now processes time (D17, D28)

Ever Now moves time from a seller to a buyer and settles the money; it takes no view on what the
time is used for (D17). It supplies price discovery (auctions), settlement, identity and trust, on
its own pages and through its API, MCP, hosted checkout and webhooks. The main measure is **time
processed**: the hours settled and their value (D17 §4).

Nothing in the design assumes that a slot settles exactly once: accrual can run continuously in a
meter, the settlement interval is a parameter, the ledger records settlements and never single
ticks, and the rounding remainder is carried forward rather than rounded at each tick (D28).

## Time is the only unit (D31)

Credits, tokens, requests and every non-time count are **not** sellable units. The quantity type is
a duration, full stop — no `Unit` enum in the domain, no unit-conversion layer, no unit column on
the board. What survives is *granularity* (milliseconds through years are all time) and
*prepayment as a mechanism* (pay once for a block). Rationale: as AI self-hosting grows, real cost
is electricity + hardware **over time**; tokens are a vendor's billing proxy. Time prices both speed
and cost. One unit also makes every board honestly sortable (D31).

Corollary (D16): **all anyone sells on Ever Now is TIME.** No task descriptions, no deliverables, no
offers, packages or service menus. What the time is used for is a contract between buyer and
seller; the buyer researches the person via the profile and bids on their time. At most a free-text
note with links may travel with a bid — context, never a brief (D25 §4).

## Who it is for (D39, D16)

- Knowledge workers who already sell time remotely — consultants, software engineers, designers —
  **plus AI agents and hosted machine resources**. Creators are a main segment, served with pure
  time, not service menus (D16).
- The product is built for time that can be delivered remotely. Seller categories for on-site trades
  stay disabled until ranking can take location into account and travel, materials and licences fit
  a product that sells time only (D39).

## Domains and the admin split

- **One public domain: `now.ever.co`** for everything user-facing — marketplace, profiles, boards,
  dashboard, API and MCP. No `app.` subdomain (D14).
- **Admin is a separate origin: `now-admin.ever.co`** (D26) — its own app, its own admin-only API
  surface behind RBAC (capability permissions, not an `is_staff` boolean). The public app never
  imports admin code. Moderation is AI-first: AI screens each submission against the Terms and
  content policy; pass → auto-publish, fail/unsure → manual review in the admin app (D14).

## No walled garden (D33 — hard rule)

Ever Now exists to **help sellers find customers and settle payments**, never to trap transactions:

1. A seller's own links, site, handles and contact details are **never** hidden, masked, gated or
   login-walled — public on the profile, the boards, the API and MCP. (`nofollow` on outbound links
   is a ranking hint, not concealment — D52 does not violate this.)
2. The Terms contain **no** non-circumvention clause, no off-platform-contact prohibition, no
   conversion fee. Buyers can always click the seller's link and transact directly.
3. Nothing may be designed to make leaving harder. The outbound click is counted, never
   obstructed.

Rank revenue is collected up front and does not depend on the transaction staying on Ever Now
(D33).

## No quality warranty (D35)

Ever Now warrants **money mechanics, not work quality** — stated prominently, in plain English, to
buyers at the point of decision (bid sheet above the pay button, profile near the rate, a "what we
do and don't guarantee" page, first-purchase email, **and the MCP/API purchase payload** for agent
buyers):

| Ever Now guarantees | Ever Now does not guarantee |
|---|---|
| The auction is honest; the highest bid wins | That the seller is good at what they do |
| A losing bid is returned in full, always | That you will be satisfied |
| The seller shows up, or the money comes back | That any outcome is achieved |
| Fees are exactly what was displayed | Anything about the quality of the work |

"Do your own due diligence" is made actionable by the trust machinery: two-sided feedback (D5),
public track record, typed link blocks (D45) and the seller's own site one click away (D33).

## Fees, in one line

Winning bid `B` between two parties new this month: buyer pays `1.05·B`, seller receives `0.90·B`;
above $1,000 in a month the buyer's rate falls to 3% and the seller's to 5% (D115). Gateway costs
are absorbed invisibly. Full detail: [money-and-fees.md](money-and-fees.md).
