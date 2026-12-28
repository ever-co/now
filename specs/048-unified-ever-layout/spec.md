<!-- SPDX-License-Identifier: Apache-2.0 -->
# Feature 048: The layout every Ever product has

**Status**: Built. Ruling
**[D128](../../docs/decisions/rulings.md#d128)** records it.

**Goal**: now.ever.co feels like Ever's other product websites, with no
side column and no assistant strip on any page; the home page opens with the prompt the other sites have; a
signed-in person gets the Ever Works layout (sidebar with a switcher on top and the person at the bottom, the AI
chat beside it, the page to the right); and the switch to Ever's other apps is there signed in and signed out, in
the place the person's setting says.

It amends **D48** and **D65** (where the assistant is and how it starts), **D105** (constraint 2: a prompt on a
public page) and Feature **025** (the header, the sidebar per section, the footer).

## What a visitor sees

A header with the Ever figure, the product's name, menus, search, the theme, Sign in and Get Started; the page at
full width; a footer in columns with Ever's other products. No column at either side. The home page opens with a
prompt: they write what they want, sign in with an e-mail link, and Ever SI has their question on the other side.

## What a signed-in person sees

On the market and the dashboard: the sidebar, Ever SI beside it, the page. Every other page is the website, with
their account in the header.

## Requirements

- **FR-001 — No side column on the website.** No public page renders a column, a rail or a drawer beside the page at
  a desktop width. A section's pages are in the header's menus and in a row of tabs under it; a long read's
  sections are in an "On this page" list in the same row. **A page that opens with the prompt has no such row**: the
  home page is the prompt and then the board, and the row appears once the visitor chooses a board (Buy in the
  header, a market, an order). `/today` is that board's address; its canonical stays `/`.
- **FR-002 — The header and the footer are Ever's.** Order, parts and copyright line follow the shared
  specification for Ever's websites. Below 64rem the menus become one sheet that holds everything the header does.
- **FR-003 — The prompt.** `/` and `/sell` open with a labelled text area, four examples and one button. It calls
  nothing and stores nothing on the server: the words stay in the browser, go through the sign-in, and are put to
  Ever SI once. They are never in an address (D107). Without a script it is a link to the sign-in page.
- **FR-004 — The app frame is for a signed-in person, on the market and the dashboard.** `isAppRoute` is the one
  list. A signed-out page carries none of the frame's markup, script or styles (D105 §7); the build and two browser
  tests hold that.
- **FR-005 — The sidebar.** From the top: the app launcher and the product's name, search, a create button, the
  navigation in groups, and the person with their menu (preferences, theme, sign out) at the bottom. It collapses to
  icons, and the choice is kept. Below 64rem it is a drawer.
- **FR-006 — Ever SI.** A panel between the sidebar and the page. A person can close it, open it, drag or arrow-key
  its edge between 320 and 640 px, and give it the whole page. It is open from 85rem until they say otherwise:
  below that a board beside it would lose its wide grid.
  Below 64rem it is a full-screen sheet. The conversation is kept in that browser tab, for the person who had it, and ends with a sign-out.
- **FR-007 — What Ever SI answers today.** From this site's own pages and search: the people and tags that match, or
  the page that answers. It calls no model (D104 is not switched on) and says what it is. `POST /api/si` answers a
  signed-in person on this site only, and writes nothing down (D107).
- **FR-008 — The app launcher.** The one package every Ever product uses (`@ever-co/ui`), on the turning figure, in
  both shells. A person chooses under Preferences where it sits in the app: the sidebar, the top bar, or a column of
  its own at the left edge; and which products it lists.
- **FR-009 — The gates do not move.** Performance, accessibility, layout shift, script and stylesheet budgets, no
  third-party request on a page load, and every page live (D64) hold as they were.

## Not in this change

- **A model behind Ever SI.** It needs the routing D104 §4 leaves open and a key. The panel's request and answer
  shapes are the ones it will use.
- **Preferences on the account.** The theme, the frame and the launcher are kept per browser.

## Success criteria

- **SC-001** No public page has a side column at 1280 px; every public page has the same header and footer.
- **SC-002** A question typed on the home page signed out is answered in Ever SI after the sign-in, without being
  typed again and without appearing in any address.
- **SC-003** Signed in, the sidebar, Ever SI and the page fit from 320 px to 1920 px with no sideways scroll, in both
  themes, and pass the accessibility check.
- **SC-004** The launcher opens from the figure on every page, signed in and signed out.
