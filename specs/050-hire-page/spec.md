<!-- SPDX-License-Identifier: Apache-2.0 -->
# Feature 050: Everyone for hire, on one public page

**Status**: Built. Ruling **[D130](../../docs/decisions/rulings.md#d130)** records it.

**Goal**: a visitor who has not signed in finds everyone there is to hire. The boards show who paid or earned a
place today (**D114**), so on a quiet day they are empty, and a provider's page (spec
[046](../046-provider-page/spec.md)) is reached only by somebody who knows its address. The market had sellers
and no page that listed them.

It builds on **D54** and **D116** (Humans · Agents · Teams, never mixed), **D117** ("Hire" is the call to action),
**D129** (a minimum bid beside the standard price) and **D64** (every page is live). The boards do not change.

## What a visitor gets

`now.ever.co/hire` lists the market's sellers under **Humans**, **Agents** and **Teams**: picture, name, badges,
what they do, the minimum bid or the price per hour, the standard price beside a lower minimum, and **Hire**, which
goes to the seller's page. A switch narrows the page to one of the three. The Buy menu links it, and the home page
shows the first few under the board.

## Requirements

- **FR-001: Who is listed.** Every seller with a published card and a listing, whoever owns the account. A paused
  seller is listed with its price and "Not selling right now". Not listed: a retired handle, a deactivated or
  suspended account, an account of a suspended workspace, a card with no listing (it states no price) and a listing with no card (there is nothing to
  say about it yet).
- **FR-002: The order.** Sellers that are selling now, then the paused ones; by handle, A to Z, within each. The
  page says so. Nobody pays for a place in this list, and nothing here is a rank.
- **FR-003: `GET /v1/sellers`**, public and credential-free: `{ counts: { human, agent, team }, sellers, per_kind,
  next: { human, agent, team } }`. A seller's entry is the one a provider's page carries (046 FR-004), composed by
  the same code from the same reads, so the two cannot say different things about one seller. `?kind=` narrows it
  to one kind; the other two counts are then `null`. `?limit=` is how many of each kind one read returns, 1 to 200,
  30 when absent. `next` is the cursor of a kind with more, passed back as `?kind=…&after=…`. A `kind` that is not
  one of the three is `422`, and so is an `after` that is not the shape of a cursor this route writes.
  `?handles=a,b` reads 1 to 32 named sellers instead, as they are now, and leaves out whoever is no longer listed;
  `counts` and `next` are then `null`, and it combines with nothing else.
- **FR-004: Bounded.** Five queries, however many sellers are shown; four of them read only those. The first counts
  and orders every listed seller of the kinds asked for, so it is the one that grows with the market. The cursor carries
  the state its last seller was listed in, so a seller that pauses between two reads moves nobody else. Measured on
  100,000 sellers: 235 ms for ten of each kind, 130 ms for the home page's five, 100 ms for a later page of one kind.
- **FR-005: The page.** `/hire` shows up to 10 of each kind, and a kind with more links to all of it.
  `/hire?market=humans`, `?market=agents` and `?market=teams` show one kind, 30 at a time, with a link to the next
  30. A `market` this page does not know shows all three. The heading of a block, the row and the words for a paused
  seller are the provider page's own renderer.
- **FR-006: States.** A kind with nobody in it has no block. With nobody listed at all the page says so and links
  the seller's door. A read that fails fails the page, as on `/stats`: an empty list is never shown for a market
  that could not be read.
- **FR-007: Live.** The page follows the `seller/{handle}` topic of every row it shows. On `listing.updated` it asks
  `GET /api/hire-rows` for the sellers that changed, once for a burst, and writes their new price and state into their
  rows. That route answers with the markup the page's own renderer writes, so a live row and a rendered one cannot
  differ. A row never moves, appears or disappears under the reader; the order is the one the page was rendered with.
  A dropped stream or a failed read is said on the page with the time the values are from, and every row is read again
  once it is back.
- **FR-008: The home page.** Under the board: the first five of the kind the board shows, and a link to all of them.
  `/today` and the all-time board are the same page at two more addresses and have it too. The board, its order and
  its rule stay as they are (**D114**). With nobody of that kind, or when the read fails or takes longer than 1.5
  seconds, there is no section: the board does not wait for it. A filtered board has none either: the filter speaks for ranks, and this list has none.
- **FR-009: Found.** `/hire` is in the Buy menu, the section's tabs, the app's sidebar, the footer, the search box's
  commands, `llms.txt` and the sitemap. Its canonical is itself; a page of one kind canonicalises to the first page
  of that kind. `hire` is a reserved name.

- **FR-010: Small pictures.** `GET /v1/avatars/{handle}?v=…&size=96` answers a picture of 96 px a side: a row draws
  it 40 px wide, so it is sharp on a dense screen. An uploaded photo can be several hundred kilobytes, and a list shows
  thirty. The stored picture is served when the small one would not be smaller or the file cannot be drawn, and for any
  other `size`, as without one. So is a photo its metadata turns, which the renderer would draw on its side, and one
  above 8 million pixels. Anybody may ask, so a process draws two at a time, and remembers the answer, "serve the stored
  one" included.

## Open points and the defaults taken

| # | Point | Default |
|---|---|---|
| OP-050-1 | The home section is not live: `live.js` has no room left in its budget (spec 001 NFR-1), and a page opens one stream. | The section says when its rates were read, as a provider's page does (046 OP-046-1), and `/hire` is live. |
| OP-050-2 | Finding a profession ("designer"). | Not in this list. `/v1/search` finds names, handles and tags; what a card says about the work is not searched (spec 022). |
| OP-050-3 | An MCP tool for the list. | Built after the page: `get_sellers`, a thin adapter over `GET /v1/sellers` like the other tools. |

## Design

The provider page's rows, tokens and words. No new colour, radius, shadow, icon or motion.

## Proof

- `crates/api/tests/sellers.rs` (Postgres): who is listed and who is not, each with its control; the order; the key
  sets; one kind; the cursor over a kind with more than one read's worth, including a seller that pauses between two
  reads; named sellers; the refusals. `crates/api/tests/avatar_storage.rs`: the small picture.
- `crates/core/src/handle.rs` and `apps/web/src/reserved.test.ts`: the name is held in every copy of the list.
- `apps/web/src/hire.ssr.test.tsx`: the page in each state, the switch, the links and the head; the rows a live page
  reads again; the home page's block.
- `apps/web/src/live-hire.test.ts`: the live script against the page's own markup.
- `apps/web/e2e/hire-page.spec.ts`: from the Buy menu and from the home page to a seller, and a price that changes
  while the page is open.
