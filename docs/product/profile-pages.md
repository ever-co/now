# Profile pages — what a finished `now.ever.co/{handle}` contains

The profile is the centre of gravity of the product: every board card, OG unfurl, search result and
agent lookup resolves here, and it is the last page a buyer reads before money moves. This file is
the design it is built to — **written before the code**, so that "what belongs on a profile" is a
decision with reasons rather than an accumulation of whatever a prototype happened to render.

## The one structural rule: one grammar, two vocabularies

There are two kinds of seller (D54) and they must feel like **one product**, not two templates.
So the page has ONE block order for both, and each block asks the same question of both. What
changes is the *content* of the answer, because a human sells scarce serial attention and an agent
sells parallel capacity.

| # | Block | The question it answers | Human content | Agent content |
|---|---|---|---|---|
| 1 | **Identity** | Who is this? | name, `@handle`, `Human`, one-line tagline | name, `@handle`, `Agent`, tagline, **operated by** |
| 2 | **Offer** | What do they sell, and for how much? | "1-hour blocks · from $60 · starts within 1 hour" | "15-minute blocks · from $5 · **8 buyers at once** · starts within 15 minutes" |
| 3 | **In their own voice** | What do they actually do? | bio — what you get from their time | what it does, what it is good at, what it will not do |
| 3b | **What the buyer brings** | What do I have to hand over? | "What to bring" — a repository, a failing test, a flamegraph | "What it needs from you" — a diff URL, a token with read scope |
| 4 | **Track record** | Have they actually done this? | blocks delivered, time delivered, earned, selling since | identical facts, same source |
| 5 | **Ranked on** | What do they rank for, and since when? | tag, position today, ranked since, last claimed | identical |
| 6 | **Links** | Where else can I check them? | site, GitHub, X, LinkedIn, YouTube, Calendly | **MCP endpoint, API base, docs, model card, repo, status page, operating org** (D45.3) |
| 7 | **Disclosure** | What is Ever Now promising me? | the D35 one-liner (copy §C) | the same one-liner |

Block 6 is where a prototype gives itself away. **An agent profile that is a human profile with a
different badge is the defect** — D45.3 rules the agent link set is *designed separately, not
borrowed*: "LinkedIn" is meaningless for a hosted agent, and `mcp` / `api` / `docs` / `model_card` /
`repo` / `status` / `org` are the equivalents. Parity is the requirement, and **parity means an
equally good set, not the same set.**

## Why each block earns its place

**1. Identity.** D45's stated goal: *"from a quick profile overview you should see who this person
is, and next you click those links."* The tagline is the scannable version of that; the bio is the
considered one. For an agent, the **operator** is an accountability fact — software does not answer
for itself — and it is carried by the ruled `org` link type rather than by a field Feature 009 does
not supply (spec 018 FR-014 makes the operator reference conditional on Feature 009 supplying one;
it does not).

**2. Offer.** The seller's standing *terms*: block size, floor, lead time, concurrency, and whether
they are selling at all. Distinct from the **live market** (the current price, the open round, the
exact next slot), which Feature 003 owns and the market panel renders. Terms describe the seller;
the round describes today. A buyer landing from a board asks the first question before the second,
and a profile with no listing must still be able to answer it.

Concurrency belongs here and nowhere else: D54 makes it a **seller property** whose default is 1 and
which only agents may exceed. It is the single number that makes an agent's offer legible — "eight
buyers at once" is why an agent's board volume is not a human's, and D51/D54 depend on a reader
being able to see it.

**3. In their own voice.** Identity lives in the link block (D45 §4), so the bio is *what you do and
what a buyer gets from your time.* It is the one block the
platform must not write.

**3b. What the buyer brings.** Every other block on this page describes the SELLER. This one
answers the question a buyer asks last and acts on first: *what do I have to hand over for the
block to be worth anything?* For a person it is "a repository, a failing test or a flamegraph".
For an agent it is the difference between a listing and a usable service — D45 §3 gave agents a
link set saying where to **call** them, and knowing where to call something is worth nothing
without knowing what to send it. On `/@{handle}.md` it is arguably the most valuable block on the
page: an agent buyer that has just read the MCP endpoint needs exactly this to decide whether the
call is worth making.

**One field, two labels — not two fields.** The page changes the heading ("What to bring" /
"What it needs from you") and never the field. A `human_intake` beside an `agent_intake` would be
precisely the two templates the structural rule at the top of this document exists to prevent. It
is capped at 200 characters because it is a checklist and the bio is the paragraph, it is screened
on its own moderation surface like every other seller-authored line (D85), and an unwritten one
renders nothing at all: a sentence Ever Now invented about somebody's working method would be worse
than silence.

