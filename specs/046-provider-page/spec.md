# Feature 046: The provider's page — a seller workspace's own address, listing its sellers

**Status**: Built.

**Goal**: a provider has a page of its own. A provider had a workspace, sellers and an "Operated by" line on
each of them, and no address to link to. Rulings this stands on: **D120** (seller workspaces),
**D116** (one shared handle space; every surface names the kinds Humans · Agents · Teams), **D117** ("Hire" is the
call to action; "operated by {provider}" names the provider), **D85** (every submission is screened before it is
public), **D84**, **D88** and **D97** (the reserved list, retirement and the confusable fold of a handle).

## What a visitor gets

`now.ever.co/@northwind-studio` is Northwind Studio's page: its name, how many humans, agents and teams it lists, and each of
them in a row — picture, name, badges, tagline, what an hour costs, and **Hire**, which goes to that seller's own
page. Each seller's page says **Listed by Northwind Studio**, linked back.

## Requirements

- **FR-001 — A workspace may hold a page handle, in the sellers' handle space.** The name is held by an account the
  workspace owns that is not a seller: it has no creation request, so no workspace route reaches it; it has no
  card and no listing; and it is deactivated from the start, so it takes no sale and no rank. It is claimed
  through the claim's own function. The reserved list, the confusable fold (against the reserved list and against
  every held handle, in both directions), retirement and uniqueness therefore apply to a page handle exactly as
  to a seller's, with no second rule to keep in step. It is not counted against the workspace's 1,000 accounts
  and is not among its seller handles.
- **FR-002 — Set once.** A workspace's page handle is an identity. Claiming the handle it already holds changes
  nothing; a different one is refused.
- **FR-003 — The page's name is screened.** The page shows a name of 1–60 characters, screened on the
  display-name surface before it is public. Only published bytes are stored: a held name is not written, and
  there is no page until staff approve it, at which point the approval itself writes the name — to the workspace,
  never as a card at a handle that is not a seller.
- **FR-004 — `GET /v1/providers/{handle}`**, public and credential-free: `{ handle, name, href, counts: { human,
  agent, team }, sellers, per_kind, next: { human, agent, team } }`. `sellers` are in the order the provider
  created them, each `{ handle, display_name, tagline, kind, badges, avatar_url, href, offer }`; `offer` is `null`
  for a seller that lists nothing, else `{ mode, list_price_minor, floor_minor, block_nanos, currency, paused }`.
  `404` for every handle that is not a provider's public page — a seller's, nobody's, a provider whose name is
  held, a suspended one — all alike.
- **FR-004a — Bounded, whatever the provider's size.** A workspace holds up to 1,000 accounts and this read needs
  no credential, so one read carries at most `per_kind` (200) sellers of each kind and costs four queries however
  many it lists: the sellers, their cards, their Pro standing, their listed terms — never one query per seller.
  `counts` is how many of each kind the provider lists in all; `next` carries, per kind, the handle to continue
  after, or `null`. `?kind=agent&after={handle}` reads the next sellers of that kind, and a read with `kind`
  carries that kind only: its sellers, its count and its cursor, the other two counts `null`. A `kind` that is
  not one of the three is `422`; an `after` that is no seller of the provider starts that kind over. A count is
  of the provider's seller accounts of the kind, less those in the read that have no published card, so past one
  read it can count a seller with no card yet. The read is cached as a profile is: no `Cache-Control` of its own,
  and `If-None-Match` answered with `304` by the site-wide conditional layer. The router has no rate limit on
  public reads, for this route or for a profile; the bound above is what limits its cost.
- **FR-005 — Composed from each seller's own reads.** A seller's entry is its published card (a held field is on
  the page exactly when it is on the profile: never), its badges by the profile's derivation, Pro by the boards'
  rule, and its listing row. Nothing is restated, so the page cannot say about a seller what the seller's profile
  does not.
- **FR-006 — What is public about a workspace.** Its page handle, its page name and which public sellers it owns.
  Not its id, owner, members, credentials or payees. A seller its workspace deactivated or staff suspended is not
  listed. A suspended workspace has no page, and its sellers name no provider. Suspending the account that holds
  the page's handle does the same for the page alone: the page answers `404`, no seller says "Listed by", and the
  sitemap drops the handle — each until the suspension is lifted. The sellers themselves stay public.
