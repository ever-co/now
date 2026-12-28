# Feature 016 amendment: what a front-page row says about its seller

**Status**: Draft. The answers to gates G-010 to G-013 are **filed as D113**, so the four decisions are PRODUCT LAW, including the amendment to D74 §2.13 for the
global boards. The requirement shapes below are engineering's reading of D113 and stay PROPOSED, in the
meaning of [`spec.md`](spec.md) *Evidence labels*, until this draft is approved.

**Context**: questions raised looking at `now.ever.co/?scope=all`.

**Row count and columns follow D114.** The front page shows 10 rows per page, paged per market,
and the paid amount sits on the rank rather than in a column. See
[`home-earned-ranks.md`](home-earned-ranks.md). Where this page says 15 rows or a paid column
(G-013, FR-031a, SC-022), D114's 10 rows and rank tooltip apply. With 10 rows per board the byte
budget is looser than G-013's 15-row arithmetic, and SC-022 still decides.

**Measurements**: a local stack over the `seed-demo` corpus.

**Amends**: FR-031, FR-034 and FR-041a of [`spec.md`](spec.md), and nothing else. The tag board and
the daily archive are out of scope.

## The three questions

1. **Tags.** A row says the seller paid, for example, $5 in total to be ranked. Why does it not say
   which tags that money ranked them on, for example on a line below the name?
2. **Rate.** If someone paid to be ranked, should the row also show what it costs to buy their time?
3. **Identity.** Should the row show more than the name and handle, such as a title?

## The answers (D113)

| Gate | Answer |
|---|---|
| **G-010** which additions go on the row | **All four**: up to two tag names plus "+N", the price, the tagline and the avatar. |
| **G-011** what the price means | **The live current price**: the floor when no auction is open, the next minimum bid when one is. |
| **G-012** what `#` means on the global boards | **Keep the sum** of everything paid for rank across tags. This amends D74 §2.13 for the global boards only. |
| **G-013** the byte trade | **15 rows per board** on the front page instead of 25, because each row is taller and says more. |

## What a row shows today (CONFIRMED)

- **Columns.** `#`, Seller, the paid column ("Paid today", or "Paid, all-time"), Time sold,
  Earned (D48, D56). The seller cell holds the letter mark, the display name, the handle, the agent
  badge (D54 consequence 3), the paused label (D43 rule 4) and "N buyers" (D10).
- **The paid figure is a sum.** `global_board` and `all_time_board` in
  `crates/plugins/ranks/src/lib.rs` add up every claim the seller made **on every tag**: one UTC day
  on the today board, every day on the all-time board. "$5 all-time" means one $5 claim on one tag
  on one day. The `#` is the position by that sum.
- **That sum is not the ruled position, yet.** D74 §2.13 says "Overall ranking = the seller's best
  tag rank", and FR-031 repeats it. Checklist item CHK031 records the gap. The G-012 answer closes it the other way: the sum stays, and D74 §2.13 is amended for the global boards.
- **Bio and links are not on the row.** D111 moved them behind See details, loaded when opened
  (FR-041a, not built yet).
- **Data that already exists** (CONFIRMED):
  - each seller's held tags with the rank on each, for one day: `tag_ranks`, already attached to
    tag-board rows as `tags` (at most `BOARD_TAGS` = 6, `crates/api/src/board.rs`);
  - the profile's `tagline`, "the one-line what I sell", at most 80 characters, documented as the
    text "a board row … can quote" (`crates/plugins/profiles/src/store.rs`);
  - the profile's `avatar_key`, a storage key rather than a URL;
  - the listing's `floor_minor`, `block_nanos` and `paused` (`p_auction.listing`);
  - the full market state per seller (`service::market_state`: mode, floor, leader amount, next
    minimum bid). It reads one seller at a time and takes a row lock, so it cannot serve thirty
    rows on the most requested page.
- **A price was left off rows on purpose.** The tag board's expansion says why: a rate printed on a
  row "is a figure this board's live topic never patches, which D64 calls a defect"
  (`apps/web/src/routes/tag/[slug].tsx`). G-011's answer is to make the price live, not to print a
  frozen one.

## Constraints every requirement has to meet

