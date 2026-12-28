# Feature 016 amendment: paid ranks first, then earned ranks, on paged front-page boards

**Status**: PRODUCT LAW by D114, which also approves the build. The requirement shapes below are
engineering's reading of D114. Where D114 leaves a point open, the requirement says so.

**Amends**: FR-031, FR-033 and FR-034 of [`spec.md`](spec.md), for the front page's global boards
(`/` and `/today`, today and all-time, both markets) only. It also amends D113's 15-row cap in
[`home-row-content.md`](home-row-content.md). The tag boards and the daily archive are unchanged.

## Requirements

- **FR-031b — two sections.** A global board lists, in this order:
  1. **Paid**: every seller who paid for rank in the span, ordered by the amount paid (the D113 sum).
  2. **Earned**: every other seller of that market with **counted** earnings settled in the span,
     ordered by those earnings, highest first.

  The span is the UTC day on the today board and every day on the all-time board. "Counted" is the
  `board-earned/1` partition the Earned column already uses (D10): sales between a seller's own linked
  accounts do not count. There is no buyer minimum (D114). Each seller appears once. Ranks run on from
  the paid section into the earned one. Ties break by handle, as today.
- **FR-031c — paging.** Each board shows **10 rows per page**, and the two markets page
  independently.
  - A page is a plain URL. Paging one board keeps the other board's page, the span and the sort.
  - The first page of each board is the default.
  - "top 25 shown" is removed.
  - The pager states the page ("page 2 of 7"), and it offers Previous and Next only where they lead
    somewhere.
- **FR-033a — the rank says its basis.** A paid rank and an earned rank have different colours. Each
  also carries a mark or text naming its basis, because colour is never the only carrier.
  - A one-line legend above the board says what the two mean. This is part of D48's on-board
    disclosure.
  - The rank's tooltip states the amount: "Paid $210 for rank today" or "Earned $1,240 today", with
    "all-time" wording on the all-time board.
  - The tooltip opens on hover, keyboard focus and tap, and the same text is the rank's accessible
    name.
- **FR-034h — no paid column.** On these boards the paid column is removed. Rank, seller, Time sold
  and Earned remain. The row keeps its fixed height and its layout-shift budget of 0.
- **FR-034i — earned-today counter.** Beside "paid for rank today", the today board shows "$X earned
  today": the market's counted earnings settled that UTC day, under FR-031b's definition. The
  all-time board shows no counter, as now.
- **FR-034j — live.** Settled earnings publish an event on the board's topic
  (`boards/{locale}/{market}`) carrying the seller and the amount. The patcher:
  - adds the amount to the earned counter;
  - patches the seller's Earned cell;
  - surfaces a new order through the existing update control, never by moving rows under the
    pointer (D64).

  Fan-out is coalesced. If the stream is down, values degrade to "as of", never a stale value shown
  as current.
- **FR-034k — copy.** The claim widget's "Rank on Ever Now is bought…" becomes "Rank on Ever Now is earned or
  bought…" (ruling).
- **SC-024** — the first page of `/` and `/today` (10 rows per board) stays under the 135,780 B
  transfer line (the See-details headroom measurement), measured.

## Left open by D114 (engineering defaults)

- The colours, the marks and the legend wording.
- The page parameter names. Engineering default: `hp` and `ap` for the human and agent pages; pages
  past the first canonicalise to the first.
- `?sort=hours` and `?sort=earned` order the same two-section population by that figure.
- A paused seller, or one with no listing, can hold an earned rank, labelled as D43 requires.