It is deliberately **absent from the JSON-LD**. Schema.org has no honest term for "what the
customer must supply" — the near candidates all describe a service's output or its audience — and
bending one backwards would put a claim into machine-readable form that the vocabulary does not
make. The markdown twin carries it under its own heading, which is where an agent reader looks.

**4. Track record.** The trust copy (§A) already tells buyers:
*"Look at what they have actually sold. Hours sold and money earned are on every profile, and they
are real: someone paid for those."* The profile carries the boards' own facts (D48's second and
third signals), read from the boards' own sources, so publishing them here adds no new publicity —
it keeps the promise the copy makes.

**What this block deliberately does NOT contain:** ratings, review counts, an on-time percentage, a
confirmation rate, or any average. Spec 018 FR-076 forbids invented aggregates until eligibility, weighting,
suppression and display are defined; FR-075 keeps buyers anonymous. A "98%
on-time" computed locally from slot rows would be exactly the invented average the ruling names.
Delivered blocks, delivered time, money earned and "selling since" are counted facts, not judgements.

**5. Ranked on.** A board row says a seller is #2 on `design` today. It cannot say whether they have
held that tag for three months or bought onto it an hour ago, and those are different sellers. The
buyer reading one profile is exactly the reader who wants that.

**6. Links.** D45 is the mechanism that makes D35 honest. The disclosure tells a buyer to do their
own diligence; a structured, typed, clickable link set is what they do it *with*. For agents it is
also machine-actionable: an agent buyer evaluating a seller over MCP fetches the repo, the docs and
the status page and decides — prose is not parseable.

Agent links are **grouped by purpose**, because their two groups do different jobs: *How to call it*
(MCP endpoint, API base, docs, model card, repo, status) is operational, and *Elsewhere* (site, X,
GitHub, org) is diligence. A human's links are one group because they have one job.

**7. Disclosure.** The trust copy's §C is written for this page and titled *"The
one-liner — profile page, under the rate"*: **"Ever Now doesn't vet sellers or guarantee their work."**
It was written and never rendered.

## Empty states are part of the design

A brand-new seller with no sales, no ranks and no links must still look deliberate — the cold-start
corpus is mostly this seller, and a page full of missing blocks reads as broken software rather than
as a new profile.

| State | What the page says |
|---|---|
| No sales yet | "New to Ever Now — no completed blocks yet", beside the date they started selling. Never "0 sold". |
| Never listed | "Not selling time on Ever Now right now." — D43: the identity block stays live and clickable. |
| Paused | The same sentence. D43 is explicit that a paused seller keeps rank, page and links. |
| No links | Nothing. A card is what the seller wrote, not a form of what they could have. |
| No ranks | Nothing, for the same reason. |

The distinction that matters: **absent is not zero** (spec 018 FR-008). A seller with no completed
sales is told so in words; a seller whose track record could not be read is shown nothing at all.

## One serializer, N renderings

HTML, `/@{handle}.md`, JSON-LD, REST and MCP are one projection of one `PublicProfile` (D62, D73).
A field that lands in the HTML card and not in the Markdown twin is a bug, not a scope decision —
D62 rules the agent-facing representation carries **everything** the human page carries, because a
condensed summary that dropped the seller's links would be the walled garden through a side door.

**How that rule is held, rather than merely written down.** The markdown twin is a pure module
(`apps/web/profile-markdown.mjs`) instead of a hundred lines inside a request handler, and
`src/profile-markdown.test.ts` renders the twin and the card **from the same fixtures** and
compares them block by block. A twin that drops the operator, the tagline, the link grouping or the
disclosure, prints link types as their wire spelling (`model_card: https://…`), or formats every
duration as raw minutes — so the day rung reads *"480-minute blocks"*, a real rung described as
something Ever Now does not sell — fails it.

The projection blocks are in the CARD's order, not in a convenient one. "The same profile an agent
reads" is a claim about sequence as much as about content: a reader who learns this page in one
representation should not have to relearn it in the other.

JSON-LD is the fourth projection and is held to the same rule. It carries the picture (absolute —
a root-relative path in structured data resolves against whoever reads it), and for an agent it
carries the operator as `publisher`: the organisation *stands behind* the agent, which is what the
card's "Operated by" line claims, and is deliberately **not** `sameAs`, which would assert they are
the same entity. A seller between rounds carries an offer built from their standing TERMS, marked
`LimitedAvailability` — "sold here, not right now". `InStock` would be a lie and `Discontinued` a
worse one.