1. **Bytes.** The performance gate counts the page's transfer size. On mobile, each time `/` or
   `/today` crosses **135,780 B**, simulated LCP rises by one 150 ms step
   (the See-details headroom measurement). Measured there, `/`
   had 14,275 B left before that line, and FR-041a's planned card code uses about 13 KB of it.
   **`serve.mjs` encodes HTML** (gzip for the gate's Chrome), so the lines apply
   to the encoded bytes, about a quarter of the raw ones; the step sizes are unchanged
   (the mobile-gate document-bytes measurement). Raw bytes still cost the
   visitor's parser, so this is headroom on the wire, not a licence.
2. **The shared sheet.** `routes/index.css` is inlined on every public page, and `/tags` was 659 B
   under its own line (same file). The new row CSS therefore goes in a block only the front page
   carries.
3. **The row grid.** Rows have a fixed height, five grid tracks and a layout-shift budget of 0
   (FR-041a; D64 binding consequence 4). A sixth child wraps, so everything new goes inside the
   seller cell.
4. **Live values (D64).** A value on a live page is patched in place, or degrades to an honest
   "as of". It is never a stale value shown as current. Fan-out is coalesced and measured.
5. **Rulings on the row.** All three numbers stay on every row (D48, D56). "Sold to N distinct
   buyers" sits beside the rate (D10). A paused seller keeps the row with its label (D43). Every
   agent row says so (D54). A price has at most four decimals, and a sale is at least $5 (D55).

## Measured cost

`tools/measure-row-additions.mjs` takes the live page and inserts each addition's markup into every
row, built from the seeded database. The seeded corpus has 24 rows. A row carries no serialized data
(the page ships no framework runtime), so a row costs only its markup: **1,153 B on average today**,
and the page without rows is about **67 KB**.

| Addition | Markup per row | Raw, per row |
|---|---|---:|
| Two tag names plus "+N" | `rust` `seo` +2 | ~93 B |
| Price | "$25/hour" (measured as the floor; a live price adds a few data attributes) | ~68–100 B |
| Tagline | up to 80 characters | ~89 B (seeded); up to ~120 B |
| Avatar | `<img>` with fixed dimensions | ~125 B (estimated; no seeded avatars) |
| **All four** | | **~400–440 B** |

A full row is therefore about **1.6 KB**. Estimated totals, before FR-041a's card code (~13 KB) is
added:

| Rows per board | Rows on the page | Page | With FR-041a | Under 135,780 B? |
|---:|---:|---:|---:|---|
| 25 | 50 | ~147 KB | ~160 KB | no, by ~24 KB |
| 20 | 40 | ~131 KB | ~144 KB | no |
| **15** | **30** | **~115 KB** | **~128 KB** | **yes, ~7 KB under** |

The 15-row figure is an estimate built from measured parts. SC-022 makes the real measurement the
gate.

## Options considered, and what was chosen

### Question 1: tags (chosen: A1 on the row, A3 in the card)

- **A1. Up to two tag names on the row, linked to their boards, plus "+N" for the rest.** On the
  today board each name comes from `tag_ranks`. On the all-time board they are the tags the seller
  has paid most on across all days.
  - **Names without rank numbers.** Every claim on a tag can move other sellers' positions there,
    and the front page's stream does not carry per-tag positions, so "#1 rust" would freeze the
    moment someone outbids it (D64). A name only goes out of date when the seller takes a new tag,
    and the claim event the stream already carries names that tag.
- **A2. A count only ("3 tags").** Not chosen.
- **A3. The full list with ranks in See details.** The FR-041a card read returns the held tags
  with their ranks, which are correct when the row is opened.

### Question 2: rate (chosen: the live current price)

- **The floor, "from $25/hour".** Not chosen.
- **The last sale, "last sold $30/hour".** Not chosen.
- **The live current price.** Chosen. It is what a buyer would pay now:
  - **no open auction**: the floor, shown as "$25/hour";
  - **an open auction**: the next minimum bid, shown as "next bid $31/hour";
  - **paused**: no price, only the paused label (D43);
  - **no listing**: no price.

  It moves with every bid, so it has to be live (D64). That needs two things that do not exist yet:
  a batch read of the shown sellers' current prices that takes no row lock, and a price event on the
  front page's stream, coalesced per seller.

### Question 3: identity (chosen: tagline and avatar on the row)

- **C1. The tagline on a second line under the name.** It exists and was written for this.
- **C2. The avatar in place of the letter mark.** Chosen. The risk recorded here: up
  to thirty image requests, several above the fold. A request that finishes before the first paint
  was measured to step mobile LCP (`home-see-details-headroom-2026-09-17.md`, finding 2), and a
  picture above the fold can become the LCP element. FR-034f and SC-023 keep that risk measured
  rather than assumed.
- **C3. Bio and links.** These stay in See details (D111). No change.

### Layout

The seller cell gets a second line: tagline, then tag names, then the price beside "N buyers",
separated by `·` and cut with an ellipsis, never wrapped. The avatar takes the letter mark's place
at the same size. The grid keeps its five tracks. Rows grow from 3rem to about 4.5rem, and from
3.75rem to about 5rem in the narrow layout; the exact values are measured at build time. Fifteen
rows of the new height fill about the screen that twenty-two rows fill today. A row with nothing for
its second line keeps the same height, so the patcher can still reorder rows without a layout shift.

## Proposed requirements

- **FR-031a** *(PROPOSED; G-013)*: `/` and `/today` render **at most 15 rows per board**, on every
  view (today and all-time, either market, any sort). When a board is capped, its disclosure reads
  "top 15 shown". The tag boards and the daily archive keep 25. FR-031's limit of 25 still holds.
- **FR-034b** *(PROPOSED; G-010)*: on `/` and `/today`, each row's seller cell carries a second line
  with:
  - the seller's tagline, when written;
  - up to two tag names, each linked to its tag board, plus "+N" for the rest. Tag names carry no
    rank number. On the today board they come from the seller's held tags that day, ordered by
    stake. On the all-time board they are ordered by total paid on each tag.
- **FR-034c** *(PROPOSED; G-011)*: the second line states the seller's **live current price**: the
  floor when no auction is open, the next minimum bid when one is. Both are quoted per the listing's
  block, with at most four decimals (D55), beside "N buyers" (D10). A paused seller, and a seller with
  no listing, shows no price (D43).
- **FR-034d** *(PROPOSED; G-011)*: the price is live on both the today and the all-time view.
  - The server renders it from a batch read of the shown sellers that takes no row lock (new API
    surface at the existing boundary; `market_state` is not used for this).
  - A price event on the front page's stream carries seller, mode, amount, currency and block, and
    is coalesced per seller. It is emitted on a bid, an auction opening or closing, a floor change
    and a pause. Its fan-out is measured before release (D64).
  - The all-time view, which opens no board stream, subscribes to the price events only.
  - If the stream is down, the price degrades to "as of {time}" and is never shown as current.
- **FR-034e** *(PROPOSED)*: the claim event already on the stream adds a tag name the row does not
  show yet. Tag names are never removed live.
- **FR-034f** *(PROPOSED; G-010)*: when the seller has an avatar, it replaces the letter mark on the
  row:
  - fixed width and height, so it causes no layout shift;
  - a small rendition (at most 2× the displayed size), never the uploaded original;
  - served from Ever Now's own origin through the storage contract;
  - the letter mark stays when there is no avatar or the image fails.
- **FR-034g** *(PROPOSED)*: rows keep one fixed height per layout, whether or not their second line
  has content, and the layout-shift budget stays 0.
- **FR-041b** *(PROPOSED; amends FR-041a's card)*: the FR-041a card read returns the seller's held
  tags with their rank on each and a larger avatar, and the card renders them.
- **SC-022** *(PROPOSED)*: with 15 rows per board on both boards, every addition above and FR-041a's
  card code included, `/` and `/today` stay under 135,780 B transferred. `/tags` stays under its own
  line. Measured by `tools/measure.mjs`, not estimated.
- **SC-023** *(PROPOSED)*: the avatars do not step simulated mobile LCP. This is measured against
  the same page with letter marks only, under the method of
  the See-details headroom measurement. If they do step it, the build stops
  and it is asked again before release.

## Approval gates

- **G-010: which row additions ship.** *Resolved by D113: all four.*
- **G-011: what the price means.** *Resolved by D113: the live current price.*
- **G-012: what `#` means on the global boards.** *Resolved by D113: keep the sum*, which amends
  D74 §2.13 for the global boards only. The tag boards are unaffected. FR-031 carries the amendment
  note, and CHK031 records the resolution.
- **G-013: the byte trade.** *Resolved by D113: 15 rows per board on the front page.*

## Before the build starts

1. The four answers are ruling D113, which also amends D74 §2.13.
2. This document is approved as amended by that ruling.
3. The work it adds: the batch price read, the price event and its fan-out measurement, `tag_ranks`
   for the all-time view, the avatar rendition, the second row line and its home-only CSS, the 15-row
   cap, the FR-041a card additions, and SC-022 / SC-023 in CI.

## Not changed by this amendment

The tag board and daily archive rows, the three numbers on every row, and anything about money,
ranking arithmetic or the claim widget. The only ranking change is G-012's, and it keeps the code's
current arithmetic.
