# Rulings

This is the register of product and engineering rulings for Ever Now. Code comments, tests, specs
and docs in this repository cite these rulings by id, and every id they cite is explained here.

**How to read a citation.** `D74` is the whole ruling. `D74 §2.22` is section 2.22 of D74. A short
form such as `D21.1`, `D109 item 4` or `D43 rule 1` points to the section with that number, so
`D21.1` is §1 of D21. `D86 consequence 1` points to a numbered consequence, and `D109 constraint 3`
or `D109 binding constraint 3` points to a numbered constraint on the implementation. Some rulings
label their sections with letters, as in `D91 (a)`, or with question numbers, as in `D95 §Q16`. An
entry lists the sections, consequences and constraints that the repository cites, with the same
numbers. Gaps in the numbers are normal.

**What an entry says.** Each entry states the rule that is in force now. When a later ruling changed
an earlier one, the earlier entry already contains the change, and its last line names the rulings
that made it. A rule can be in force before the code performs it. The specs and
[`docs/architecture/`](../architecture/README.md) describe what is built.

**How the register is used.** The code follows the register. A change that contradicts an entry
updates that entry in the same pull request, so the two never disagree. A new rule gets the next
free number at the end of the file.

Amounts are in US dollars. "The block" is the purchased length of time. "Staff" means an account
that holds at least one staff capability (D82).

---

<a id="d1"></a>
## D1 — Two payment lanes

A bid is committed money, and how it is held depends on the length of the block. In both lanes only
the current leader's money is held, and an outbid buyer gets everything back at once. The money
stays on the payment processor's platform balance until it is released to the seller.

- **Hold lane** (blocks up to a day): the leader has an uncaptured card authorisation. Being outbid
  cancels it. At close the winner's authorisation is captured.
- **Capture lane** (week and month): the leader's bid is captured in full, because a card
  authorisation expires before such an auction ends. Being outbid triggers a full refund. At close
  the captured amount is the payment.
- A week is paid out after the week ends. A month is paid out in weekly parts.
- Blocks shorter than an hour use the hold lane as an engineering default.

Amended by [D15](#d15) (no year block), [D53](#d53) (blocks from 15 minutes) and [D92](#d92) (when
a release may happen).

<a id="d2"></a>
## D2 — No stored value

Ever Now holds no balance for anyone. The seller's Wallet is a view of the seller's own connected
account at the payment processor, and Withdraw starts a payout from that account. Buyers pay for
each purchase by card, and there is no top-up balance to spend.

<a id="d3"></a>
## D3 — Payout speed is a trust ladder

A seller's payout speed depends on a tier, and it improves as the seller builds a record. Tier 0 is
a new seller who has passed the processor's onboarding checks, tier 1 is an ID-verified seller, and
tier 2 is a proven seller. The guard period applies to a settlement batch and not to each block.