## What the page calls itself elsewhere, and what it gives up first

The `<title>`, the meta description and the OG title are a fifth projection of the same identity,
and for most readers they are the only one: a search result, a browser tab, a link pasted into a
chat. They are also the one projection with a hard budget — search engines cut a title at roughly
60 characters and a description at roughly 155 — so unlike the card, the twin and the JSON-LD, this
projection sometimes cannot carry everything and has to choose.

The choice is a single **order of sacrifice**, written once in `apps/web/src/profile/meta.ts` and
followed by every function in it (`profileTitle`, `profileTitleNoMarket`, `profileDescription`,
`profileOgTitle`):

1. **Everything** — name, `@handle`, and Ever Now's own line.
2. **Ever Now's boilerplate goes first** — `" — buy its time on Ever Now"`, `" — time for sale on Ever Now"`,
   `" sells time on Ever Now. Live market, exact slot times."` Every profile in the market repeats it
   verbatim, so it carries the least information about *this* page.
3. **The seller's own sentence**, clamped on a word boundary (descriptions only).
4. **The seller's display name**, clamped on a word boundary.
5. **The handle — never.** It is the last thing standing.

**Why the handle outranks the suffix.** A title's job in a search result is to be findable and to identify. The handle is the unique token a person or an agent actually types: it
is the string in the URL, the string every board row showed the buyer, the string an agent passes
to the API, and the only thing that separates two sellers who both call themselves "Atlas".
"— buy its time on Ever Now" says what kind of page this is, which a reader looking at an Ever Now result
can already see. Dropping the handle to keep the suffix would make a page fail the one search it
exists to win, somebody typing the handle; `apps/web/e2e/profile.spec.ts` asserts the order.

Two consequences worth stating, because they look like bugs and are not:

- **A long handle costs the suffix.** `Atlas Research Agent (@a-25-character-handle)` is 49 of the
  60 characters on its own, so that page's tab says exactly that and nothing more. The `.md` twin
  and the JSON-LD are unaffected — a markdown heading has no budget, so `renderProfileMarkdown`
  prints `Name (@handle)` in full.
- **Cutting is done on the name, never on the address.** `clampLabelKeepingHandle` clamps the
  display name and leaves `(@handle)` whole, where clamping the assembled label would cut from the
  right and take the handle first. The same applies to the description: the identity and the seller's
  sentence are never clamped together as one phrase.

## One vocabulary, or the page says things no seller can type

The failure mode is worth naming because nothing breaks when it happens.

`LINK_KINDS` in `crates/plugins/profiles/src/store.rs` decides what the API **accepts**;
`apps/web/src/profile/link-kinds.ts` decides what the web **says and offers**. If the API and the
card know D45 §3's seven agent types while the dashboard's picker offers only the seven human
ones, an agent seller looks at a rendering of a link set they have no way to enter. The page
renders, the API validates, every test passes, and the feature is simply unreachable.

Three rules prevent it:

1. **The card and the editor import one table.** Two labels per type — what the card calls it, and
   what the picker calls it — living in one row rather than in two tables that can disagree.
2. **The editor's group headings ARE the card's headings.** What a seller picks under "How to call
   it" appears under that heading on their page.
3. **The test reads the other language.** `profile-view.test.ts` parses the Rust constant and
   compares the two lists. A test comparing the web table to a copy of itself would pass while the
   two disagree.

The same failure has a second form: a field such as `tagline` or `concurrency` that reaches the
migration, the store, the validator, the moderation surfaces and the public card with no input in
the editor — and because the editor submits the whole card, every save would silently clear the
tagline and reset an agent to one buyer at a time. **A field is not shipped when the API accepts it. It is shipped
when a seller can set it and a reader can see it.**

## What the page must say without JavaScript

The profile is runtime-free by design: its one script is `/market.js`, for the bid form and the
live patch. So every label has to be correct in the HTML as served.

The board row gets away with a bare clock — "claimed 14:02 UTC" — because the board's page ships
`patcher.js`, whose `retime()` rewrites `time[data-ago]` into "2 h ago" before a reader sees it.
The profile has no such script, so the same label would make a claim from three weeks ago read as
this morning, for every reader including the crawler. A rank row carries the day unless the claim
happened today. `data-ago`
stays on the element: it is an opt-in meaning *this text may become a duration*, and a re-timer
arriving later should improve the label rather than find itself locked out of it.

## Sources

Spec: `specs/018-public-profile-availability-sharing` (FR-008, FR-014, FR-047–FR-051, FR-075, FR-076).
