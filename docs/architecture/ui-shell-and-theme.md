# The UI shell and the theme

This page is the design record for how Ever Now *looks*: the design tokens, the two shells
(D128), the component vocabulary every page shares, what each page carries, the byte budgets of the
shell's scripts, how accessibility is held, and the exact commands that prove all of it. The
`packages/kit` and `packages/shell` tiers are one-line stubs, so everything below lives in
[`apps/web/src/app.css`](../../apps/web/src/app.css), [`apps/web/src/app.tsx`](../../apps/web/src/app.tsx)
and [`apps/web/src/shell/`](../../apps/web/src/shell/) until there is a second consumer to justify
lifting it into a package.

## The one-paragraph identity

Ever Now is an editorial object: a ranking with a disclosure, "here is who paid to be seen today, and
here is what they delivered" (D48). It wears the shared Ever style: a dark ground, Geist type and a violet
accent (§9), and the Ever lockup (§10). Figures are tabular so a live patch moves a digit and nothing
else; datetimes and rank numerals are monospaced; one colour, `--signal`, marks what is live, current or
focused, and never a money button. No emoji and no illustration: the board is the picture. Dark is the
default and light can be pinned.

## 1. Design tokens

All tokens are CSS custom properties on `:root`. Every colour is written **once**, as
`light-dark(light, dark)`; which side applies is decided by `color-scheme` alone. Since Feature 025
(§9) `:root` sets `color-scheme: dark` unconditionally and `:root[data-theme="light"]` is the one
way to light: dark is the ground state with or without a script, the OS preference is deliberately
not consulted, and light exists only as a pin (spec 025).
Lightning CSS (Vite's minifier) compiles `light-dark()` down to a `var()` pair keyed on the same
`color-scheme`, so the served stylesheet needs no browser support for the function itself. Only
the two shadows, which are not colours, are restated per theme (dark swaps them for a hairline).

### Colour

The values are in §9. The roles:

| Token | Used for |
|---|---|
| `--bg` | the page |
| `--surface` | cards, panels, the sidebar, inputs |
| `--surface-2` | inset strips (column headers, feed, avatar) |
| `--fg` | text, primary buttons (fill) |
| `--muted` | secondary text; legal for body copy, not only labels |
| `--faint` | placeholders and disabled text only (≥ 3:1, never body copy) |
| `--line` | hairlines |
| `--line-strong` | **input, select and textarea borders, and table/column rules** (WCAG 1.4.11), because *there* the box is the only thing saying a control is present. **Not buttons, badges or chips** (§9 *The labelled-control border*): those carry their own label |
| `--accent` / `--accent-ink` | **the primary action fill and its text** — the name every button rule uses (`.bid-submit`, `.claim-form button`, `.dash-form button`) |
| `--signal` / `--signal-ink` | live dot, current nav marker, focus ring, "new order available" |
| `--warn-fg` / `--warn-bg` | the stale-note / draft banner pair |
| `--danger-fg` / `--danger-bg` | refused actions (`.dash-error`) |
| `--ok` | the verified tick |

Every pair is checked with the WCAG luminance formula, not by eye: text pairs ≥ 4.5:1 and UI pairs
≥ 3:1, in both themes. Text ON the accent needs
its own token per theme, because no single ink survives both.

### Type

The two faces are Geist Sans and Geist Mono, self-hosted (§9 *Type*).

| Token | Stack | Role |
|---|---|---|
| `--font-sans` | Geist Sans, its metric-matched fallback, then the system sans stack | body, UI |
| `--font-serif` | the same stack as `--font-sans` | h1/h2 and the big figures on `/stats` |
| `--font-mono` | Geist Mono, its metric-matched fallback, then the system mono stack | rank numerals, UTC datetimes, code |

Scale (rem, with the two display sizes fluid): `--text-xs .75` · `--text-sm .875` · `--text-md 1`
· `--text-lg 1.125` · `--text-xl 1.375` · `--text-2xl clamp(1.75rem, 1.35rem + 1.4vw, 2.25rem)`
· `--text-3xl clamp(2.1rem, 1.6rem + 2vw, 2.9rem)`. Leading: `--leading-tight 1.15`, `--leading 1.6`
(`body`'s line height),
`--leading-loose 1.65`. Every numeric surface sets `font-variant-numeric: tabular-nums` through
the `.num` mixin selector list (`.amount, .sold, .earned, .rank, .counter-value, .stat-value,
.dash-amount, .tag-paid, …`).

### Space, radius, shadow, geometry

- `--space-1 .25rem` … `--space-2 .5` · `-3 .75` · `-4 1` · `-5 1.5` · `-6 2` · `-7 3` · `-8 4`.
- `--radius-sm 4px` · `--radius 8px` · `--radius-md 10px` · `--radius-lg 14px` · `--radius-pill 999px`.
  `--radius-md` is the CTA radius, worn by `.btn-cta`.
- `--shadow-1` (a resting card), `--shadow-2` (something floating: the order notice, the mobile
  drawer) and `--shadow-pop` (menus). §9 *Shadows* has the values.
- `--sidebar-w 14rem` · `--assistant-w 20rem` (user-resizable 15–35rem, persisted) ·
  `--assistant-rail 3rem` (collapsed) · `--topbar-h 3.25rem` (mobile) · `--dock-h 3.25rem` (the
  mobile assistant bar) · `--measure 42rem` (prose) · `--canvas-max 64rem`.
- `--focus-ring`: `2px solid var(--signal)`, drawn as an outline with a 2px offset through
  `:focus-visible` only, so mouse clicks stay quiet and keyboard focus is unmissable on any surface
  in either theme.

## 2. The two shells (D128)

Every page is in one of two frames, and both are the ones every Ever product has.

| | The website | The app |
|---|---|---|
| Who sees it | everybody, on every page | a signed-in person, on the market and the dashboard (`isAppRoute` in [`nav.ts`](../../apps/web/src/shell/nav.ts)) |
| Parts | header, page row, page, footer | sidebar, Ever SI, top bar, page |
| Components | `site-header.tsx`, `site-footer.tsx`, `search-box.tsx` | `app-side.tsx`, `ever-si.tsx`, `app-bar.tsx`, `search-box.tsx` |
| Styles | `app.css` | `app-shell.css`, sent with a signed-in page only |
| Script | `shell.js`, `search-boot.js`, `switcher.js` | the same, and `app-shell.js` |

`isAppRoute` says which pages belong to the app; the session decides the rest. The session is read
behind `<Suspense>`, and an async read outside one does not hold the server's first byte, so no
attribute on `.shell` can say which frame it is. The stylesheets ask what is in the document instead:
`.shell:has(> .app-side)`.

**A signed-out page carries none of the app** (D105 §7): no markup, no script, no styles. Three
checks hold it, with one definition of "the app's selector"
([`apps/web/app-shell-selectors.mjs`](../../apps/web/app-shell-selectors.mjs)): the build
(`tools/check-css-inline.mjs`), the served HTML (`e2e/shell.spec.ts`) and the parsed styles
(`e2e/flow-dead-ends.spec.ts`). A page may say how *it* looks in the app, only in the form
`.shell:has(> .app-side) .its-own-class`.

### The website

- **Header.** A sticky bar, `--head-h` (4rem) high: the figure (the app launcher's button), the
  product's name, the menus, then search, the theme, Sign in and Get Started. A menu is a
  link with a panel under it that opens on hover and on focus; none has a handler.
- **The page row.** Under the header, where a page has either: the section's pages as tabs (`tabsOf`)
  and a long read's sections in an "On this page" list (`tocOf`, `toc.js`). A page that opens with the
  prompt has no row (`hasPrompt`): it asks one question, and the menus hold the rest.
- **The page.** Centred, `--canvas-max` wide at most. There is no column at either side.
- **The home page and the board.** `/` is the home page: the prompt, then today's board under it.
  `/today` is the same board as a page of its own, and so is `/` with a board's keys in its address
  (`BOARD_KEYS`: market, span, order, page, filter). Buy, Today and every "today's board" link go to
  `/today`, which names `/` as its canonical.
- **The prompt** (`src/ask/ask-box.tsx`) opens `/` and `/sell`. It calls nothing: `ask.js` keeps the
  words in `localStorage` (`ever-now-ask`), the visitor signs in, and Ever SI opens with the question
  and removes the key. The text area has no `name`, so without a script the form is a link to the
  sign-in page and the words are not put in an address (D107).
- **Footer.** Columns, the row of Ever's products, the brand row, the legal line.
- **Below 64rem** the menus are one sheet under the bar, which holds everything the bar does. A narrow
  bar keeps the brand and drops the rest (§10).

### The app

- **The sidebar** (`--side-w`, 15rem). From the top: the figure and the product's name, search
  (Ctrl K), create, the navigation in groups (`appNav`), and the person at the bottom with their menu:
  preferences, the theme, sign out. It collapses to icons.
- **Ever SI** sits between the sidebar and the page. It is open from 85rem, where a board beside it
  still has its wide grid, until the person says otherwise. Its edge is a `separator`: drag it, or use the arrow keys, between 320 and 640 px. It can
  be closed, which leaves a button on the edge, and given the whole page.
- **The top bar** names the page and, when a person has chosen it, holds the app launcher.
- **Where the launcher sits** is a preference (`/dashboard/preferences`): the sidebar, the top
  bar, or a column of its own at the left edge.
- **Below 64rem** the sidebar is a drawer and Ever SI a full-screen sheet. Neither covers the page
  until it is asked for.

What a person chose is kept in this browser: `ever-frame` (which parts are open, where the launcher
sits), `ever-si-w`, `ever-theme`. The pre-paint script reads them, so nothing moves after the first
paint. The conversation is in `sessionStorage` (`ever-si-log`): it lives in one tab, belongs
to the person who had it, and ends with a sign-out. `/cookies` lists every key.

**Between the two shells a page is loaded.** The router never swaps one in for the other, and never
swaps in a page that plain scripts work: a `<script>` it creates does not run, so the sidebar, Ever
SI or the home page's prompt would be drawn and dead. The rule is `loadsAfresh`
([`src/shell/doors.ts`](../../apps/web/src/shell/doors.ts)); inside the dashboard, and between the
website's few hydrated pages, the router works as usual.

**What Ever SI answers.** `POST /api/si` ([`src/routes/api/si.ts`](../../apps/web/src/routes/api/si.ts))
answers from this site's own search and pages ([`src/si/answer.ts`](../../apps/web/src/si/answer.ts)):
the people and tags that match, or the page that answers. It calls no model until D104 §4 is approved.
It takes a POST from this site's own pages by a signed-in person, and logs nothing a person asked.

### What did not change

Routes, form actions, the live patcher's markers and `data-*` hooks, and the runtime-free split: the
public pages still ship no framework runtime. Every control of both shells is a plain script over
server-rendered markup.

## 3. The component inventory

One stylesheet, one vocabulary. Each component is a class **and** a selector list that also
matches the markup the checkout owns, so their controls pick up the same look without their
markup changing:

| Component | Classes (new) | Also styled through (existing, untouched markup) |
|---|---|---|
| Button, primary | `.btn.btn-primary` | `.bid-submit`, `.claim-form button`, `.dash-form button`, `.dash-inline-form button`, `.tag-filter button` (quiet) |
| Button, quiet | `.btn.btn-quiet` | the sign-out button, `.dash-withdraw` (dashed, disabled) |
| Input / select / textarea | `.input`, `.select` | `.bid-amount`, `.claim-form input/select`, `.tag-filter input`, `.dash-form *`, `#login-email` |
| Field label | `.label` | `.bid-amount-label`, `.claim-form label`, `.dash-form label` |
| Kicker (small caps line) | `.kicker` | `.slot-label`, `.dash-table th` |
| Badge (kind) | `.badge`, `.badge-agent` | `.profile-kind`, `.parallel` |
| Chip (a linked pill) | `.chip` | `.market`, `.meta-ctas a`, `.tag-chip`, `.dash-tier-now` |
| Card | `.card` | `.profile-card`, `.claim-widget`, `.tag-mint`, `.stat-tile`, `.counter` |
| Panel (a titled card) | `.panel` | `.dash-panel`, `.dash-attention` (strong border), `.dash-gate` |
| Ranking table | `.board-cols` + `.board-row` (+ `.tag-cols` + `.tag-row` on `/tags`) | the row grid is unchanged; the header row is new. **Below a 41rem CANVAS the row is TWO lines** (`@container`, not `@media` — §3b) — rank in its own gutter, the name alone on line one, D48's three signals on line two under the labels that name them — because six columns inside a 481px canvas left the seller track 0px and scrolled the page sideways, and inside a 736px one left the name 78px. The height stays fixed on both layouts (3rem desktop, 3.75rem phone): a live patch changes a figure and moves nothing |
| Facts (dt/dd) | `.facts` | `.market-facts`, `.dash-facts` |
| Notice, floating | — | `.order-notice`, `.refresh-notice` (signal-coloured, `--shadow-2`), and `.board-live > .stale-note`, which floats over the board's header row rather than pushing every row down. The selector names the POSITIONED WRAPPER: the patcher inserts the note as the list's previous sibling, so the earlier `.board-list .stale-note` was a descendant rule that could never match and the note landed in flow |
| Note, labelled | `.note-warn`, `.note-danger` | `.stale-note`, `.draft-banner` (the rule only — D101 lifted the banner markup, so nothing matches it until the rule is removed), `.dash-error` |
| Live marker | `.live` (a signal dot + "Live") | on live boards only |
| Empty state | `.empty` | `.board-empty`, `.tags-empty` |
| Avatar | `.avatar` | new (the sidebar, the profile card) |

## 3b. The board row answers to the CANVAS, not the viewport

The shell's two side columns are 14rem + 20rem = **544px of fixed chrome**, so the canvas a page
renders into is not the viewport minus padding. The browser reports the shell grid as
`224px 320px <canvas>`; below 64em the shell collapses to one column and the page gets the whole
viewport. Measured:

| Viewport | Canvas | Would `@media (max-width: 40em)` fire? |
|---|---|---|
| 390px | **390px** | yes |
| 640px | **640px** | yes, at the edge |
| 1025px | **481px** | **no** |

**That is the inversion, and it is between the query and the canvas rather than between two
viewports.** A viewport rule switches on the viewport while the layout depends on the canvas, so it
gives the two-line phone layout to a 640px canvas and leaves the desktop six-column grid in force in
a 481px one — 159px narrower. A viewport media query cannot see that, by construction.

Measured with the container query reverted to a viewport query, on the agent tag board (the tightest
cell in the product — six columns, and the badge shares the seller's cell):

| Viewport | Canvas | Seller track | Name's box | Document width |
|---|---|---|---|---|
| 1025px | 481px | **0px** | 0px — every name cut | **1072px in a 1025px viewport: sideways scroll** |
| 1100px | 556px | **0px** | 0px — every name cut | 1100px |
| 1280px | 736px | 172px | **78px** — a 15-character name needs 109px | 1280px |

Three rules, each measured:

1. **`.canvas` is a query container** (`container-type: inline-size; container-name: canvas`), and
   the board's two-line row layout is `@container canvas (max-width: 41rem)`, not a viewport
   query. 41rem is the width below which the six-column tag board can no
   longer seat a 15-character handle beside its mark and its badge — derived, not chosen.
2. **The numeric columns are sized to their content.** In every one of them the widest thing is
   its own HEADER — "Paid today" 77px, "Time sold" 70px, "Earned" 52px, "quarter hour" 76px in the
   block column — while the figures run 36–68px. The templates are
   `2.5rem 1fr 5.25rem 4.75rem 5.25rem` / `2.5rem 1fr 5rem 5.25rem 4.75rem 5.25rem` (not
   `6.5rem`-wide figure columns), which moves the surplus into the name: at 1280px the tag board's
   seller cell is **240px** (172px with the wider columns), the home board's **332px** (288px).
   Inside that cell the NAME's own box is **146px** on the agent board (78px), the mark and the
   badge taking the rest.
3. **Every row carries an identity mark** (`.row-mark`): the first letter of the handle on a disc,
   from the same `initialOf` the profile card's avatar uses, `aria-hidden` because the name beside
   it is the accessible text. 1.5rem inside the 3rem row, so **the row height does not move** — the
   layout-shift budget is zero, and an identity mark that changed the row height would have bought
   decoration with the one property the board may not spend. The leader's mark takes `--signal`, and the
   leader's row carries an inset (not bordering) signal edge.

**With all three, same measurement:** no name on the seeded corpus truncated at 390 / 1025 / 1100 /
1280 / 1440 / 1920, no sideways scroll at any of them (1025px: document 1025px), row heights
still a single value (48px desktop, 60px in the two-line layout), axe 0 violations on 28 renders
(7 pages × 2 viewports × 2 themes).

**What this is NOT is a guarantee that every 15-character handle fits**, and the test says so
rather than implying otherwise. At 1280 the name's box is 146px; a 15-character handle measures
109px in a realistic shape (`alex-rivera-dev`) but 187px as `wwwwwwwwwwwwwww` and 213px as
`mmmmmmmmmmmmmmm`, and those two still ellipsise. The property held is a capacity with a stated
margin, not a promise about a length.

Held by `apps/web/e2e/board-row.spec.ts`, which asserts three things rather than one:

- the **seller track** at 1280 (`>= 240px`) — font-independent, and the thing the column sizing
  buys, so it is the assertion that survives the next rebalance;
- a **control per band**, because the two bands give the name very different boxes: 14 `m` glyphs
  clip the 146px box at 1280, and the narrow band needs 22 of them to overflow its 291px one.
  Without a control in the band being measured, "nothing was truncated" is also what an empty
  board says — and reverting the CSS drives both tests red with the real numbers (a 172px seller
  track, and the document at 1072px in a 1025px viewport);
- the **capacity**, by measuring `alex-rivera-dev` with `measureText` in the font the board
  actually resolved and requiring 16px of slack against the box a long name is given. That name is
  never registered as a seller — the rows carry generated handles drawn from narrow glyphs, so no
  draw can be the flake, and they stay unique because a handle is an account with a login budget.

### Two more rules

- **The market heading defers to the identity card.** With a card above it, the largest text
  on a seller's page was the raw handle at `--text-3xl`, repeating in slug form an identity the
  card had just given properly. `.profile-block + .market-panel .market-handle` demotes it to a
  mono kicker; it is still the page's `<h1>`, and a seller with NO card keeps the large handle,
  because then it is the only identity the page has. (Measured: 46.4px → 14px with a card, card
  name 22px; unchanged without one.)
- **The market route's two 404 branches read as pages.** They render inside
  `main.market-page`, which carries none of `.page-prose`'s rhythm, so the heading sat against the
  canvas edge and the two paragraphs ran together. `.market-404` gives them the spacing `/404` and
  `/500` already had, plus the kicker those pages use ("Error 404" / "Handle available").
  Deliberately not `.page-prose` itself — that class carries the page's own padding and max-width,
  and nesting it would put a second page inside this one.

## 4. The scripts of the frame, and their budgets

| Script | Where | Budget (gzipped) | What it does |
|---|---|---|---|
| **pre-paint**, inline in `<head>`, from `prePaintScript()` in [`theme.ts`](../../apps/web/src/shell/theme.ts) | every page | **≤ 512 B raw** (unit-tested) | Before the first paint: the theme, the frame's state and Ever SI's width, from `localStorage` onto `<html>`. Inline because an external file cannot beat the paint. |
| **`shell.js`** | every page | 1,024 B | The theme, the menus, the drawer and its focus. |
| **`search-boot.js`**, then `search.js` on first use | every page | 640 B, 3,072 B | Opens the field over the page; the palette loads on the first sign of interest. |
| **`ask.js`** | `/` and `/sell` | 640 B | The prompt: the examples, the press, the words kept through the sign-in. |
| **`app-shell.js`** | signed-in pages of the app | 3,072 B | The sidebar, Ever SI's panel and conversation. |
| **`switcher.js`** and `switcher.css` | every page, at the first sign of a person (a pointer, a wheel, a key), never on arrival; at once where the rail is the chosen place | 21,504 B, 4,608 B | Ever's app launcher, bundled from `@ever-co/ui` by [`build-switcher.mjs`](../../apps/web/tools/build-switcher.mjs) and served from this site. |

None of them is the framework runtime; `tools/check-runtime-free.mjs` and the docs/home e2e match only
`entry-client|_build/assets/(client|web)` and stay green. Both budgets are enforced, not
reported: `theme.test.ts` fails over 512 B, and `build-live.mjs` and `build-switcher.mjs` fail the
build over theirs.

The inline script's **text is a CSP dependency**: on the payment routes `serve.mjs` sets a
`script-src` with a per-request nonce (`apps/web/src/csp.ts`), and the pre-paint script carries that
nonce; without it the strict policy would block the script and a dark page would flash white
([checkout-and-webhooks.md](checkout-and-webhooks.md) §10.4).

### The stylesheet's own budget, and how it is held

`serve.mjs` inlines a compiled stylesheet into every HTML response only while it is at most
`CSS_INLINE_MAX_BYTES` (34 KB, in [`apps/web/css-inline.mjs`](../../apps/web/css-inline.mjs)); over
that, silently, every page pays a render-blocking round trip again. Four things hold that line:

1. **SolidStart's dev toolbar CSS is kept out of the production stylesheet.** Its `[data-start-*]`
   rules (~17 KB) are module side-effect imports behind an `import.meta.env.DEV` branch that
   tree-shaking cannot remove. A build-only Vite plugin in
   [`apps/web/vite.config.ts`](../../apps/web/vite.config.ts) returns an empty stylesheet for those
   module ids, and `devOverlay: false` keeps the toolbar's script out too.
2. **Page-only rules live in route-level stylesheets**, imported by the routes that render their
   classes, so every crawler and first-time visitor does not pay for them on the board:
   [`routes/dashboard/dashboard.css`](../../apps/web/src/routes/dashboard/dashboard.css),
   [`checkout/checkout.css`](../../apps/web/src/checkout/checkout.css) (imported by `[handle].tsx`,
   `claim.tsx`, `activate.tsx` and `pay/return.tsx`), [`routes/tags.css`](../../apps/web/src/routes/tags.css),
   [`routes/profile.css`](../../apps/web/src/routes/profile.css) (the seller market page),
   [`routes/tag/tag.css`](../../apps/web/src/routes/tag/tag.css) (everything scoped to `.board-tag`
   and its `.row-*` block, including its share of the narrow-canvas container query),
   [`routes/figures.css`](../../apps/web/src/routes/figures.css) (the figure tile — `/stats`,
   `/about` and the dashboard summary render it) and
   [`routes/index.css`](../../apps/web/src/routes/index.css) (the front page's per-market board
   section), among others. SolidStart emits each as the route's own asset and `serve.mjs` inlines it
   the same way, so no page has a render-blocking request. `.claim-form`, `.claim-form input` and
   `.field` stay in the entry sheet: `/sell` and the dashboard render them too.

   Two cascade facts make the split safe, and both are argued in the files rather than assumed: a
   route sheet is linked **after** `app.css`, so a moved rule still wins the ties it always won; and
   `.board-counters .counter-value` (0,2,0) still out-specifies `.counter-value` (0,1,0) when the two
   live in different sheets.
3. **A size gate.** [`tools/check-css-inline.mjs`](../../tools/check-css-inline.mjs) applies the
   server's own rule — imported from `css-inline.mjs`, not a second copy of the number — to the
   BUILT assets, and fails the push when any of them is over. A missing build is a failure, not a
   quiet skip (`--if-built` for callers that legitimately run before a build, which is how preflight
   calls it). `serve.mjs` says `CSS NOT INLINED: …` out loud instead of returning a silent `null`.
   `SOURCES` in the checker names **every** hand-written sheet, and `unclosedBlocks()` runs beside
   the byte count: an unterminated `/*` or `{` swallows every rule after it and makes its own file
   look *smaller*, so a size budget alone rewards you for losing rules.
4. **An OUTCOME gate, because a size gate cannot see the rewrite.** The size gate proves the
   *precondition* — the sheet on disk is small enough to inline. Between that and a fast first paint
   sits one rewrite in `serve.mjs`. A regex that demands `href` **before** `rel`, double quotes and
   one exact asset directory matches only today's Vite output; emit `<link rel="stylesheet"
   href="…">` and it matches nothing, every page returns to a render-blocking request, and the size
   gate stays green. So the matcher is a named, tested function (`inlineStylesheets` in
   `css-inline.mjs`) that ignores attribute order, quoting and asset path, preserves `media`, and
   leaves cross-origin sheets alone; [`apps/web/ssr-check.mjs`](../../apps/web/ssr-check.mjs)
   asserts the **outcome** on real served bytes (critical CSS present as a `<style>`, *and* zero
   render-blocking stylesheet links); and `serve.mjs` logs `RENDER-BLOCKING STYLESHEET SURVIVED: …`
   once per asset when a link it meant to inline is still there.

Headroom bought by a split is headroom the next feature spends, which is why the gate exists and why
the target for a split is a margin rather than a pass. `node tools/check-css-inline.mjs` prints the
current figure for every sheet.

## 5. Per page

| Page | What it carries |
|---|---|
| `/`, `/today` | Editorial masthead: kicker ("Ever Now · {day} UTC · Live"), h1 **"Buy anyone’s next hour."**, standfirst carrying the D48 disclosure at body size. The two market switches become one chip row each. Each board gets a **column header row** (`#`, Seller, Paid today, Time sold, Earned) so the three signals are labelled on screen, not only in `title` attributes; rank in mono; the paid figure in ink. Counters read as a stat strip; the feed keeps its pinned-height scroller and reads as a ticker (mono time on the right). The claim widget is wrapped as a card — its form fields and `data-*` hooks are untouched (the checkout owns them). |
| `/tag/{slug}` | Same board treatment plus the kind badge and block column; the unclaimed state is a card with the $5 entry price as a figure, not a sentence. |
| `/@{handle}` | The profile card gains an avatar — the seller's uploaded picture when there is one, the derived letter otherwise — the kind badge, and links as chips with the verified tick in `--ok`; the market block is **wrapped only** (`.market-panel`), its markup and `data-*` hooks untouched (the checkout owns them). The mode line reads as a kicker; the slot commitment keeps its strong border. |
| `/tags` | The filter is a search bar; rows are a ranking table with a header; the A–Z grid stays chips (target size ≥ 24px). |
| `/daily`, `/daily/{date}` | The spine is a dated list in mono; frozen days carry a "Closed at 00:00 UTC" kicker and no live marker. |
| `/about`, `/docs/*`, `/tos`, `/privacy` | One `.page-prose` measure (42rem), paragraphs at `--leading-loose`; the closing CTAs are chips. |
| `/stats` | Figures at `--text-2xl`, labels as kickers, methodology line at body size. |
| `/dashboard` | Panels on `--surface` with hairlines; the attention strip keeps its strong border; the claim form is **wrapped only**. The profile panel carries the picture control — the uploaded image in the same `.avatar` disc as the letter it replaces (`object-fit: cover`, so a portrait cropped to a circle is what everyone expects an avatar to be), with the verify list beneath the card form. |
| `/dashboard/settings` | The governed matrix. Each control is a `.dash-fieldset` — a bordered group whose `<legend>` is the field name and whose first two lines are what it decides and when a change lands. The ladder is a list of bordered rungs; an unreachable one is **dimmed on `--surface-2`, never hidden**, with its reason in the `--warn-fg`/`--warn-bg` pair. A locked group renders the same warn pair (a lock is a temporary state with a cause, not an error the seller made) and disables the whole `fieldset`. |
| `/login/*` | A single centred card with the field, the button and the copy. |
| 404 / 500 | Both use `.page-prose`; the way out is a chip row. |
| Empty states | Rewritten as sentences a person would say ("No one has claimed this board yet — the first claim costs $5 and puts a name here."). |

## 6. Accessibility

- **Landmarks**: on the website `banner` → `navigation "Sections"` ("Site" in the phone's menu) →
  `main` → `contentinfo`; in the app `navigation "Site"` in the sidebar → `complementary "Ever SI"` (signed-in people only, D105) →
  `main`.
- **Skip link** first in DOM, visible on focus, targets `#main`.
- **Focus** is drawn with `--focus` through `:focus-visible` on every interactive element,
  including the resize separator and the drawer controls.
- **State is announced, not only shown**: `aria-current="page"` on the nav, `aria-pressed` on the
  theme toggle, `aria-expanded`/`aria-controls` on the drawer, the sidebar and Ever SI, `role="log"`
  on the conversation, `aria-valuenow/min/max` on the separator.
- **Hidden means hidden**: the closed drawer is `visibility: hidden`, so no off-screen tab stops.
- **Contrast** ≥ 4.5:1 for all text in both themes (see §1); links in prose are distinguished by
  an underline, not colour alone.
- **Motion**: the live dot's pulse and the drawer/sheet transitions are disabled under
  `prefers-reduced-motion`.
- **Target size** ≥ 24×24 CSS px on every control (WCAG 2.2 2.5.8), including chips.
- **Gate**: `e2e/a11y.spec.ts` runs axe (`wcag2a/aa`, `wcag21a/aa`) on every page class and must
  stay at zero violations; `tools/measure.mjs` requires Lighthouse accessibility = 100.

## 7. Tests and measurement — the exact commands

All from the worktree root unless noted. The web e2e boots its own stack (API 8890 / web 8891)
and needs the Rust binaries and a **fresh** database.

```bash
# once: binaries (~6 GB target) and a fresh e2e database
cargo build -p ever-now-api -p ever-now-worker -p ever-now-admin
docker exec ever-now-dev-pg psql -U ever_now -d ever_now -c "CREATE DATABASE ever_now_e2e_ui"

# unit: theme/nav helpers, the pre-paint script's size, and the live-script budgets
cd apps/web && pnpm test            # builds live.js/counters.js/shell.js/market.js/claim-quote.js, then vitest

# lint + types (the pre-push hook runs the same via tools/preflight.sh)
pnpm exec biome check .
pnpm --filter @ever-now/web typecheck

# e2e: the whole suite, or only the shell + a11y specs
cd apps/web && DATABASE_URL=postgres://ever_now:ever_now@localhost:55440/ever_now_e2e_ui \
  E2E_DATABASE_URL=postgres://ever_now:ever_now@localhost:55440/ever_now_e2e_ui pnpm exec playwright test
cd apps/web && ... pnpm exec playwright test e2e/shell.spec.ts e2e/a11y.spec.ts

# runtime-free, against a running production build
node apps/web/tools/check-runtime-free.mjs http://127.0.0.1:3000

# Lighthouse, every page class, mobile + desktop, against the 100k corpus
node tools/measure.mjs                   # seeds, boots on 8080/3000, measures, writes docs/measurements/latest.json
node tools/measure.mjs --attach          # against an already-running stack on 8990/8991
```

`e2e/shell.spec.ts` proves both frames: signed out, every page class has the header, the footer and no
side column, and ships none of the app's markup, script or styles, with a mirror that injects the panel
into a signed-out route and must go red; signed in, the sidebar, Ever SI and the page, what closes,
opens, resizes and is kept, the launcher in each of its places, and the phone's drawer and sheet.

## 8. Measured

`docs/measurements/latest.json` holds the current numbers. The ones that matter here are: the
pre-paint script's raw bytes, `shell.js` gzipped, `app.css` minified (must stay under the inline
ceiling in `css-inline.mjs`), and the Lighthouse matrix — performance / accessibility / LCP /
TBT / CLS for every page on both form factors, plus the **LCP element**, which must be canvas
content and never the assistant (D65).

## 9. The shared Ever style (Feature 025)

The market wears the shared Ever style — colours, type, header — while keeping the sidebar, because a
board site needs one. The spec is
[`specs/025-market-site-parity/spec.md`](../../specs/025-market-site-parity/spec.md); this section is the
design record.

### Tokens

The dark set is the reference; the light set is derived from the same accents on white and checked with the same luminance script (text ≥ 4.5:1, UI ≥ 3:1).

| Token | Dark | Light (derived) | Used for |
|---|---|---|---|
| `--bg` | `#0a0a0b` | `#ffffff` | the page |
| `--surface` / `--surface-2` | `#101012` / `#17171b` | `#f6f6f8` / `#eeeef2` | cards, the assistant column, dropdowns |
| `--fg` | `#ededee` | `#0a0a0b` | text |
| `--muted` / `--faint` | `#8b8b95` / `#6f6f7a` | `#5b5b66` / `#8b8b95` | secondary text / placeholders and dividers (`--muted` is 5.9:1 on the dark ground, 6.7:1 on white; `--faint` is 4.0:1 dark, 3.4:1 light — never body copy; the © line reads in `--muted`) |
| `--line` | `#222228` | `#e6e6ea` | hairlines (1.25:1 dark, 1.24:1 light — decoration, never a control's only edge) |
| `--line-strong` | `#6a6a76` | `#8a8a96` | **input, select, textarea and table/column borders only** — 3.71:1 dark, 3.41:1 light on the page; 3.56:1 / 3.16:1 on `--surface` (WCAG 1.4.11) |
| `--line-control` | `#222228` (`--border`) | `#8a8a96` | the rest border of a **labelled** control: `.btn` and its family, `.badge`, `.bar-btn`. Dark is the hairline (1.25:1); light keeps a `--line-strong`-strength value (3.41:1 / 3.16:1) so no light-mode control weakens |
| `--line-hover` | `#3a3a44` | `#c2c2ce` | the hover for controls resting on `--line`: `.getstarted`, chips, `.row-links`, `.profile-links`, `.tag-claim`. **Ratio-matched**: 1.76:1 dark on `#0a0a0b`, 1.76:1 light on `#fff` |
| `--line-control-hover` | `#3a3a44` | `#71717d` | the hover for controls resting on `--line-control`. **Step-matched**: dark is 1.25 → 1.76; light walks the same ×1.41, 3.41:1 → 4.82:1, because its rest state is deliberately heavier |
| `--faint-glyph` | `#565660` | `#8b8b95` | the two `aria-hidden` single-glyph separators — the crumb's "/" and the footer's "·". A decorative glyph carries no contrast obligation; `--faint` itself stays at `#6f6f7a` because *placeholder text* does (2.62:1 on `--surface` failed) |
| `--popover` | `#0c0c0f` | `#f6f6f8` | menus that float over the page, on a ground one shade **below** the card |
| `--link` | = `--brand-hl` `#818cf8` | = `--brand-hl` `#4f46e5` | prose links inside the legal document (6.63:1 dark, 6.29:1 light), and nowhere else |
| `--accent` / `--accent-ink` | `#ededee` / `#0a0a0a` | `#0a0a0b` / `#ffffff` | the primary action fill and its ink |
| `--brand` / `--brand-hl` / `--brand-util` | `#a78bfa` / `#818cf8` / `#7fb5e6` | `#7c3aed` / `#4f46e5` / `#2563eb` | violet, indigo and blue; the manifesto's gradient text |
| `--brand-grad` | `linear-gradient(100deg, #818cf8, #a78bfa 45%, #22d3ee)` | same | gradient text only |
| `--signal` / `--signal-ink` | `#a78bfa` / `#0a0a0b` | `#7c3aed` / `#fff` | what is live, current or focused |
| `--ok` · `--warn-*` · `--danger-*` | `#34d399`; `#facc15` on `rgb(234 179 8 / .07)` | see `app.css` | verified, warning and refusal |

**Shadows.** `--shadow-1` is `0 0 #0000` in dark, not a `0 0 0 1px` ring: every
consumer (`.card`, `.profile-card`, `.claim-widget`, `.tag-mint`, `.stat-tile`, `.counter-strip .counter`,
`.dash-panel`, `.login-card`) already draws `border: 1px solid var(--line)`, so a ring would be a
*second* hairline outside the first and cards would show a 2px edge. `--shadow-pop` (`0 24px 60px -12px rgb(0 0 0 / .7)` in dark, `--shadow-2` in light)
is the menu shadow and carries no ring; `.navitem .dropdown` and the phone
`.who-menu` use it with `--popover`. `--shadow-2` keeps its ring and its consumers — the order and
refresh notices, the phone drawer, the docked assistant — which need
lifting off the board.

**Dark is the ground state.** The stylesheet consults no OS query: `:root` is dark, and only the pin
(`data-theme="light"`) is light. `shell.js`'s `dark()` is `data-theme !== "light"`, `resolveTheme`
returns dark for anything unstored, and `shell.spec.ts` asserts the no-script page is
`rgb(10, 10, 11)` under an OS that prefers light. Spec 025 makes dark the default for this app; the
toggle keeps light one click away.

### Type

Geist Sans and Geist Mono are self-hosted as latin-subset
variable files in `public/fonts/` — **29,400 B and 23,128 B** — with `font-display: swap` and
metric-matched fallbacks (`size-adjust`, ascent/descent/line-gap overrides) so the swap moves no
line. Geist Sans is preloaded in `entry-server.tsx`; the mono face is not (numerals and the crumb,
swapped in place). The wordmark is an inline SVG and needs neither. `--font-serif` still exists as a
token and every consumer keeps naming it; its value is literally `var(--font-sans)`. A second
spelling **without** `"Geist Sans Fallback"` would paint `h1/h2/h3`, `.avatar`, `.row-mark` and every
`.stat-value`/`.counter-value` in their first frame at unadjusted system-ui metrics — measured at
32px/600: Geist 602.92 px, the fallback face 581.34 px (−3.6%), system-ui 576.98 px (−4.3%) — while
the body paints at the fallback's. FR-004 requires the swap
not to be a layout shift.

### The labelled-control border

An outlined control that carries its own label (`.getstarted`, `.nav-icon`, a button, a badge, a chip)
rests on the hairline (1.25:1) and hovers *one shade lighter* (`#3a3a44` 1.76:1; the icon's `#34343d`
1.61:1), never to mid-grey and never to ink (**spec 025 FR-010**).

**`--line-strong` is for the other case.** It draws every control where the boundary really is the only identifier — the
`.input`/`.select`/`.bid-amount`/`.claim-form`/`.tag-filter`/`.dash-form` field family,
`.board-cols`, `.tag-cols`, `.dash-table th`, the daily and tags rules, and `--shadow-2` — because
there WCAG 1.4.11 genuinely applies.

**The light theme cannot take the dark literals.** `#222228` on white is a 1.24:1 line nobody can
see on a button. So the light side is derived two ways, and which one applies depends on whether
there is a rest state to match:

- **Ratio-matched**, where the rest state is the same in both themes: `--line-hover` `#c2c2ce` is
  1.76:1 on `#fff`, exactly what `#3a3a44` is on `#0a0a0b`; the `.nav-icon:hover` literal
  `#cbcbd4` is 1.61:1, exactly `#34343d`.
- **Step-matched**, where the rest state deliberately differs: light `--line-control` stays at
  3.41:1 for legibility, so its hover walks the *relative* step (1.25 → 1.76, ×1.41) to 4.82:1
  rather than an absolute 1.76:1, which would make hover *weaker* than rest.

Every ratio in the table above was computed with the WCAG luminance formula against `#ffffff` and
`--surface`, not estimated, and every one is asserted in the browser by
`apps/web/e2e/design-parity.spec.ts` — in **both** themes, with `.tag-filter input` and the legal
pages' `.chip` links as the two controls that prove the change was scoped rather than global.

### `.btn-cta`, the marketing scale

The market's `.btn` is a 36px form control: right on a bid sheet, undersized as the one thing a
manifesto asks a reader to do. `.btn-cta` in `src/routes/marketing.css` is 50px high with a 15px label, a
10px radius and a 1px lift, as a **modifier added beside** `.btn` — never a redefinition —
worn by `/manifesto`'s closing row and `/start`'s two door cards. It lives in a route sheet, not
`app.css`, because only those routes render it and the entry sheet is inlined into every response
under the inline ceiling. `.btn-cta.btn-quiet` restyles the quiet button *at CTA scale only*, with a hairline and a
faint fill: the borderless tertiary control has no edge at all beside the primary, so without it the pair
reads as one button and a label.

### The header, the sidebar and the footer

The frames of §2 (D128) hold all three. One rule from Feature 025 applies to each: **a label
leads where it says**: a menu row, a tab and a sidebar row that name the same view point at the same
address, and `nav.test.ts` holds them to one table.

"Start a new tag" (the `tag-mint` block) is the seller's: it renders on `/sell` and `/sell/tags` and
never on `/tags`. On `/sell/tags` it leads, above the ranking and the A–Z grid, and `<main>` there
carries `seller-tags` beside `tags-page`, which is what scopes the seller's five-column row grid and
its own route sheet (`routes/sell/tags.css`).

### New pages, and the namespace

`/sell`, `/sell/tags`, `/pricing`, `/manifesto`, `/start`, `/cookies`, `/dpa`, `/subprocessors`,
`/security`. Their names — plus `buy`, `legal`, `terms`, `market`, `labs` — are reserved in all four
copies of the root-namespace table. All of them are runtime-free — `/start` included: its sign-in form is
a real POST with a real 303 back.

### Budgets

| What | Budget | Held by |
|---|---|---|
| `app.css` compiled (`entry-client-*.css`), inlined by `serve.mjs` only under the ceiling | `CSS_INLINE_MAX_BYTES` (34 KB) | `tools/check-css-inline.mjs` |
| `shell.js` gzipped | ≤ 1,024 B | `build-live.mjs` |
| the pre-paint script (`prePaintScript()`) | ≤ 512 B | `theme.test.ts` |
| `GeistSans-latin.woff2` (preloaded) / `GeistMono-latin.woff2` | — | 29,400 B / 23,128 B |

Every route sheet is inlined the same way as the entry one, so a page pays no stylesheet round trip;
it just does not pay for rules it does not use. The Lighthouse matrix comes from `tools/measure.mjs`,
and the e2e evidence is in
[`specs/025-market-site-parity/quickstart.md`](../../specs/025-market-site-parity/quickstart.md).

## 10. The Ever lockup

The Ever Now logo is the same lockup as every other Ever product's logo. The facts of that logo are
in [`docs/brand/ever-logo-lockup.md`](../brand/ever-logo-lockup.md); this section records how the shell draws it.

- **Header.** The turning figure in a 32px box, 8px, then "ever®" and the word "now" in one drawing,
  on the bar's middle line. The figure is the app launcher's button and, without a script, a link to
  Ever's home (`/home`); the wordmark leads to this site's home (`/`). The app's sidebar draws the
  same lockup.
- **A narrow bar keeps the brand and drops the rest.** Below 30em the wordmark is cropped after the
  registered ring ("ever®"), and the theme toggle leaves the bar: it is in the menu too, in words.
  Below 23.5em Get Started goes. The figure and "ever®" are on every width.
- **Footer.** The brand row is the Ever brand, never the product's word: the turning figure, 8px,
  "ever®" alone in ever.co's own drawing at 18px, one link to Ever's home. The brand line under it
  reads "Born in Ever Labs." (words, not a link: no page here names another ever.co host).
- **Poster.** `/poster/{handle}` shows the still lockup above "The open market for time".
- **Motion.** The figure turns once in 9s (`.ever-turn`), in the header and the footer; the
  sheet's reduced-motion rule stops it. Nothing else in the shell loops.
- **No clock.** There is no `BrandMark` and no `.brand-name`, `.brand-mark`, `.brand-wordmark` or
  `.wm-crumb*` rule. `--faint-glyph` colours the footer's "·" alone.

Held by `apps/web/src/shell/ever-logo.test.ts` (the drawings' numbers) and
`apps/web/e2e/shell.spec.ts` (the boxes as drawn, the two links, the turn and its stillness under
reduced motion).

## Sources

- [`apps/web/src/app.tsx`](../../apps/web/src/app.tsx), [`apps/web/src/app.css`](../../apps/web/src/app.css),
  [`apps/web/src/shell/theme.ts`](../../apps/web/src/shell/theme.ts), [`apps/web/src/shell/nav.ts`](../../apps/web/src/shell/nav.ts),
  [`apps/web/src/live/shell.js`](../../apps/web/src/live/shell.js), [`apps/web/tools/build-live.mjs`](../../apps/web/tools/build-live.mjs),
  [`apps/web/e2e/shell.spec.ts`](../../apps/web/e2e/shell.spec.ts), [`apps/web/e2e/a11y.spec.ts`](../../apps/web/e2e/a11y.spec.ts)
- [frontend.md](frontend.md) (runtime-free routes, the patcher), [realtime.md](realtime.md)
- [`docs/product/pages-and-ia.md`](../product/pages-and-ia.md) — the page
  inventory, D64/D65 as applied to pages, the mobile docked bar (D74 2.17)