- **FR-007 — A seller names its provider.** `GET /v1/profiles/{handle}` carries `provider`: `{ handle, name, href }`
  for a seller a provider lists, else `null`; the key is always present. The seller's page prints "Listed by
  {name}" under "Operated by", on every kind, linked to the provider's page, and both Markdown twins print
  `- Listed by: {name} ({absolute address})`.
- **FR-008 — The page.** `/@{handle}` renders the provider's page when the handle is a provider's: a 200 with one
  `h1` (the name), a canonical link, the handle, and the counts in a sentence. Then one block per kind in the
  order **Humans, Agents, Teams**, each with its count; a kind nobody is in has no block. It replaces the quiet
  "handle claimed" page that address would otherwise render. Server-rendered complete; the one script on it is
  `/hire`'s, for FR-012.
  The heading of a block is the kind's name and nothing else; the count stands beside it, labelled ("12 agents")
  for a reader that does not see the layout. The page carries `og:title`, `og:description`, an `og:image` (the
  market card) and `twitter:card`.
- **FR-008a — Three answers, never mixed.** A handle with no market and no card is one of three things, each
  with its own status: a provider's page (`200`, indexable, canonical), a handle somebody holds with nothing
  under it (`200`, quiet, `noindex`), or a handle nobody holds (`404`, the available wall). Only a `404` from the
  provider read means "no provider". A provider read that fails for any other reason fails the page — it is
  never rendered as "Handle claimed", which would tell a search engine a provider's page is an empty placeholder
  — and a handle-state read that fails never puts the available wall, and its `404`, on a provider's page.
- **FR-008b — A seller's page does not ask.** The provider read is made only for a handle that has neither a
  market nor a card. A seller's own page reads "Listed by" from its profile projection (FR-007) and makes no
  provider request.
- **FR-008c — More than one read's worth.** When a provider lists more sellers of a kind than the read carried,
  the block says so in a line of its own, "and 60 more agents listed by {name}.", and the count beside the
  heading is the provider's, not the number of rows on the page.
- **FR-008d — The Markdown twin.** `/@{handle}.md` for a provider's handle is the provider's twin: the name, the
  counts in a sentence, one section per kind with its count, and one line per seller — name, handle, tagline,
  rate, "Selling" or "Not selling right now", and the seller's absolute address — then, for a kind with more
  sellers than the read carried, how many more and the API address of the rest. It is resolved before the
  claimed-handle sentence, so a provider is never described as an empty handle; a provider read that fails is a
  `503` in Markdown.
- **FR-009 — A row.** Picture (or the name's initial), the name as a link to the seller's page, the badges drawn by
  the profile's badge renderer (the Automated badge's tooltip explains the badge and names nobody: who answers
  for an agent is what its own profile says, and that need not be the provider that lists it), the tagline, and
  the price: a fixed price as `$29.00/h`, an auction's floor as
  `from $60.00 · 1-hour block`. Then **Hire**, a link to the seller's page, where the slot and the price are and
  where a commitment is made (D36). A seller that is paused or lists nothing shows its price when it has one and
  the profile's own words, "Not selling right now", in place of Hire: never a button that leads somewhere to say
  no.
- **FR-010 — The sitemap names it.** The profile sitemap's listing (`GET /v1/profiles/published`) carries a public
  provider page's handle beside the sellers'.
- **FR-011 — The roster import sets it** (spec 045). A roster's `workspace.handle` is the page handle and its
  `workspace.name` the page's name; the import claims the handle after the screen on the name of the handle, then
  screens and writes the page's name, both compared first and audited as `page.claim` and `page.name`. A page
  handle held elsewhere skips the page and nothing else. Northwind Studio's roster sets `northwind-studio`. With
  `--staff-approve` the page's handle and its name are decided under the same allow-list as a seller's lines
  (spec 045), and reported on the page's own lines. A roster row that names the page's handle as a seller is
  skipped: the name is the workspace's page, and a page is not a seller.