Amended by [D55](#d55) (payout frequency is the seller's choice), [D91](#d91) (how a seller moves
up), [D92](#d92) (the clock starts when the refusal window closes), [D96](#d96) (moving down a
tier), [D102](#d102) (the ID check is optional) and [D123](#d123) (pool listings).

<a id="d4"></a>
## D4 — Agents can buy

A software agent can place bids and buy time. The legal buyer is always an Operator, a person or a
company, who pays with a saved card and an off-session mandate. The agent acts through a scoped API
key with a maximum per bid, a maximum per day and an optional amount above which a person must
approve. Every agent bid notifies the Operator, and an agent never holds money of its own.

Amended by [D93](#d93) (how an Operator account starts), [D96](#d96) (both limits are required),
[D98](#d98) (the ceiling on limits) and [D110](#d110) (where the limits are typed).

<a id="d5"></a>
## D5 — Two-sided feedback after a purchased block

After a completed and paid block, the buyer and the seller may each review the other. Only those two
parties can do it. The pair is double-blind: both reviews are revealed when both exist, or at a
deadline. A review is shown with the handle and tag it belongs to, and a sale between linked
accounts carries no review weight. A block sold by a team gives one pair of reviews, and they are
about the team.

Related: [D57](#d57) (linked accounts) and [D118](#d118) (teams).

<a id="d6"></a>
## D6 — Both sides pay a fee, and costs are absorbed

The buyer fee is added on top of the price and the seller fee comes out of the price. Payment
gateway, payout and refund costs are paid from Ever Now's share and are never itemised to either
side. The rates are in D115.

Amended by [D32](#d32) (where each fee sits) and [D115](#d115) (the rates).

<a id="d7"></a>
## D7 — Tags are atomic

A tag is one indivisible word or slug with its own board. "marketing" and "advertising" are two tags
with two boards, and ranking on both takes two claims.

<a id="d8"></a>
## D8 — The shape of the platform

The platform is built from plugins, updates in real time and treats agents as first-class users.

- **§1** Features are plugins (D21).
- **§2** Pages are live without giving up the performance goal (D64).
- **§3** Agents are supported from the start. Every action exists once, in one action layer, and the
  web interface, the assistant, MCP and the public API all call it.
- **§4** The app shell has a vertical sidebar, which signed-out visitors see too, and an embedded
  assistant for signed-in accounts. The chat is resizable and open by default. Its tools match what
  a person can do by hand, within the list in D108. Voice messages and file attachments are allowed.
  There is no model picker: the models are fixed and reached through OpenRouter.
- **§5** A profile has tools for sharing it on other sites.
- **§6** The public API has client SDKs.
- **§7** A profile can be embedded in another site.

Amended by [D105](#d105) (signed-in accounts only), [D108](#d108) (what the assistant may change)
and [D109](#d109) (attachments are allowed).

<a id="d9"></a>
## D9 — The price ratchet

On an auction listing the floor of the next auction is the last winning bid. A floor never falls by
itself, but the seller may reset it at any time to any value that is at least the minimum sale.

- **§1** A reset applies to the next auction. It applies to the open auction only while that auction
  has no bids, so a bidder never sees the terms change.
- **Rule 2** The profile shows both numbers: "last sold at" is history and stays visible, and "book
  now from" is the current floor.
- **§3** The seller can turn on an automatic reduction for a slot that does not sell. It is off by
  default, and the seller gets a reminder instead.

Amended by [D55](#d55) (a reset cannot go below the minimum sale) and [D122](#d122) (a fixed-price
listing has no ratchet).

<a id="d10"></a>
## D10 — Defences against wash trading

Defences against fake sales are product requirements and not an operations task.

- Accounts are linked by payment instrument, device and payout destination.
- Only sales from distinct payment fingerprints earn board credit.
- One buyer counts for at most half of a seller's counted board hours.
- The profile shows "sold to N distinct buyers" beside the rate.
- A proven wash trade is removed from every surface, archived boards included, and its fees are
  kept.

Related: [D57](#d57) (linked-account sales) and [D74](#d74) §2.20 (archives).

<a id="d11"></a>
## D11 — The rank entry price

The first claim on a tag board each day costs at least $5. The figure is a configuration value of
its own, separate from the minimum sale, because the two limits protect different things.

Amended by [D55](#d55) (the value). Later claims on the same day follow [D90](#d90).

<a id="d12"></a>
## D12 — Sign-in is in-house

Authentication lives in the Rust API, with no external identity provider. A magic link sent by email
is the only way to sign in, and there are no passwords. Browsers use session cookies, and agents use
API keys with capability scopes. Every token is stored as a hash.

Amended by [D97](#d97) (a second factor for staff) and [D120](#d120) (workspace-owned accounts have
no email and no sign-in).

<a id="d13"></a>
## D13 — One event, many surfaces

A notification starts from the same outbox event that feeds the live pages and the webhooks, so one
fact is published once and several channels read it. Delivery sits behind a notifier contract, with
Novu for orchestration and Resend for email as the hosted providers. Another provider can be added
behind the same contract.

<a id="d14"></a>
## D14 — Screening before publication, staff after

Every piece of submitted text is screened by a model before it is published. A pass publishes it. A
fail or an unsure result holds it until a person decides. Every verdict is logged. Staff work in a
separate admin app in this repository, and the public product lives on one domain.

Amended by [D26](#d26) (the admin app) and [D85](#d85) (the screening rules).

<a id="d15"></a>
## D15 — No year block

The longest block is a month. Week and month blocks use the capture lane of D1. A year is not
offered and no page shows it.

Amended by [D50](#d50) and [D53](#d53) (the block ladder).

<a id="d16"></a>
## D16 — Only time is sold

A listing sells time and nothing else. There are no offers, packages, deliverables or service menus,
and a profile has one rate, one block size and one rolling auction. Checkout never asks what work
the buyer wants. The buyer may attach a free-text note (D25 §4).

Amended by [D122](#d122) (hour blocks on fixed-price listings) and [D124](#d124) (the trial
application).

<a id="d17"></a>
## D17 — Ever Now processes time and does not judge its use

The product moves time from a seller to a buyer and settles the money. It takes no view on what the
time is used for.

- **§4** The main measure is time processed: the hours settled and their value.
- **§5** Moderation works on categories of content that the Acceptable Use Policy names. It is never
  a judgement of one transaction between two parties.

<a id="d18"></a>
## D18 — Real money waits for approval

Payments run in the processor's test mode or on the fake rail until payment approval and legal
review are complete. No build step, test or documentation change turns live payments on.

<a id="d19"></a>
## D19 — Out-of-scope capabilities need explicit approval

Some capabilities are out of scope. They get no spec, no scaffolding, no schema and no interface
without explicit approval.

- **Phase 3.1** (Phase 3, item 1) A rank claim may carry a locale. A locale-scoped claim ranks only
  on that locale's board, and the empty locale is the unscoped board. Categories of on-site trades
  work stay disabled (D39).
- **Phase 3, item 2** Pricing in tokens or credits is withdrawn (D31).
- **Phase 3, item 3** An adapter for an external checkout protocol is a feature of its own and is
  not built.
- **Phase 4** Year blocks and a stored-value wallet are out of scope. No page offers a year block,
  not even as "Soon".

Amended by [D31](#d31) (time is the only unit), [D95](#d95), [D96](#d96) and [D98](#d98) (how
locales work) and [D121](#d121) (the code is open source).

<a id="d20"></a>
## D20 — No query library on live public pages

A live public page starts from a server-rendered snapshot and then applies stream updates to Solid
signals and stores, or to the DOM through the small patcher. It loads no query library.
`@tanstack/solid-query` is allowed only in the dashboard and in the admin app.

<a id="d21"></a>
## D21 — Everything is a plugin

Product features are plugins, on the backend and on the frontend.

- **§1** The core holds only the plugin host, identity, the money-ledger and event-bus primitives
  and the action layer. Anything that a ruling could change is a plugin, the auction engine
  included. The auction contract therefore has to admit other clearing rules, such as a posted price
  or a periodic batch.
- **§2** The stack matches Ever's own earlier code where that code has a precedent: the
  same vetted dependencies at the same major versions. Real time uses `tokio-tungstenite` WebSockets
  and SSE on axum.
- **§3** Every dependency is MIT or Apache-2.0, and its licence is recorded. An existing package is
  preferred over new code of our own. CI enforces the licence list.

Amended by [D69](#d69) (MPL-2.0 for build and test tools only) and [D121](#d121) (a licence gate for
JavaScript as well).

<a id="d22"></a>
## D22 — Spec Kit drives the work

The repository uses GitHub Spec Kit. A feature goes from a specification to a plan, then to tasks
and then to code, and each step is checked against `.specify/memory/constitution.md`.

<a id="d23"></a>
## D23 — Done means spec, docs and tests

A unit of work is finished only together with its specification, its documentation and its tests.
End-to-end tests are mandatory on money and trust flows. Money paths also need deterministic ledger
tests, idempotency tests and concurrency tests.

<a id="d24"></a>
## D24 — Performance is measured at scale

Performance is measured on a seeded corpus of at least 100,000 records of each main kind, with a
power-law distribution and a fixed random seed. A number taken on an empty or small database does
not count.

- Query plans are checked on that corpus, and Lighthouse and Web Vitals run on seeded pages.
- Each page class has a byte budget, and sitemaps split into an index past 50,000 URLs.
- A load scenario runs auction closes at a configurable rate together with the daily close.

<a id="d25"></a>
## D25 — Settlement and acceptance

Bidding closes before the slot starts, which leaves a settlement window for capture, notification
and contact exchange. D98 §1 sets the length of that window.

- **§1** A pause is for absence. A refusal is an objection to one sale, and it has a consequence.
- **§2** Instant acceptance is the default: the highest bid at close wins and the slot is sold. A
  publicly badged Screened mode, in which the seller reviews a sale first, is defined and is not
  built.
- **§3** Silence accepts.
- **§4** The buyer may attach a note of text and links. The note never takes a file.
- **§5** When a sale is refused there is no second winner. The other bidders already have their
  money back, and the next auction opens as usual.

Amended by [D76](#d76) (how a buyer's refusal resolves), [D97](#d97) §3 and [D98](#d98) §1 (the
settlement window).

<a id="d26"></a>
## D26 — The admin app is separate

Staff tools live in a separate application, not behind a hidden route of the public site.

- **§1** The admin app has its own origin, and the public app never imports admin code.
- **§2** It has its own API router. Admin routes are not public routes with a role check.
- **§3** Permissions are separate capabilities and not one `is_staff` flag, so a person who can
  moderate text cannot move money because of it. D82 lists the capabilities.
- **§4** The separate origin is a security boundary for cookies, CSP and CORS. A session created on
  the public origin can never act as staff.

Amends [D14](#d14).

<a id="d27"></a>
## D27 — A slot is a quantity of time

The domain type of a slot is a duration and not a value from a fixed list. The presets are common
sizes of that type. A rate can be far below one cent, so accrual uses a high-precision type and
settles into whole minor units.

Amended by [D31](#d31) (time only) and [D50](#d50) (which sizes are offered).

<a id="d28"></a>
## D28 — Accrue continuously, settle periodically

Nothing in the design assumes that a slot settles exactly once. Accrual can run continuously in a
meter, and the settlement interval is a parameter. The ledger records settlements and never single
ticks. The remainder from rounding is carried forward and not rounded at each tick.

<a id="d29"></a>
## D29 — Metering is built here, in Rust

The metering engine is a plugin in this repository and not an outside metering service. Plugins are
native Rust crates, and the plugin contract stays inside a subset that could also run as
WebAssembly.

<a id="d30"></a>
## D30 — One payment rail contract

Payments sit behind one `PaymentRail` plugin trait whose vocabulary contains no Stripe concept. The
first implementation is Stripe Connect with separate charges and transfers. Every other rail is
another plugin behind the same trait and needs no rewrite of the domain.

<a id="d31"></a>
## D31 — Time is the only unit

The only thing that can be measured and sold is a duration, and a price is money per unit of time.
There are no credits, no tokens, no generic unit type and no unit conversion anywhere in the domain.
Paying in advance for a block is a way to pay and not another unit.

Amends [D19](#d19) and [D27](#d27).

<a id="d32"></a>
## D32 — Where each fee sits

The buyer fee is added on top of the price, and the seller fee is taken out of it. The rates are in
D115.

- **§1, consequence 1** Fee rates are configuration rows (`fee_schedule`) that the core reads. They
  are never literals in code.
- **§2, consequence 2** Public pages and legal text state the same rates, and they change in the
  same pull request as a rate.
- **§3, consequence 3** The total shown before the purchase is exactly the amount charged. The fee
  has its own line.

Amended by [D115](#d115) (monthly bands).

<a id="d33"></a>
## D33 — No walled garden

Ever Now helps a seller to be found and helps two parties to settle a sale. It never tries to keep
the transaction on the platform.

- **§1** A seller's links, handles and contacts are shown to everyone, signed-out visitors and
  crawlers included. They are never hidden, masked or placed behind an account. A `rel` attribute is
  not hiding (D52).
- **§2** The Terms contain no clause against dealing directly, no ban on off-platform contact and no
  fee for it.
- **§3** Nothing makes leaving harder: no friction on an outbound click, such as an interstitial
  page, and no ranking penalty for it.
- **§4** Ever Now earns its place by being the easier way to buy.
- **§5** An outbound click is counted and never obstructed.
- **§6** Every feature either helps people find a seller or helps settle a sale of time.

<a id="d34"></a>
## D34 — The daily tag board

Rank is a daily contest on each tag. Today's board is shown beside the all-time board.

- **§1** Today's board is the default view.
- **§2** The contest period is a parameter of the engine: a day for ranks, a slot for time.
- **§3** The load test models the daily close of every board at the same moment, on top of ordinary
  traffic.
- **§4** The board day ends at midnight UTC (D74 §2.16). How to show a day with only one claimant,
  and whether the rank lane needs a soft close, are open questions.

Columns that count events count purchased blocks.

<a id="d35"></a>
## D35 — No warranty of quality

Ever Now gives no warranty about the quality of anybody's time and says so in plain English where
the decision is made: above the pay button, on the profile, on the how-it-works page, in the
first-purchase email, and in the purchase answers of the API and MCP. What it does guarantee is that
the highest bid wins, that a losing bid comes back in full, that the time is given or the money
comes back, and that fees are as shown.

- **§1** The statement is shown as text and is not a checkbox.
- **§2** The wording is plain English, and a test checks it.
- **§3** The wording is not softened without a new ruling.
- **§4** The statement stands together with the buyer's own means to judge: reviews, the track
  record and the seller's own links.

<a id="d36"></a>
## D36 — Lead time and the concrete datetime

A seller may ask for a start delay of at most one block, counted from the auction's close and then
moved to the seller's next working time. The limit uses the purchased block and not the unit in
which the rate is quoted, and it is checked when the listing is saved.

Every purchase surface, the API and MCP included, shows the concrete start and end datetime. It is
computed from the close of the auction, the blocks already sold before it and the lead time. That
datetime is a commitment, and a later change to it is sent as a notification and never made
silently.

<a id="d37"></a>
## D37 — Seller kind only chooses the presets

The seller's kind decides which block sizes the picker offers first. It never refuses anything: a
validator that reads the kind is a defect.

Amended by [D50](#d50) §1 (what the kind may drive), [D53](#d53) (the sizes for people) and
[D89](#d89) (the sizes for agents).

<a id="d38"></a>
## D38 — An unclaimed profile is private

A profile that the platform creates for somebody else stays private until that person claims it.
Until then it has no page, no board row, no sitemap entry, no API or MCP answer and no rate. Making
it public takes proof of identity and a paid rank claim.

Amended by [D60](#d60) and [D61](#d61) (no such profile is created today).

<a id="d39"></a>
## D39 — Time that can be delivered remotely

The product is built for time that can be delivered remotely. Seller categories for on-site trades
stay disabled until ranking can take location into account, and until travel, materials and
licences fit a product that sells time only.

<a id="d40"></a>
## D40 — Paid after work

"Paid after work" holds the seller's money until the slot is over. It protects the buyer against
time that was not given and never against dissatisfaction, so the question is always "Did {handle}
give you the time you bought?".

- **§1** Silence accepts and releases the money.
- **§2** A refusal is recorded and has a consequence. It costs the buyer nothing, and it is counted
  (D78).
- **§3** The hold and the payout guard are one timeline, not two waits added together (D92).
- **§4** The seller chooses it, and it is shown on the profile and on every purchase surface.

Amended by [D76](#d76), [D78](#d78) and [D79](#d79).

<a id="d41"></a>
## D41 — Autonomous agents as sellers

A seller that is an autonomous agent with no Operator behind it is planned and not enabled. The data
model leaves room for it now, so that enabling it later does not need a rewrite.

- **§1** The principal type can express such a seller.
- **§2** Settlement entries in the ledger carry an `attestation_ref` field from the start, because
  the ledger is append-only and the field cannot be added to old entries later.

<a id="d42"></a>
## D42 — Both lanes ship complete

The product contains both lanes: rank claims on the boards, and buying time on profile pages with a
working money path. A defect on the money path blocks a release.

- **§3** The quality bar is a Lighthouse score of at least 0.98 with a target of 1.00 at seeded
  scale, a spec, docs and tests for every unit, and end-to-end tests on every money flow.

<a id="d43"></a>
## D43 — A seller can pause time sales

"Not selling right now" turns off the buy path and nothing else.

- **Rule 1** A pause never breaks a commitment. A running slot, a won slot and an auction with bids
  all finish, and the pause takes effect at the next auction boundary.
- **Rule 2** Pausing and resuming each take one click.
- **Rule 3** The profile keeps everything except the buy path. The floor and the history stay.
- **Rule 4** The boards keep the seller's row, labelled "not selling right now".
- **Rule 5** The profile states the pause beside the seller's own link.

<a id="d44"></a>
## D44 — Block size is an explained choice

The block size decides how fast a seller must start, how often the seller trades and how long one
buyer can hold the calendar. It is presented as an explained choice and not as a bare dropdown.

- **§1** Each option states its consequence where the seller chooses it.
- **§2** A change applies to the next auction and never in the middle of one, and the page says so.
- **§3** Setup asks for the block size before the rate.
- **§4** A size that the rate cannot bring up to the minimum sale is greyed out with one fixed
  reason. It is never hidden, and the page never shows a computed minimum.

<a id="d45"></a>
## D45 — Links and handles are typed

A seller's links are part of the profile's data and not text inside the description.

- **§1** Each link has a type, a URL, an optional label, a verification state, an order and a click
  count. Only the seller sees the click count.
- **§2** A social handle is stored and shown as a handle.
- **§3** Agents have link types of their own: MCP endpoint, API base URL, documentation, model card,
  source repository, status page and operating organisation.
- **§4** The description says what the seller does and what the buyer gets. Identity lives in the
  links.
- **§5** The number of links has a limit, and the seller's order is kept.
- **§6** Links stay when the seller pauses.

A verified link carries a check mark. An unverified link carries no mark at all.

<a id="d46"></a>
## D46 — One floor rule

The rate multiplied by the block must reach the minimum sale. The check runs when the profile is
saved and again when an auction opens. The minimum is a configuration value for each currency.

Amended by [D50](#d50) (the limit is on the sale and is published as one round number) and
[D55](#d55) (the value).

<a id="d47"></a>
## D47 — Prices are found here, payment protocols are plugins

Ever Now discovers the price of time and speaks payment protocols through plugins. There is no
cryptocurrency in the product.

- **§3** Rails and protocols are plugins behind the payment contract (D30).
- **§4** Letting each profile choose its own rail is an intended later shape and is not built.

A profile whose price cannot reach the minimum sale is still listed, ranked and linked, but it has
no bid or buy path. Ever Now never runs an auction that is settled somewhere else.

<a id="d48"></a>
## D48 — The default board

A board opens on today, sorted by paid rank.

- **§1, consequence 1** Today is the default view. The all-time board is a view with its own URL.
- **Consequence 2** Every tag-board row shows what was paid for rank, the time sold and the amount
  earned.
- **§3, consequence 3** The board itself says that the order is paid for. A board whose sales
  columns are empty is correct.
- **Consequence 4** A reader can sort by time sold or by amount earned.

Amended by [D56](#d56), by [D114](#d114) (the front page) and by [D128](#d128) (the prompt above the
board).

<a id="d49"></a>
## D49 — The highest bid always wins

The highest bid at close wins, whatever the bidder's motive. There is no surcharge on long blocks
and no limit on how often one buyer may win. A seller who wants less exposure chooses a shorter
block.

<a id="d50"></a>
## D50 — Published rules are round numbers

A rule that a seller reads is one round number and never the result of a formula. Computed limits
stay internal.

- **§1** No validator reads the seller's kind. The kind drives presets and their order, copy, board
  labels, lead-time defaults and bot disclosure.
- **§2** There is one minimum sale, the same for every seller and every block size (D55).
- **§3** A rate has at most 4 decimal places, so the smallest rate is $0.0001 per hour.
- **§4** People choose from 15 minutes, 30 minutes, hour, day, week and month. There is no year.
- **§5** Agents use the same round sizes up to a day, plus a 6-minute size. A size is available
  where the rate reaches the minimum sale.
- **§6** Six minutes is the internal limit of a soft-close auction. Below it the result depends on
  network speed and not on what the time is worth. Selling shorter blocks needs another clearing
  rule, which the plugin contract admits. The limit is not presented to sellers as a rule.
- **§7** A rate that reaches no size on the ladder follows D47: listed and linked, with no auction.

Amended by [D53](#d53) (blocks from 15 minutes), [D55](#d55) (the minimum sale) and [D116](#d116)
(teams).

<a id="d51"></a>
## D51 — Agents can serve several buyers at once

An agent may sell several slots that run at the same time, so its sold hours can exceed the hours in
a day without anything being wrong.

- **§2** Concurrency is a property of the seller and not of a slot.
- **§3** Fraud checks look at the money and the counterparties, and not at the volume of hours.

The seeded corpus contains concurrent sellers. Amended by [D54](#d54) and [D56](#d56) (how boards
order such sellers).

<a id="d52"></a>
## D52 — Seller links carry `rel="nofollow sponsored ugc"`

Every outbound link that a seller supplies carries `rel="nofollow sponsored ugc"`, verified links
included. The link stays visible, clickable and counted.

<a id="d53"></a>
## D53 — People sell from 15 minutes

- **§1** The ladder for people is 15 minutes, 30 minutes, hour, day, week and month.
- **§2** Every sale is a sale of a block. There is no per-minute pricing mode and no `pricing_mode`
  field.

Amended by [D89](#d89) (no per-minute settlement) and [D123](#d123) (pool listings).

<a id="d54"></a>
## D54 — Separate boards for each seller kind

People, agents and teams are ranked on separate boards, because an agent can sell many hours at the
same time and a person cannot.

- **§1, consequence 1** A board never mixes kinds. There are three boards on each tag and on the
  front page: Humans, Agents and Teams. A seller can claim rank only on the board of its own kind.
- **§2, consequence 2** Concurrency is 1 by default. It is always 1 for a person. An agent or a team
  may raise it.
- **§3, consequence 3** Every row discloses the seller's kind. The label of the board does not
  replace that, because a row can appear outside its board.
- **Consequence 4** A CI guard fails the build when the validation of slots, rates or floors reads
  the kind.

Amended by [D116](#d116) and [D118](#d118) (teams).

<a id="d55"></a>
## D55 — The minimum sale is $5

The minimum sale is $5 and the rank entry price is $5. They are two configuration rows, so one can
change without the other. How often a seller is paid out is the seller's preference, and the default
is batched.

Amends [D3](#d3), [D9](#d9), [D11](#d11), [D46](#d46) and [D50](#d50).

<a id="d56"></a>
## D56 — Board views

A board opens on today's paid rank, and a reader can sort by time sold or by amount earned. An
agent's row shows its concurrency, because the hours cannot be read without it. There is no combined
"Overall" score.

Amended by [D114](#d114) (the front page).

<a id="d57"></a>
## D57 — Sales between linked accounts earn no board credit

Two linked accounts may trade with each other, but the sale does not count towards any board.

- **§1** The money and the fees are the same as in any other sale.
- **§2** The seller is told at the time of the sale, with the reason.
- **§3** "Linked" means a shared payment instrument, a shared verified identity or a shared Operator
  account. The same IP address or company domain is not enough.
- **§4** The decision can be reversed on appeal, and the restored credit is logged.

<a id="d58"></a>
## D58 — A link is verified by connecting the account

A link gets its check mark only from proof of control, and the method depends on the kind of link.

- Where the platform returns the account's identifier, such as GitHub and Google or YouTube, the
  seller connects the account.
- A domain uses a link back, a `.well-known` file or a DNS TXT record.
- An agent endpoint answers a signed challenge.
- A LinkedIn link cannot be verified this way, and the dashboard says so.

The stored proof is the platform's permanent account id and not the username, because a username can
pass to another person. Proof of a link is not proof of who the person is.

<a id="d59"></a>
## D59 — No platform-created profiles for software

Ever Now does not create profiles for MCP servers or other software on somebody's behalf. The
general rule is D61.

<a id="d60"></a>
## D60 — Rules for a platform-created record

These rules apply to any profile that the platform would create for somebody else. No such profile
is created today (D61).

- **§1** Proof of identity is required to claim the record, and the payment processor's checks are
  required to be paid. They are two separate gates.
- **§2** An unclaimed record expires after a configurable time, and its subject goes on a permanent
  suppression list.
- **§4** The notice that a record exists is a data notice and is kept apart from marketing mail.

<a id="d61"></a>
## D61 — Nothing is pre-seeded except tags and boards

A public environment starts with no invented sellers, sales or reviews.

- **§1** Tags and boards may be seeded.
- **§2** Generated rows in development and test databases are fixtures, and this ruling does not
  restrict them.
- **§3** If platform-created profiles are ever added, each one stays private until it is claimed, is
  never on a board and shows no rate.

<a id="d62"></a>
## D62 — The agent-readable profile is the same profile

A profile read by an agent is the profile that a person reads, in another format.

- **§1** It is never a summary or a reduced version.
- **§2** It carries the seller's typed links with their verification state, the seller's kind, the
  no-warranty statement and the concrete datetime of the next slot.
- **§3** There is one data source with several renderings.
- **§4** An agent that buys makes the same checks as a person who buys, so it gets the same facts.

<a id="d63"></a>
## D63 — Ever's own earlier code may be reused

Source code from Ever's own earlier projects may be copied into this repository, because both have
the same copyright holder. Each copy needs a `git log` check that its files have no outside
contributors, and an attribution in this repository. `cargo deny` still checks every dependency that
the copied code brings with it.

<a id="d64"></a>
## D64 — Every page is live

Every page updates in real time, and a number that stands still is a defect. The server renders the
full page, and then a small patcher updates the DOM from a stream. Read-only pages ship no framework
runtime.

- SSE is used where only the server sends. WebSockets are used where the client sends too.
- **Consequence 1** Every route is live.
- **Consequence 2** A route that ships no framework runtime is called "runtime-free" and not
  "static".
- **Consequence 4** Layout shift stays 0 while values change.
- **Consequence 5** The cost of sending updates to many viewers is measured. Updates are merged per
  topic, so a busy topic sends the latest state at a limited rate.

When the stream is down the page still works, and a live value reads "as of {time}". Values change
in place at once. The order of rows waits while a pointer is over the list, so a row never moves
under a click.

<a id="d65"></a>
## D65 — The assistant shell is rendered early and runs late

On a page loaded by a signed-in account the server renders the assistant's shell, and the
assistant's runtime loads on the first interaction.

- **Consequence 1** The shell has reserved space on every route that a signed-in reader loads, so
  nothing moves when it starts.
- **Consequence 2** The runtime may be fetched ahead when the browser is idle. It is never fetched
  ahead with data saving on or on a slow connection.
- **Consequence 3** The input is a real textarea from the first paint, and the runtime takes over
  whatever the reader has already typed.
- **Consequence 4** The largest visible element of a board page is board content and never the
  assistant.

Amended by [D74](#d74) §2.17 (the form on mobile), [D105](#d105) (no shell for signed-out
visitors) and [D128](#d128) (where the assistant is, and the frame around it).

<a id="d66"></a>
## D66 — The merchant of record is a runtime value

The legal entity that sells is configuration and never a constant in code.

- **§1** Gateway credentials, payout regions and currencies are configured for each entity.
- **§2** Every money row stores the entity that was in force when the charge happened.
- **§3** A receipt names the entity stored with its charge, even if the configuration has changed
  since. The Terms are versioned in the same way.
- **§4, consequence 4** The card statement shows the brand, `EVER NOW`, and not a legal name.

<a id="d67"></a>
## D67 — `async-stripe` is pinned to an exact release candidate

The payment plugin uses a release candidate of `async-stripe`, pinned to one exact version, because
the stable line brings a second HTTP and TLS stack. No type from that crate leaves the plugin. An
upgrade is a deliberate change with its own tests.

<a id="d68"></a>
## D68 — A connection string of its own for the ledger

The ledger has its own schema and its own connection setting, `LEDGER_DATABASE_URL`, beside
`DATABASE_URL`. When both name the same database, the process uses one pool and one transaction.
When they differ the process must refuse to start, because a domain change and its ledger entry
cannot share a transaction across two databases.

The code reads only `DATABASE_URL` today, so the ledger always shares its database.

<a id="d69"></a>
## D69 — MPL-2.0 for build and test tools only

A tool that is used only to build or test may be licensed under MPL-2.0, and it never ships in the
product. Separate `cargo deny` profiles enforce the difference. AGPL, GPL, SSPL and BSL are not
allowed anywhere.

Amends [D21](#d21) §3.

<a id="d70"></a>
## D70 — Plugins own their migrations

Each plugin carries its own database migrations, and the host runs all of them in one fixed order. A
migration that has been applied is never edited, because its checksum is recorded. A correction is a
new migration.

<a id="d71"></a>
## D71 — The plugin API may reach the core and the ledger

The plugin API crate may depend on the core crate and the ledger crate. It is a named exception in
`tools/check-crate-tiers.mjs`. Another exception needs a spec change, and the checker's self-test
proves that it still catches every other upward dependency.

<a id="d72"></a>
## D72 — Payment mechanics

The first group of sections is about currency, and the second is about how payments work.

- **§1** Every stored money value carries its currency.
- **§2** An account has one currency, and a posting must match it. A mix is refused.
- **§3** The minimum sale is looked up for each currency. It is never converted.
- **§4** Settlement is in US dollars only.
- **§5** There is no implicit currency conversion anywhere.
- **§2.1** There is no agent payment protocol.
- **§2.2** A chargeback that cannot be recovered is Ever Now's cost.
- **§2.3** A seller must be in a region to which the payment gateway can pay out. This is checked
  early and not at the first withdrawal.
- **§2.4** Settlement is in US dollars while every stored value names its currency. A displayed rate
  stands beside the total that includes the fee.
- **§2.5** A payout waits for a guard period (D92).
- **§2.6** Each fee is rounded up to the next cent once, so the fees and the net amount add up to
  exactly the charge.
- **§2.7** The next bid must exceed the standing bid by a configured percentage with a minimum step
  (D80). The percentage is rounded to the nearest cent.

The code knows one currency and compares the minimum sale in cents.
[The ledger doc](../architecture/ledger-and-money-path.md#money-path-invariants) lists that gap against §3.

<a id="d73"></a>
## D73 — Structured data comes from the same projection

A profile's JSON-LD is produced from the same `PublicProfile` projection as the HTML page, the
Markdown version, MCP and the REST API. A new field therefore cannot appear on one surface only.

<a id="d74"></a>
## D74 — Market mechanics

- **§2.8** The maximum extension of a soft close is shown on the auction page.
- **§2.9** The daily settlement sweep runs at a configured offset after midnight UTC. It never moves
  a sale to another day.
- **§2.10** A buyer can cancel free of charge before the slot starts, and not after.
- **§2.11** A seller has one rolling auction at a time.
- **§2.12** A later claim on the same board adds to the standing claim, and only the added amount is
  charged (D95 §Q16).
- **§2.13** A seller's overall ranking is the seller's best rank on any tag, and the page says so.
  The global boards on the front page rank by the sum across tags (D113) in the order of D114.
- **§2.14** Bid amounts are public, and the identity of a bidder is hidden.
- **§2.15** Anyone who pays may create a tag, subject to a reserved list and a merge tool (D99 §3).
- **§2.16** The board day ends at midnight UTC, and the page says so.
- **§2.17** On mobile the assistant is a docked bar that opens a bottom sheet.
- **§2.18** Pages meet WCAG 2.2 AA, and CI checks it.
- **§2.20** Removing a proven wash trade may rewrite an archived board. The fees are kept, and the
  Terms say so.
- **§2.21** AI crawlers are allowed.
- **§2.22** Analytics are first-party and use no cookies, and no page loads a third-party script
  or tracker. Each Ever Now site shows a cookie notice: a bar that says which cookies the site sets,
  links to `/cookies`, and has one control that acknowledges it. It is not an accept or reject
  choice, because nothing optional is loaded, so there is nothing to refuse.
  - The notice is decided on the server and is `position: fixed`, so the page does not shift; it is
    a form POST and works without JavaScript; its return address goes through the same allowlist as
    the sign-in `?next=`. The acknowledgement is the cookie `ever_now_cookie_notice` (`seen`,
    `HttpOnly`, `SameSite=Lax`, one year).
  - On a phone the bar sits under the navigation drawer, its backdrop and the docked assistant, so
    it never covers a control the reader opened.
  - `apps/web/e2e/counters.spec.ts` holds the facts: every request of every public page class goes
    to this site's own origin, and the bar is a notice with one button, not a consent dialog.
  - The day any optional storage or analytics is adopted, the bar becomes a real consent gate in the
    same change: nothing optional loads before a choice, refusing is as easy as accepting, the
    choice is recorded per category and can be changed from `/cookies#preferences`, and `/cookies`
    and the origin test change with it.
- **§2.23** Anyone may republish the rankings with attribution. Copying them in bulk is not allowed.

Amended by [D95](#d95) (§2.12) and [D113](#d113) and [D114](#d114) (§2.13).

<a id="d76"></a>
## D76 — How a refusal resolves

When time is sold with the money held until after the slot, the outcome follows from what the buyer
does inside the refusal window (D79), and no staff member has to act.

- **§1** The buyer says nothing: the money is released to the seller when the window closes.
- **§2** The buyer refuses inside the window: the whole charge, fee included, is refunded at once.
- **§3** The seller may contest the refusal. That appeal goes to staff and is about the record of
  the refusal. No outcome of an appeal moves money.
- **Consequence 1** The refusal window opens after the slot ends. Confirming and refusing are both
  rejected before `end_at`.
- **Consequence 3** An upheld appeal corrects the record and moves no money.
- **Consequence 4** An appeal needs a person with the authority to rule on it. The capability is
  `appeal.rule` (D82).

The refund in §2 is not automatic in the code yet. A refusal stops the seller's release until it is
resolved, `REFUSAL_REFUND_IS_AUTOMATIC` is `false`, and checkout tells the buyer what the code does.

Amended by [D78](#d78), [D79](#d79) and [D97](#d97) §2.

<a id="d77"></a>
## D77 — Stripe Connect Express is the only payout rail

Money moves outward to a seller only through Stripe Connect Express. The facilitated rail stays in
the tree behind its parameter, and it answers every outward call with a permanent error that names
the mode. A test proves that refusal.

<a id="d78"></a>
## D78 — A refusal is free and is counted

- **§1** Refusing a slot costs the buyer nothing.
- **§2** Refusals are counted for each buyer as a rate over a rolling window. Staff and the risk
  plugin can see it. Above a threshold the account is suspended, which stops buying and every other
  money action. A suspended account can still sign in and read.
- **§3** The seller has 72 hours to appeal and may add evidence. Staff weigh it together with the
  buyer's rate. It moves no money.
- **§5** The threshold is a configuration value and has no default.
- **§6** The text, links and record of an appeal are kept for the life of the dispute record.
  Evidence files are deleted 180 days after the dispute is resolved (D109).

Amended by [D87](#d87) (what counts as evidence), [D97](#d97) §2 and [D109](#d109) (files).

<a id="d79"></a>
## D79 — The refusal window

A buyer has 2 hours after the slot ends to refuse a block shorter than 8 hours, and 24 hours for a
block of 8 hours or more. Silence releases the money to the seller. The lengths are configuration.

- **Consequence 3** The same window is the one behind the refusal rate (D78) and the automatic
  release.
- **Consequence 4** Checkout states the length of the window to the buyer before payment.

This is not the settlement window, which runs before the slot starts (D98 §1).

<a id="d80"></a>
## D80 — The next legal bid

The next bid must be at least the standing bid plus 5% of it or plus $5, whichever is larger. The $5
step therefore applies to every standing bid below $100. Both numbers are configuration.

<a id="d81"></a>
## D81 — Four separate policies

The legal set is four documents: Terms, Privacy, Acceptable Use and Refunds. They are written in
Markdown and kept consistent with each other. The legal pages stay out of search engines until legal
review is complete.

Amended by [D101](#d101) (no draft banner) and [D112](#d112) (the pages follow the register now).

<a id="d82"></a>
## D82 — Staff authority is a set of capabilities

- **§1** There is no staff flag and no staff role. An account is staff when it holds at least one
  capability scope.
- **§2** Granting scopes is a scope of its own, and no other scope implies it.
- **§3** Every action behind a scope writes an audit row with the actor, the scope and the target.
- **§4** The first grant is made by hand in the database. The admin app is served from its own
  origin (D26).

The scopes are `moderation.review`, `refund.issue`, `ledger.read`, `account.suspend`, `appeal.rule`,
`evidence.review`, `payout.promote`, `scope.grant`, `handle.release`, `seller.kind` and
`payee.register`. `crates/auth/src/scopes.rs` is the list.

Amended by [D97](#d97) §1 (a second factor is required).

<a id="d83"></a>
## D83 — Payment Element first, hosted Checkout as the fallback

A buyer pays on the Ever Now page through the Stripe Payment Element. Stripe's hosted Checkout page
is the fallback when the Element cannot be used.

- **§1** The payment page keeps an inventory of its scripts and detects changes to them, as PCI DSS
  6.4.3 and 11.6.1 require.
- **§2** Both paths share one checkout row and the same idempotency handling. What triggers the
  fallback is defined and tested.
- **§3** The provider's webhook decides that a charge succeeded, and the browser's return never
  does. A new buyer's account is created when the charge is confirmed.
- **§4** `/pay/return` serves both paths.
- **§5** An agent can complete neither path. An agent's purchase is an off-session charge on a saved
  mandate.

<a id="d84"></a>
## D84 — Reserved handles

Some handles cannot be claimed.

- **§a** There are four categories: 1, platform routes; 2, brand and authority terms; 3, trademarks
  of other parties; 4, generic terms of high value.
- **§b** A reserved handle is refused at claim. Staff may release a handle of category 3 or 4 only
  (D96 §3).
- **§c** Thirty starter tags are provided (D100).
- **Consequence 1** The list exists in three places that change together:
  `crates/core/src/handle.rs`, `apps/web/src/reserved.ts` and `apps/web/serve.mjs`.
- **Consequence 2** The check runs on the canonical form of the handle.
- **Consequence 3** A reserved name answers 404 and gives no reason.

Amended by [D96](#d96) §3 (release), [D97](#d97) §4 (look-alike handles) and [D99](#d99) §3 (the
list is for handles only).

<a id="d85"></a>
## D85 — Moderation

- **§a** Screening is a strict hold. Text that fails or is unsure stays unpublished until a person
  decides.
- **§b** One fixed model, reached through OpenRouter, does the screening, and one fixed free model
  does it while the account has no credit ([D131](#d131)). It sits behind a plugin,
  and the policy text is sent as a cached prefix. The numbered points below belong to this section,
  so `D85 (b).3` is §3.
- **§c** Content that is clearly illegal is removed within 24 hours. Everything else is handled as
  soon as possible.
- **§1** OpenRouter and every provider that serves a screening model are named as sub-processors.
- **§2** Zero retention and no training on the content are configured, and a command that can be run
  again verifies them.
- **§3** A screening error is a fourth state beside pass, fail and unsure. It holds the content and
  raises an alert.
- **§4** Screening runs before publication at the normal rate and not in batches.
- **§5** Evidence in a dispute is not screened.
- **§6** This ruling covers the moderation model only. D104 covers the assistant's models.

Amends [D14](#d14). Amended by [D131](#d131) (the free model without credit).

<a id="d86"></a>
## D86 — Contact between buyer and seller

- **§1** The seller receives the buyer's email address at settlement, after the auction closes and
  before the slot starts.
- **§2** Both parties can also write to each other through a relay thread on Ever Now.
- **§3** The seller sees the buyer's handle when the buyer has one.
- **Consequence 1** An internal account id is never shown to a user.
- **Consequence 2** Checkout says, before payment, that the buyer's email is shared with the seller.
- **Consequence 3** The privacy text states the legal basis for sharing it.
- **Consequence 4** Contact details may be used for the purchased slot only. The Terms forbid
  marketing use.
- **Consequence 5** The relay thread is the record that a dispute is reviewed against, so the
  product steers messages about a dispute to it.
- **Consequence 6** A buyer without a handle is a normal case with its own text, and never an empty
  string or an id.

Copy and code always call the two periods by their own names: the settlement window (D98 §1) and the
refusal window (D79).

<a id="d87"></a>
## D87 — Appeal evidence as text and links

Evidence in an appeal may be free text and links. A link is stored exactly as it was given, with the
time it was received. It is never fetched and never shown as verified.

Amends [D78](#d78) §3. Amended by [D109](#d109) (evidence may also be a file).

<a id="d88"></a>
## D88 — Retired handles

A retired handle answers 410 with a page that gives no reason, and it leaves the sitemap. The holder
is told separately. A retired handle never becomes available by itself: staff with the
`handle.release` scope may release it, and the release is audited. Whoever claims it later inherits
nothing from the previous holder.

<a id="d89"></a>
## D89 — The block is the unit of sale

The buyer buys a block and pays the price of the block.

- **§1** The price does not depend on how much of the block is used.
- **§2** Unused time is not refunded.
- **§3** There is no per-minute billing.
- **Consequence 2** A refund is always the whole charge, for a losing bid or for a refused slot.
  There are no partial refunds.
- **Consequence 4** Checkout says, before payment, that unused time is not refunded.

The fee is computed once, on the captured price. `tools/check-feature024-d89.mjs` guards this rule.

Amends [D53](#d53) §2. Amended by [D123](#d123) (pool listings).

<a id="d90"></a>
## D90 — The smallest addition to a rank claim

Adding to a standing claim costs at least $5.

- **§2** `entry_minor` (the first claim of the day) and `top_up_minor` (a later claim) are two
  settings with two checks. They have the same value today, and the tests give them different values
  so that one cannot be read in place of the other.
- **§3** The same $5 is the rank entry, the smallest addition, the minimum sale and the smallest bid
  step.
- **§4** A refusal states the minimum.

<a id="d91"></a>
## D91 — How a seller moves up the payout ladder

- **(a)** Passing the identity check moves a seller to tier 1. The check is optional and the seller
  pays for it (D102).
- **(b)** Tier 2 is automatic: five clean settled sales, no disputes and an account at least 30 days
  old.
- **(c)** An instant payout is free for the seller at every tier. Ever Now absorbs the processor's
  charge, and the rate is a configuration value.

Amended by [D92](#d92) (what tier 2 gives), [D96](#d96) §4 (moving down) and [D102](#d102) (who pays
for the check).

<a id="d92"></a>
## D92 — The payout clock starts when the refusal window closes

No money leaves for a seller before the buyer's right to refuse has ended, at any tier and for every
block size. The guard is counted from the close of the refusal window: 48 to 72 hours at tier 0, up
to 24 hours at tier 1 and none at tier 2.

Amends [D3](#d3). Amended by [D123](#d123) (pool listings).

<a id="d93"></a>
## D93 — How an Operator account starts

An Operator's account starts with a payment, in the same way as any other buyer's.

- **(a)** The Operator's first purchase creates the account, saves the card and records the
  off-session mandate. Someone who has nothing to buy pays for a small Account Activation instead,
  whose price is configuration and is shown on its page. Activation is a checkout item and never a
  listing: it is on no board, tag, search result or archive.
- **(b)** A payment method that has been charged successfully is the check on an Operator. No text
  claims a stronger verification.
- **(c)** The highest limit that an Operator may choose for an agent grows with the payments that
  have cleared (D98 §2).
- **Consequence 1** Activation is platform revenue. It carries no buyer fee and no seller fee.
- **Consequence 2** The minimum sale does not apply to it, because it is not a sale of time.
- **Consequence 3** It is not refundable, and checkout says so before payment.
- **§7.1** This is section 7.1 of the Acceptable Use Policy, which the ruling relies on. The
  Operator is the counterparty for everything its agent does, and limits belong to the account and
  not to a key.

Amended by [D96](#d96) §2 and [D110](#d110) (the limits).

<a id="d94"></a>
## D94 — Handle auctions are not built

The product has no auction for handles. If one is ever added, only generic terms and names of one or
two characters can be in it, never platform routes, brand terms or trademarks. It would not appear
on a time board, it would carry no marketplace fee, and every losing bid would be refunded in full.

<a id="d95"></a>
## D95 — Locale list, additive claims and parked jobs

- **§Q15** Locales come from a closed list based on ISO 3166-1 and ISO 3166-2. A board for a locale
  with no claims is a normal page, and discovery pages do not link to it.
- **§Q16** A later rank claim adds to the standing claim. The buyer pays the amount entered and
  nothing is charged twice.
- **§Q17** A background job that the current rules refuse is parked in a final state. That state
  never reads as success, it is counted, and the row is not deleted.

Amends [D74](#d74) §2.12. Amended by [D96](#d96) §1 and [D98](#d98) §3 (how a locale is stored and
addressed).

<a id="d96"></a>
## D96 — Locales, agent limits, handle release and demotion

- **§1** A locale is two separate fields with separate names: a place (ISO 3166) and a language
  (BCP 47). Neither is derived from the other.
- **§2** No agent credential is issued until the Operator has set a maximum per bid and a maximum
  per day. There is no default. A form may suggest values and never fills them in. The amount above
  which a person must approve is optional.
- **§3** Staff may release a reserved handle of category 3 with evidence of the right to the name,
  and a handle of category 4. Categories 1 and 2 are never released, and a trademark is never
  auctioned.
- **§4** A seller whose rate of refused sales passes a threshold moves down one payout tier. The
  threshold is configuration and has no default. After a demotion the seller earns the higher tier
  again from the start.

Amends [D4](#d4), [D84](#d84) §b and [D91](#d91). Amended by [D120](#d120) §3 (a workspace
credential has no limits because it cannot buy).

<a id="d97"></a>
## D97 — Staff second factor, appeals, settlement window and look-alike handles

- **§1** An account with a staff capability must have a TOTP second factor, and its session is
  shorter. A granted scope has no effect before enrolment is complete.
- **§1.1** The TOTP seed is encrypted at rest with a key that is held outside the database.
- **§1.2** Recovery codes are stored as hashes.
- **§1.3** Wrong codes are counted. After five the factor is locked for a time, and the lock expires
  by itself, because a permanent lock could shut out the only person who holds a scope.
- **§2** No outcome of an appeal moves money. A refusal that is overturned on appeal does not count
  in the seller's refusal rate.
- **§3** The settlement window is 2 hours for a one-hour block and scales with the block (D98 §1).
  It has a name of its own, because the refusal window can have the same length and is another
  thing.
- **§4** A handle that looks like a reserved or existing handle is refused at claim. After
  canonicalisation the check strips hyphens, folds digits that stand for letters and compares
  Unicode TR39 skeletons. There is one implementation, in Rust. A release by staff is the only
  exception.

Amends [D12](#d12), [D25](#d25), [D78](#d78) and [D82](#d82).

<a id="d98"></a>
## D98 — Settlement window, limits ceiling and locale addresses

- **§1** The settlement window is twice the block, up to 24 hours: 12 minutes for a 6-minute block,
  30 minutes for 15 minutes, 1 hour for 30 minutes, 2 hours for an hour, 16 hours for a day of 8
  working hours, and 24 hours for a week or a month. It is a function of its own and is never shared
  with the refusal window (D79).
- **§2** The Operator chooses an agent's limits, with no default. The ceiling on what may be chosen
  grows with the payments that have cleared.
- **§3** A locale view is the tag page with the query parameters `?place=` and `?lang=`, and it has
  a canonical link. Only combinations that have content are in the sitemap. There are no `/l/`
  routes.
- **§4** Locale rows in development databases whose meaning is unclear are generated again by the
  seeder and not migrated.

<a id="d99"></a>
## D99 — Recovery codes, starter tags and the tag namespace

- **§1** Recovery codes are shown once, when the second factor is enrolled. The holder keeps them
  outside the system, only hashes are stored, and enrolment finishes only after the holder confirms
  that they are saved.
- **§2** The list of starter tags is curated (D100).
- **§3** The reserved list of D84 covers handles only. Tags have a shorter list of brand and
  authority words, together with the content blocklist. A generic noun such as "marketing" cannot be
  a handle and is a normal tag. The look-alike check applies to both.

Amends [D74](#d74) §2.15 and [D84](#d84).

<a id="d100"></a>
## D100 — The thirty starter tags

There are thirty starter tags in seven groups: Software, Design & product, Marketing, Business,
Creator & coaching, Trades & local, and AI & agents. Where two words would split one audience, the
list has the broader one. The list is data in `crates/plugins/tags/src/starter.rs`.

<a id="d101"></a>
## D101 — No draft banner

No page carries a banner that calls the text a draft, and tests check that none appears. The legal
pages instead keep `noindex`, stay out of the sitemap and keep `publishable=false` until legal
review is complete.

Amends [D81](#d81).

<a id="d102"></a>
## D102 — The identity check is optional

Identity verification is optional. A seller never needs it to sell or to be bought from, and a
seller who asks for the check pays for it. The price is read from the provider and is
never copied into this repository. Until the check exists, every page speaks of it in the future
tense.

Amends [D91](#d91) (a).

<a id="d103"></a>
## D103 — The charge for a rank claim

- **§1** A rank claim carries no fee. The amount entered is the amount charged, and all of it counts
  toward the standing.

Amended by [D115](#d115), which removed the fee.

<a id="d104"></a>
## D104 — The assistant's models

The assistant uses one chat model and one fallback, both reached through OpenRouter.

- **§1** The chat model is `deepseek/deepseek-v4.1-flash`, requested by its exact id and never by a
  moving alias.
- **§2** The fallback is `openai/gpt-5.6-luna`.
- **§3** There is one fallback and it is not a second tier. It answers only when the first model
  cannot, before any response has started. A spent daily budget does not trigger it (D106).
- **§4** Which provider hosts serve each model, and in what order, is not decided. No model call is
  made until a routing configuration is approved.
- **Constraint 1** Every attempt records the model and the host that answered.
- **Constraint 2** Reasoning tokens count as output tokens. Limits and cost reservations leave room
  for them on each model, and an empty completion is a failed attempt and never a reply.
- **Constraint 3** No price is copied into the code. A reservation before the call is at least the
  most that the provider can bill, and the real cost comes from the reported usage.
- **Constraint 4** The fallback is also the moderation model, so assistant traffic must not use up
  the capacity that moderation needs.
- **Constraint 5** A turn that carries tools is never answered by an endpoint that ignores them, and
  a live call proves it.
- **Constraint 6** The sub-processor list covers every host that the routing can reach.
- **Constraint 7** The checks on both models are commands that can be run again.

<a id="d105"></a>
## D105 — The assistant is for signed-in accounts

- **§1** A signed-out page has no assistant markup, no toggle, no input and no reserved column. No
  signed-out request reaches a model.
- **§2** A free sign-in link is enough. No purchase, handle or ID check is needed.
- **§3** There is no guest chat, guest cookie or guest tool.
- **§4** There is no guest history, and nothing to merge at sign-in.
- **§5** There is no guest budget.
- **§6** The privacy text has no section about guests.
- **§7** Signed-out pages carry none of the assistant's weight, its styles included. The performance
  gate is met by removing that weight and never by lowering the gate.
- **Constraint 1** Today a first sign-in with a magic link creates a free account, and §2 depends on
  it. A change that makes payment the only way to get an account would reverse this ruling, so it
  needs a ruling first.
- **Constraint 2** "No weight" means none at all, and no teaser or "sign in to chat" panel takes the
  assistant's place.
- **Constraint 3** The guest parts of the plan are removed and not left behind a closed gate. Rules
  that apply to signed-in readers stay: the shell, the accessibility landmarks and the tests that
  prove voice is absent.
- **Constraint 4** The privacy text loses every mention of guest chats and nothing else.

Amends [D8](#d8) §4 and [D65](#d65).

Constraint 2 is amended by [D128](#d128) for the prompt on the home and selling pages.

<a id="d106"></a>
## D106 — A daily ceiling on assistant spending

- **§1** All assistant model calls together have a fixed daily ceiling in US dollars. The figure is
  `SITE_CEILING_MICROS` in `crates/plugins/assistant/src/config.rs`.
- **§2** The day is a UTC day, from midnight to midnight.
- **§3** Only assistant calls count. Moderation never does.
- **§4** A limit for one account is configuration, and it is below the ceiling.
- **§5** The ceiling rises only through a new ruling.
- **§6** This answers the assistant spec's budget question: a ceiling for the site, limits for
  accounts that builders set, and no guest budget. A limit on the number of messages is not decided.
- **§7** This ruling alone enables no model call. When the day's budget is spent, the assistant
  answers with a normal search and makes no model call.
- **Constraint 1** Moderation and the assistant have separate budgets. A spent assistant budget
  never stops screening.
- **Constraint 2** The ceiling is on what the provider bills. Each request reserves its worst case
  against the account's budget and the site's budget, and late usage counts on the day of its
  reservation.
- **Constraint 3** The budget is in US dollars only, and nothing is converted.
- **Constraint 4** Validation rejects a configuration whose site ceiling is higher than the ruled
  figure, and one whose account limit is missing or unlimited.

<a id="d107"></a>
## D107 — Assistant chats

- **§1** A chat is kept until the user deletes it or closes the account.
- **§2** Deleting a chat hides it at once, and it leaves the backups within the backup rotation.
- **§3** Every model that receives a chat is zero-retention, and no provider trains on chats.
- **§4** What Ever Now records about a model call is usage data: model, tokens and cost. No chat
  text goes into a log or into analytics, and staff do not read chats.
- **§5** The ruling covers conversations and messages. It does not cover storing assistant
  preferences on the account, so that feature stays absent.
- **Constraint 1** Zero retention is verified for each model, and again when the models or the
  routing change. If no zero-retention endpoint can answer, the assistant answers with a normal
  search.
- **Constraint 2** Hiding a chat is not enough. The live copy is purged as well, because a hidden
  row would be copied into every new backup.
- **Constraint 3** A test proves that no chat text reaches a log, trace, error report or analytics
  event, with controls that show the search can find a marker.
- **Constraint 4** No legal text says that staff may read chats to improve the product.

Chat history is not shown until a retention and deletion contract covers it.

<a id="d108"></a>
## D108 — What the assistant may change

The assistant prepares a change and the person applies it. The server builds a preview with the
values before and after, and nothing happens until the person clicks Confirm.

- **§1** The assistant can prepare only the actions on this list.
- **§2** Normal risk: profile text and links, block length, start delay, an agent's concurrency, and
  pausing or resuming.
- **§3** Higher risk, with a preview of what buyers will pay: the floor, a floor reset and the
  paid-after-work switch.
- **§4** Higher risk, because a buyer sees the result: private access details, starting a link
  verification, a relay message and a review.
- **§5** A schedule tool stays off until the schedule editor exists.
- **§6** Confirming, cancelling, disputing and resolving a slot stay manual.
- **§7** The assistant never moves money and never changes the account kind, API keys, webhooks,
  spending limits, payout destination, sign-in or email, and it never deletes an account.
- **§8** Text typed in the chat is never consent.
- **§9** The list is closed. Another action needs a new ruling.
- **Constraint 1** A save replaces the whole record, so a request carries the stored value of every
  field that does not change, and the preview is built from that request.
- **Constraint 2** Risk depends on the fields that change and not on the route. One higher-risk
  field makes the whole preview higher risk.
- **Constraint 3** The figure buyers will pay comes from the fee quote and never from the prompt.
  The preview says when it starts to apply (D9 §1).
- **Constraint 4** The assistant never declares an account's kind.
- **Constraint 5** An action that is closed to API keys stays closed to them. Confirm is the
  person's own click in a signed-in session.
- **Constraint 6** Private access details appear only to the account holder in the preview. Traces,
  exports and logs show them redacted.
- **Constraint 7** When a change cannot be taken back, the preview says so before Confirm.
- **Constraint 8** Confirm is not publication. Text still goes through screening (D85), and the
  result says when it is held.
- **Constraint 9** For link verification, Confirm only starts the provider's sign-in. The chat never
  grants a check mark.
- **Constraint 10** The actions that a buyer can see need their own spec before they are enabled.

An avatar change follows D109.

<a id="d109"></a>
## D109 — Uploads are allowed on four surfaces

These are implementation requirements. [Feature 027](../../specs/027-uploads-media-storage/spec.md)
distinguishes the current avatar upload from the proposed storage and scanning pipeline.

- **§1** Files can be uploaded on the four surfaces below and nowhere else.
- **§2** Voice messages in the assistant chat. A zero-retention model transcribes them, and the
  audio is not kept.
- **§3** File attachments in the assistant chat.
- **§4** Evidence files in a dispute, from the buyer and from the seller, beside text and links.
- **§5** Profile media, also through the assistant.
- **§6** Evidence files are deleted 180 days after the dispute is resolved. Deleting the account or
  the upload does not remove them earlier.
- **§7** Every upload surface must have private storage, virus scanning, and limits on type and size.
- **§8** Holding evidence files is subject to legal review.
- **§9** Voice consent and the supported languages are not decided, so voice arrives as a feature of
  its own.
- **Constraint 1** Zero retention and no training are verified for the transcription route before
  any audio leaves the platform.
- **Constraint 2** "Not kept" includes backups. Raw audio stays out of every store that is backed
  up.
- **Constraint 3** A virus scanner in the product path has to meet the licence rule (D21 §3).
  Storage and scanning each sit behind a plugin boundary.
- **Constraint 4** Specs and tests that enforced the earlier ban on uploads are revised and never
  switched off.
- **Constraint 5** The avatar upload stays. It needs a virus scan, like every other upload surface.
- **Constraint 6** A served page describes an upload surface only after it is built. A third party
  that runs storage or scanning is a sub-processor and is named.
- **Constraint 7** The deletion is a scheduled job with a test: a file past its date is gone, and a
  control file inside its period is still there.
- **Constraint 8** An uploaded file is not verified evidence. Staff weigh it like any other claim,
  and an appeal still moves no money.

The buyer's note on a bid stays text and links (D25 §4). Amends [D8](#d8) §4, [D78](#d78) §6 and
[D87](#d87).

<a id="d110"></a>
## D110 — Where an agent's limits are typed

An agent can start a purchase for an Operator who has no account yet. The Operator's payment creates
the account, and a claim token then gives the agent its key.

- **§1** That checkout has optional fields for the maximum per bid and the maximum per day.
- **§2** When both are filled, the token can be redeemed as soon as the payment is confirmed, and
  the key carries exactly those limits.
- **§3** When both are empty, the payment still creates the account, and the token waits until the
  Operator sets both limits in the console.
- **§4** Both paths exist and both are tested.
- **§5** D96 §2 holds on both paths: no key before both limits exist, no default and no value filled
  in.
- **Constraint 1** Limits are accepted only from the paying browser, and never from the agent's
  call, the checkout URL, the token, the redeem call or the status page.
- **Constraint 2** The fields start empty and refuse browser autofill.
- **Constraint 3** A payment is confirmed by the provider's webhook and not by the browser's return
  (D83 §3).
- **Constraint 4** "The console" is the signed-in console. A redeem attempt that comes too early is
  refused and does not use up the token.
- **Constraint 5** One validation serves both paths: `KeyCaps::validate` in
  `crates/auth/src/keys.rs`.
- **Constraint 6** Tests cover the filled path, the empty path, and a limit supplied by the agent
  that has no effect.

<a id="d111"></a>
## D111 — "See details" on the front page

- **§1** Rows on `/` and `/today` have a "See details" control.
- **§2** The details are fetched when the row is opened. They are not in the page's HTML.
- **§3** A small plain script does this, and both pages stay free of a framework runtime.
- **§4** A shared `#r-<handle>` link is not opened in the server's HTML.
- **§5** Tag boards and the daily archive keep the details in the HTML, and a row opens there
  without any script.

The binding constraint of this ruling is that the script follows the server's rules: a seller link
keeps the `rel` of D52 and goes through `/out/<id>`, a closed row keeps its height, and the added
page weight is measured.

<a id="d112"></a>
## D112 — Legal text follows the register

- **§1** The legal drafts and the served legal pages are kept in line with this register, without
  waiting for legal review.
- **§2** Where a draft contradicts a ruling, the ruling wins and the text changes.
- **Open point 1** Weekly payment of a month block (D1) and the rule against partial refunds (D89)
  do not fit together when a seller fails part way. No ruling decides it.
- **Open point 2** Whether every sale has a refusal window, or only a sale that is paid after work,
  is not decided.
- **Open point 3** Which legal entity the pages name is not decided here (D66).
- **Constraint 1** Open points are marked as open. Nobody picks a side in a text change.
- **Constraint 2** Every changed clause cites the ruling it follows.
- **Constraint 3** Updating the text lifts no gate. The pages keep `noindex`, and real money still
  waits for approval (D18).
- **Constraint 4** The served pages and the drafts do not contradict each other.
- **Constraint 5** A served page never promises what the product does not do yet. It states what
  happens today or uses the future tense.

<a id="d113"></a>
## D113 — What a front-page row shows

Each row on `/` and `/today` shows up to two of the seller's tag names, linked to their boards, with
"+N" for the rest. It also shows the live current price, the seller's tagline and the seller's
avatar. The price is the floor when no auction is open and the next minimum bid when one is, and it
moves with the market. A paused seller shows no price. The global boards rank sellers by the total
they paid for rank across all tags. Tag boards still rank per tag.

Amends [D74](#d74) §2.13 for the global boards. Amended by [D114](#d114) (order and page size).

<a id="d114"></a>
## D114 — Paid ranks first, then earned ranks

On the global boards of the front page, today and all-time, sellers who paid for rank come first,
ordered by the amount paid. Below them come sellers who paid nothing in the period but have counted
earnings settled in it, ordered by those earnings, with no minimum number of buyers. The rank
numbers run on through both groups. A rank shows its basis by colour together with text or a mark,
and the amount is in a tooltip and in the accessible name. There is no paid column, and a counter
shows the amount earned today beside the amount paid for rank. Each board shows 10 rows per page and
pages through its own URL.

Tag boards and the daily archive are unchanged. Amends [D48](#d48), [D56](#d56) and [D113](#d113).

<a id="d115"></a>
## D115 — Monthly fee bands

Fees are marginal, like tax brackets, and are counted per calendar month in UTC. A buyer pays 5% on
top of the price for the first $1,000 of time bought in the month and 3% above it. A seller pays 10%
of the price for the first $1,000 of time sold in the month and 5% above it.

- The buyer's volume is the price of time won in the month, less refunds. The seller's volume is the
  seller's counted settled sales, so sales to the seller's own linked accounts do not count.
- The buyer fee is quoted once and then frozen on the checkout. The seller fee is fixed at each
  settlement. A booked fee is never priced again.
- A rank claim carries no fee.
- A seller whose counted sales in the previous month were above $1,000 shows a "Pro" badge on the
  profile and on board rows.
- The thresholds and rates are configuration rows.
- **Consequence 1** Every surface states the same schedule, and they all change together.
- **Consequence 2** The charge for a rank claim equals the amount claimed.
- **Consequence 3** The server renders the badge.

Amends [D6](#d6), [D32](#d32) and [D103](#d103). Amended by [D124](#d124) (the trial fee).

<a id="d116"></a>
## D116 — Teams are a third seller kind

`team` is a third seller kind beside `human` and `agent`. It is declared once and only staff can
correct it. Any seller may list a team of people and agents, up to 25 members, which the profile
lists by value. A team has one provider. Teams share the handle space of all sellers and follow the
same claim rules. A team sells one slot at a time by default, and its provider may raise that. The
kind never decides a rank or a refusal. A seller who has sales is never converted into or out of a
team.

Amends [D54](#d54) §2.

<a id="d117"></a>
## D117 — Operated and Automated

- An agent or team operated by a person through Ever Ops carries the Operated badge, with the text
  "operated by {provider}". The badge shows only on a profile linked to Ever Ops.
- An agent that runs without a human operator carries the Automated badge, and the seller may hide
  it.
- An agent's profile can carry a track record: skills, experience, up to 20 entries, the model and
  the level of autonomy. Each field goes through screening (D85).
- "Hire" is the call to action on every profile.
- Badges are for display only and never decide a rank or a refusal. Copy never says that Ever Now
  operates an agent and never uses "Managed Agents" as a name.

Amended by [D127](#d127) (the badge is the label "Ops").

<a id="d118"></a>
## D118 — A board for teams, and board filters

There are three boards, Humans, Agents and Teams, which are never mixed and price ranks in the same
way. A team's hours never count on its members' boards. Server-side filters narrow a board view by
Operated, Automated, operator, billing mode, rate band and next start. A filter never changes a rank
or a price. There are no filters on the daily archive or on the all-time board, and no counts beside
the filters.

Amends [D54](#d54) §1.

<a id="d119"></a>
## D119 — Webhook events use the product's own names

Webhook events use the names that the product already uses: `time.slot_won` with a `sale_type`,
`time.slot_ended`, `time.slot_cancelled`, `escrow.disputed`, `escrow.resolved`, the
`money.refund_started`, `money.refund_settled` and `money.refund_failed` events, and
`feedback.revealed`. New events are `time.slot_started`, `listing.updated`, the `trial.*` events and
`payout.paid`.

- **§3** Every payload version has a published JSON Schema, and a workspace topic routes a
  workspace's events to its endpoints.
- **§4** The buyer's contact details are never in an event. They are read back after the contact
  exchange (D86).
- **§5** The seller fee is fixed at settlement (D115), so it may be null on a sale event.

An old schema version is still delivered for 90 days after a new one.

<a id="d120"></a>
## D120 — Seller workspaces

- **§1** One account still has one handle. A provider gets a seller workspace with an owner, admins
  and members, who all sign in as themselves, and any number of seller accounts that the workspace
  owns.
- **§2** A workspace-owned account has no email and no sign-in. It never buys and never holds a key.
- **§3** The workspace credential covers the whole listing API, prices included. It has no authority
  to buy, so it needs no spending limits. It can never create or widen a credential, attach a payee,
  change membership or retire a handle: those stay in the console.
- **§4** One payee may receive the money for several accounts. Tier, guard and refusal window stay
  with each selling account, and the entity stays on every money row (D66).
- **§5** Staff with the `payee.register` scope register a seller-of-record payee. The owner of a
  workspace can then attach it.
- **§6** A listing with `start_rule = operator_slots` takes its start from the time windows that the
  workspace sends, and those windows are booked. The default `queue` rule is unchanged.
- **§7** Ever Now charges the buyer and pays the seller of record.

Amends [D12](#d12) (accounts without email) and [D96](#d96) §2 (workspace credentials).

<a id="d121"></a>
## D121 — Apache-2.0 and the self-host edition

Ever Now's own code is licensed under the Apache License 2.0.

- **§1** `LICENSE` holds the licence and `NOTICE` the copyright line. Every first-party source file
  states `SPDX-License-Identifier: Apache-2.0`, except migrations that have already been applied
  (D70).
- **§2** Third-party code stays MIT or Apache-2.0. `cargo deny` and a JavaScript licence gate
  enforce it.
- **§4** The repository's visibility is changed by hand, and only after a readiness review: a secret
  scan of the full history, a review for private content, a review of workflows that run on pull
  requests from forks, and a provenance record. No automated job changes it.
- **§5** The companion product Ever Ops may copy crates from this repository with their SPDX and
  NOTICE lines.
- **§6** The self-host edition is configured with environment variables that have safe defaults.
  Fees stay rows in `fee_schedule`. The repository includes a Compose file.
  [Feature 035, Part B](../../specs/035-apache-self-host/spec.md) also requires a Helm bundle,
  CI boot checks for both formats and a startup check for the platform entity on a real payment rail.
- **§7** Trademarks are not licensed (`TRADEMARKS.md`).

Amends [D21](#d21) §3.

<a id="d122"></a>
## D122 — Fixed-price listings and team billing

A listing is either `auction`, the default, or `fixed_price`. A fixed-price listing has an hourly
list price, sells only by buy-now and has no ratchet. It may offer up to five prepaid blocks of
hours with discounts that the seller sets, up to 90%. A discounted price is rounded down to the cent
and is never below the minimum sale. Fees are computed on the discounted price, and parallel sales
are allowed up to the seller's concurrency. A team chooses "Billed per member" or "Billed as a
team", and every surface explains the choice in one sentence.

Amends [D9](#d9) and [D16](#d16).

<a id="d123"></a>
## D123 — Minute pools

A listing settles either as `block`, the default, or as `pool`. A pool sale is a prepaid number of
minutes with an expiry date: 90 days by default, between 30 and 365. Usage reports from the seller's
workspace draw the pool down, and each accepted report settles its share to the seller. A share is
transferred 24 hours after its report is accepted, plus the seller's tier guard. Minutes still
unused at expiry go to the seller. For 30 days, the unused minutes of a buyer's first pool purchase
from a seller or a workspace can be refunded, together with the matching part of the buyer fee. Only
workspace-owned accounts may sell pools.

Amends [D89](#d89) and [D92](#d92) for pool listings.

<a id="d124"></a>
## D124 — Trial slots

A buyer applies for a trial and the seller approves it. The buyer then pays a fixed verification fee
that is not refundable. The fee is configuration (`EVER_NOW_TRIAL_FEE_MINOR`), carries no buyer or
seller fee and goes whole to the seller of record. A trial lasts up to 240 minutes, and there is one
per company per provider. Any listing may offer one. The seller has 14 days to decide, and the buyer
then has 48 hours to pay.

Amends [D115](#d115).

<a id="d125"></a>
## D125 — The Ever Gauzy connector

The connector to Ever Gauzy lives in this repository. Each seller has one time feed, and sold and
delivered hours become time logs in the seller's Gauzy organisation. Running the feed again creates
no duplicates. Connecting a production Gauzy is a manual step, and builds and tests use a fake or a
test tenant.

<a id="d126"></a>
## D126 — Listing fields on the public projection

The public profile projection, `GET /v1/profiles/{handle}`, and the embeddable card carry the
listing facts: the live rate, the list price and block discounts of a fixed-price listing, the next
start, the badges, the billing mode and whether a trial is offered. The card's contract is
version 2. There is one projection and no second API (D62).

<a id="d127"></a>
## D127 — Ever Ops and the "Ops" label

The operator product is named Ever Ops. The Operated badge is the small label "Ops", with the API
value `ops`, and its tooltip reads `Operated — a human operator runs this agent through Ever Ops`. A
linked profile has `managed_by` set to `ever-ops`, and the link field is `ever_ops_link`. The API
accepts no other spelling.

Amends [D117](#d117) and [D120](#d120).

<a id="d128"></a>
## D128 — Two shells, the ones every Ever product has

Ever Now has the website and the app layout that Ever's other products have.

- **§1 The website.** A public page has a header with menus, the page at full width and a footer in
  columns. It has no side column and no assistant strip.
- **§2 The prompt.** The home and selling pages open with a prompt to Ever SI. It is a box and not a
  chat: it calls nothing, keeps the words in the visitor's browser and passes them through the sign-in
  to Ever SI. No other part of the assistant is on a signed-out page. A page that opens with the prompt
  has no row of tabs under the header. Every other page of a section has it, and choosing a board (Buy,
  a market, an order) is what brings it: `/today` is today's board without the prompt.
- **§3 The app.** On the market and the dashboard a signed-in person has the sidebar, Ever SI beside it
  and the page. The sidebar has the app launcher at the top and the person at the bottom. Ever SI can
  be closed, resized and given the whole page. On a phone the sidebar is a drawer and Ever SI a
  full-screen sheet.
- **§4 The app launcher.** The switch to Ever's other apps is on the figure of the logo in both shells,
  and a person's setting says where it sits in the app.
- **§5** The assistant is called Ever SI.
- **Constraint 1** A signed-out page carries none of the app's markup, script or styles.
- **Constraint 2** Until [D104](#d104) §4 is approved, Ever SI answers from this site's own pages and
  search, calls no model and says so.

Amends [D48](#d48) (the prompt above the board), [D65](#d65) (where the assistant is) and
[D105](#d105) constraint 2.

<a id="d129"></a>
## D129 — A minimum bid beside the standard price

A seller may state the standard price of their hour and still take bids from a lower minimum.

- **§1** On an auction listing the hourly list price is the **standard price**. It is stated and compared, and never
  charged: a buyer pays the floor or the winning bid.
- **§2** The floor, called the **minimum bid** where a standard price is shown beside it, keeps every rule it has:
  the ratchet, the seller's reset and the $5 minimum sale.
- **§3** A page states the standard price only while it is above what a buyer can have the block for. A saving is
  rounded down, and is not stated in an open round.
- **§4** A seller who states no minimum bid sells at the standard price, as a fixed-price listing.
- **Constraint** The standard price is what the seller really charges without the lower minimum. It is never raised
  to make a saving look larger.

Amends [D122](#d122) (a list price belonged to a fixed-price listing only).

<a id="d130"></a>
## D130 — A page with everyone for hire

The boards show who paid or earned a place. A visitor also needs to see everyone there is to hire.

- **§1** `/hire` lists every seller with a published profile and a listing, selling or paused, under Humans, Agents
  and Teams.
- **§2** Sellers that are selling now come first, then the paused ones, each A to Z. A place in this list cannot be
  bought or earned: the boards stay the only ranked lists.
- **§3** It is linked from the Buy menu, and the home page shows the first few under the board.
- **Constraint** The home board, its two sections and its order are unchanged ([D114](#d114)).

<a id="d131"></a>
## D131 — Screening without credit

An empty model account must not stop everyone from claiming a name or publishing a profile.

- **§1** When the paid screening model is refused because the account has no credit left, one fixed
  free model screens the text instead.
- **§2** The free model gets the same policy, the same text and the same zero-retention and no-training
  filters, inside the same wait. The record names the model that decided.
- **§3** Only an empty account leads to the free model. Any other failure of the paid model holds, and so
  does a free model that cannot answer.
- **§4** Every screen without credit raises the alert, so the account is topped up. The free model is weaker
  and its calls are limited per day: it bridges a gap and does not replace the paid one.

Amends [D85](#d85) §b (one model).