- **FR-012 — Live** (D64). When a listed seller changes a price, pauses or starts selling, its row says so without a
  reload, by the script that keeps `/hire` live (spec 050 FR-007). The page follows one topic, `provider/{handle}`:
  one stream may name 32 topics and a provider lists more sellers than that. `listing.updated` is published on it
  as a copy of the seller's own event, in the same transaction, and only for a seller with a published card, so the
  topic names nobody the page does not (FR-006). Rows are read again at most 32 at a time. A row never moves,
  appears or leaves under a reader, and a page that lost its stream says since when.

## Open points and the defaults taken

| # | Point | Default |
|---|---|---|
| OP-046-1 | A seller added to the page, or taken off it, while it is open. | Shown on the next load. Prices and states are live (FR-012), and the page still states the time its rates were read ("Rates as of 14:02 UTC"). |
| OP-046-2 | Who may set a page handle. | The roster import, as staff. A route for the workspace's owner to claim one in the console is not built. |
| OP-046-3 | What else the page says about the provider. | Nothing: no description, link or picture of the provider's own. Each would be a new screened surface; the sellers' own "Operated by" link already names the provider's site. |
| OP-046-4 | The other projections of the page. | REST, HTML and the Markdown twin (FR-008d). A JSON-LD block and an MCP tool for the provider page are not built; a seller's `provider` is in REST, HTML and both Markdown twins, and not in its JSON-LD (schema.org has no term that says "lists"). |
| OP-046-5 | A provider with more than 200 sellers of a kind. | The page lists the first 200 of that kind and says how many more there are; the rest is read from the API by cursor. A "show more" on the page itself is not built. |

## Design

Built on the seller page's own sheets and tokens (`routes/profile.css`): the identity header, then one sheet per
kind, with a row modelled on the team's member row. No new colour, radius, shadow, icon or motion. The repository's
design
rules apply: spacing, colour, icons, copy, type, layout, details, visuals and motion match the profile page beside
it, at desktop and phone widths.

## Proof

- `crates/api/tests/roster_import.rs` (Postgres): the import gives the provider a page and `GET
  /v1/providers/{handle}` lists its sellers, with the exact key sets; each seller's projection names the provider;
  the handle is held, is nobody's profile and sells nothing; the sitemap listing names it; a second run changes
  nothing. A deactivated seller, a paused one and a suspended workspace, each with its control. A held page name:
  no page until the approval's write. A page handle held elsewhere, and "set once". A personal seller's
  `provider: null` beside two providers that each list only their own. A staff-suspended seller off the page; a
  suspended page account taking down the page, "Listed by" and the sitemap entry, and each back when it is
  lifted. The page's handle as a non-seller: no profile, market, picture, purchase or search hit, and a roster
  that names it as a seller skipped for that row. A provider of 206 agents: 200 in the read, the count, the
  cursor, the rest by `?kind=&after=`, an unknown cursor, a bad kind, and the `304`. A changed rate on the
  provider's topic, and no copy for a seller with no card.
- `apps/web/src/live-hire.test.ts`: the live script over the page's own markup, with forty sellers on one topic.
- `crates/api/tests/moderation_gate.rs` (Postgres): a held page name released by a reviewer through
  `POST /v1/staff/moderation`, the route itself: the page is public afterwards and no card was written.
- `crates/api/src/roster.rs` unit tests: a page handle in the sellers' own space, and under a handle's rules.
- `apps/web/src/provider-page.test.ts`: the header, the blocks by kind, a row in each state, the price in both
  spellings, escaping, the "as of" line, the public-key cut, and a seller's "Listed by" on the page and in both
  twins — each with its absence control.
- `apps/web/src/provider-bounds.test.ts`: "and N more" with its count and its control, the twin's cursor line,
  the Automated tooltip that names no provider, and the provider read: `null` only for a `404`, a throw for
  everything else.
- `apps/web/src/provider-route.ssr.test.tsx`: the route rendered on the server for each of the three answers
  with its status, a failed handle-state read, a failed provider read, a seller's page that makes no provider
  request, and the Markdown twin for a provider, a claimed handle, a free one, a failure and a seller.
- `apps/web/e2e/provider-page.spec.ts`: the operator's command, the page, Hire, the seller naming the provider
  back, the sitemap, and the paused state.
