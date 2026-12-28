# Feature 025: The market site's look, header and public pages

**Status**: Built. Every requirement carries a label (below). The gates of Feature 012 are untouched: the
legal pages ship `noindex`, exactly as `/tos` and `/privacy` do.

**Primary owner**: The now.ever.co shell, its public pages and its legal surfaces.

## Requirements in short

a) now.ever.co uses the shared Ever style: a dark ground, Geist type, a violet-to-cyan accent.

b) now.ever.co has a header and keeps its sidebar. The header holds the Ever Now logo; **Buy**, the page
that lists things for sale (`?scope=all`); **Sell**, a page that explains how to sell time, lets a seller
list, explains ranking and starts a new tag; **Pricing**, how the fees work for buying, selling and
ranking; **Manifesto**, about the Ever Now market and the whole brand, focused on buying and selling but
still including making; GitHub and Discord icons; a language switch; a dark/light theme switch; and
**Get Started**, a wizard to claim a seller or buyer profile or log in. The sidebar shows different things
depending on the header item: the "Start a new tag" block shows only for Sell, never for Buy; some header
items have no sidebar or a special one (Pricing navigates the pricing page's blocks). Login is easy to see,
and the UX is simple.

c) The footer lists terms, privacy, cookies, DPA, Sub-processors, Security and Cookie preferences as
separate documents, written for now.ever.co.

## Evidence labels

- **CONFIRMED** — exists at the baseline, backed by source or tests.
- **PRODUCT LAW** — a ruling or product document requires it.
- **REQUIRED** — required by the list above.
- **PROPOSED** — an implementation shape this package selects; open to review, never silently law.
- **APPROVAL GATE** — nobody may pick the value until it is decided; the seam ships disabled or labelled.

## Problem statement

now.ever.co must read as part of the Ever brand and keep the one thing a board site needs: a sidebar. It also
needs the pages a front door needs (how to sell, what it costs, why it exists, how to start) and the full
legal set in its footer.

## Scope and ownership

### Owned by Feature 025

- The visual system of `apps/web`: tokens, fonts, the shell's three zones, the header, the sidebar's
  section-aware content, the footer.
- The new public pages: `/sell`, `/pricing`, `/manifesto`, `/start`, and the legal set `/cookies`, `/dpa`,
  `/subprocessors`, `/security` plus the cookie-preferences surface.
- The root-namespace reservations those routes require, in all four copies of the list.
- The e2e/unit/a11y/measurement updates that keep the existing gates green under the new shell.

### Imported ownership (unchanged here)

- Boards, tags, daily, stats, about, docs, profiles, dashboard, login, checkout, claims, sitemaps and the
  live patcher keep their owners (Features 016, 018, 017, 007, 010, 006, 004). This feature restyles and
  re-frames them; it changes no data path, no endpoint, no money rule.
- Feature 012 owns legal substance, publication and consent evidence. This feature adds draft documents in
  the exact pattern `/tos` and `/privacy` already use and does not flip any of them to publishable.
- Feature 021 owns the assistant runtime; the eager shell stays where D65 put it.
  - **Note (D105)**: D105 narrows "where D65 put it" to routes
    loaded by a signed-in reader. A signed-out route, this feature's public and legal pages included, carries
    no assistant markup, toggle or input and a 0px assistant column (D105 item 1 and binding constraint 2).
    Nothing else in this feature changes; the header, sidebar and footer are not the assistant.

### Out of scope

- Real localisation of now.ever.co (the language control is an honest English-plus-"Soon" control; locale boards are Feature 023).
- A cookie-consent SDK. The market sets no optional cookie today (CONFIRMED: only the session cookie), so
  "Cookie preferences" is an honest page-level control, not a banner (see FR-040).
- Any change to fees, rank pricing, payouts, or the account model. The pages STATE the rulings; they do
  not add rules.

## User scenarios and acceptance examples

### US1 — One brand (P1)

A visitor who has seen another Ever site opens now.ever.co and recognises the same company: the dark
palette, the typefaces, the header with the Ever Now mark, the footer with the legal row.

1. Given the default (no stored theme) and no OS preference, when any public page loads, then the page
   background is `#0a0a0b`, text is `#ededee`, and the wordmark is the Ever Now mark.
2. Given a visitor who pins light, then every colour token has a light counterpart and contrast holds at
   the same WCAG ratios the current stylesheet documents.
3. Given JavaScript disabled, then the header, sidebar, footer and every new page render completely and
   every link works (no control depends on a script to exist).

### US2 — Buy or sell, from the header (P1)

1. Given a visitor on any page, when they choose **Buy**, then they land on the all-time board
   (`/?scope=all`) and the sidebar shows the buyer set: Today, All-time, Daily, Tags — and no "Start a new
   tag" block anywhere on the page.
2. Given a visitor who chooses **Sell**, then `/sell` explains selling in the vocabulary of
   the product lexicon, states the $5 rank entry and the fee sentence, offers "Start a new tag"
   and "Claim your rank" doors that reach the real claim form, and the sidebar shows the seller set.
3. Given a visitor on `/pricing`, then the sidebar is the page's own section list and each entry scrolls
   to the matching heading (no script needed: they are fragment links).
4. Given a visitor on `/manifesto` or `/start`, then no sidebar is rendered and the canvas takes the width.

### US3 — Get started in one screen (P1)

1. Given a new visitor on `/start`, then three choices are visible without scrolling on a phone: buy,
   sell, sign in — and "Already have a profile? Sign in" is visible above the fold.
2. Given "I want to buy", then the page says, in one sentence, that buying is the door (payment creates
   the account) and leads to today's board and the buying explainer.
3. Given "I want to sell", then the page explains the profile benefit (`now.ever.co/@<handle>`, a public rate,
   a page that ranks for your name — D52's link honesty included) and leads to the claim form with the tag
   prefilled, exactly the seam `/tags` "Start a new tag" uses today.
4. Given "Sign in", then the same magic-link form as `/login` is right there, with `?next=` preserved.

### US4 — The legal row is complete and honest (P1)

1. Given any page, then the footer lists Terms, Privacy, Cookies, DPA, Sub-processors, Security and
   Cookie preferences, in that order.
2. Given `/cookies`, `/dpa`, `/subprocessors`, `/security`, then each is a labelled draft with a version
   line and `noindex`, in the market's own words, and each states what it does not yet
   know rather than inventing it.

## Functional requirements

### Visual system

- **FR-001 (REQUIRED)** The dark theme's tokens are the shared Ever values: `--bg #0a0a0b`,
  `--fg #ededee`, `--muted #8b8b95`, `--faint #565660`, `--border #222228`, `--card #101012`,
  `--accent #a78bfa`, `--hl #818cf8`, `--util #7fb5e6`, `--grad linear-gradient(100deg,#818cf8 0%,#a78bfa
  45%,#22d3ee 100%)`. The market keeps its own semantic names (`--surface`, `--line`, `--signal` …) mapped
  onto these values so no component rule has to be rewritten.
  - **`--faint` and `--faint-glyph`:** the token is split in two because a single value cannot serve
    both jobs. `--faint` is `#6f6f7a`: it colours **placeholder text**, and `#565660` measures 2.62:1 on
    `--surface #101012`, below the ≥ 3:1 this spec requires of a UI pair. `--faint-glyph` is `#565660`
    and colours the two `aria-hidden` single-glyph separators — the crumb's "/" and the footer's "·" —
    which are decoration and carry no contrast obligation.
  - **The border family:** an outlined control sits on `--border` and hovers one shade lighter.
    `--line-control`, `--line-hover` and `--line-control-hover` carry that (see
    `docs/architecture/ui-shell-and-theme.md` §9, *The labelled-control border*), with light values
    derived per FR-003 and their measured ratios recorded there. `--line-strong` keeps the
    input/select/textarea and table/column rules, where WCAG 1.4.11 genuinely applies.
- **FR-002 (PROPOSED)** Dark is the default theme. The OS preference is deliberately NOT consulted:
  dark is the ground state with or without a script, and light exists only as a pin
  (`data-theme="light"`), so the site looks the same for every visitor. `theme.test.ts` and
  `shell.spec.ts` hold this.
- **FR-003 (PROPOSED)** A light theme sits behind the toggle. Its tokens are derived
  from the same accents on paper: `--bg #ffffff`, `--fg #0a0a0b`, `--muted #5b5b66`, `--faint #8b8b95`,
  `--border #e6e6ea`, `--card #f6f6f8`, `--accent #7c3aed`, `--hl #4f46e5`, `--util #2563eb`, same
  gradient. Contrast is checked with the same luminance script as the current tokens (≥ 4.5:1 text, ≥ 3:1
  UI) before commit.
- **FR-004 (REQUIRED)** Typography: Geist Sans for body/UI, Geist Mono for the crumb,
  kickers, rank numerals, datetimes and code. Both self-hosted as latin-subset variable woff2 under
  `apps/web/public/fonts/`, `font-display: swap` with `size-adjust`/`ascent-override` fallbacks so the
  swap is not a layout shift. The measured bytes are in
  `ui-shell-and-theme.md`. The wordmark stays an inline
  SVG and does not depend on the font.
- **FR-005 (CONFIRMED, kept)** `light-dark()` tokens, `color-scheme`, the `data-theme` pin, the ≤ 512 B
  pre-paint script, the ≤ 1,024 B gzipped `shell.js`, the 32 KB inline-stylesheet ceiling: all kept. New
  page-specific rules live in route-level stylesheets (the `dashboard.css` pattern) so `app.css` stays
  under the ceiling.
- **FR-006 (REQUIRED)** The background treatment (radial accent glow + dot field + aurora)
  is on the canvas of the marketing pages (`/sell`, `/pricing`, `/manifesto`, `/start`) and
  behind the header; board pages keep a flat `--bg` so live rows never repaint over a moving gradient.

### Header

- **FR-010 (REQUIRED)** A full-width sticky top header: left cluster =
  EVER NOW wordmark (link to `/`, `aria-label="Ever Now home"`) + crumb `/ market` (a link to `/`); centre =
  `Buy · Sell · Pricing · Manifesto`; right cluster = GitHub icon, Discord icon, language control, theme
  toggle, **Get Started**. Its classes are `.nav-flat`, `.nav-icon` and
  `.getstarted`.
  - **Hover states.** `.getstarted:hover` and `.nav-icon:hover` draw `#3a3a44` (1.76:1) and `#34343d`
    (1.61:1), not `--line-strong` (3.71:1). Every hover is eased
     (`transition: border-color .2s, background .2s` on `.getstarted`, `+ transform` on
    `.nav-icon`, `color .18s` on `.nav-flat` and the crumb link, `transform .2s` on `.chev` and
    `.flag`) — and a hover state is its colour *and* how it arrives. Both halves are asserted in
    the browser by `apps/web/e2e/design-parity.spec.ts`, in both themes.
  - **The wordmark** in the header and in the footer goes to `https://now.ever.co`; the crumb is the way
    to this site's own root. The footer's lockup is a link to the same destination with the header's
    `aria-label="Ever Now home"`. Asserted by `apps/web/e2e/shell.spec.ts`.
- **FR-011 (REQUIRED)** Buy → `/?scope=all`. Sell → `/sell`. Pricing → `/pricing`. Manifesto →
  `/manifesto`. Get Started → `/start`. GitHub → `https://github.com/ever-co`. Discord → one
  constant in the shell (OG-025-01).
- **FR-012 (PROPOSED)** Icons are inline SVG: the market makes no third-party request on any page.
  Glyphs are 16 px in a 36 px ring.
- **FR-013 (REQUIRED)** The language control: English (current) and Español /
  Deutsch marked "Soon". It is a CSS-only dropdown (hover + `:focus-within`), no script. No locale is
  faked.
- **FR-014 (REQUIRED)** The theme toggle sits in the header's right cluster as an icon button. It keeps `data-theme-toggle`, `aria-pressed`, the `ever-theme` key and the `data-js`
  gating (hidden with no script) so `shell.spec.ts` and `theme.test.ts` hold. The sidebar renders no
  theme control.
- **FR-015 (CONFIRMED, kept)** The current page's header item carries `aria-current="page"`; the
  section is derived from the URL by a pure function (`sectionOf`) with unit tests, like `navItems`.
- **FR-016 (PROPOSED)** Below 64 rem the header keeps wordmark + crumb + theme toggle + Get Started and a
  **Menu** control that opens the existing drawer, which then carries the header items above the
  section's sidebar items. One `nav[aria-label="Site"]` per page is preserved.

### Sidebar (section-aware)

- **FR-020 (REQUIRED)** The sidebar's content is a pure function of the URL section:
  | Section | URL rule | Sidebar |
  |---|---|---|
  | Buy | `/`, `/today`, `/?scope=all`, `/daily*`, `/tags`, `/tag/*`, `/@<handle>`, `/stats` | Today · All-time · Daily · Tags (+ current marker) |
  | Sell | `/sell*` | How selling works · Claim your rank · Start a new tag · Tags for sellers · Pricing for sellers |
  | Pricing | `/pricing` | the page's own headings as fragment links |
  | Docs | `/docs*`, `/about` | How it works · Docs · API · MCP · About (today's "doors for someone new") |
  | None | `/manifesto`, `/start`, `/login*`, legal pages | no sidebar column; canvas spans |
  | Account | `/dashboard*` | the buyer's four (the dashboard carries its own section navigation, and the header's account zone links to it — a third "Dashboard" link would only duplicate) |
- **FR-021 (REQUIRED)** "Start a new tag" (the `tag-mint` block) renders only in the Sell
  section: on `/sell` and in the Sell sidebar. `/tags` does not render it for buyers; the seller
  version lives at `/sell/tags`, which renders the same tag index with the mint block and seller framing.
  The GET form and its dashboard destination are unchanged (CONFIRMED seam, kept).
- **FR-022 (CONFIRMED, kept)** The session zone (Sign in / avatar · Dashboard · Sign out form) stays
  inside `header.site-head` (in the drawer/sidebar), because `shell.spec.ts` pins it there. On no-sidebar
  pages it renders in the drawer only (mobile) and as a compact block under the header on desktop.

### Pages

- **FR-030 (REQUIRED)** `/sell` — "Sell your time": what a seller lists (slots, floor, the ladder —
  from `docs/how-it-works`), the two ways buyers pay, the payout ladder in one line (D3), the fee sentence
  (D32: "Ever Now charges the seller 10% and the buyer 5%, and nothing else"), rank explained (D48 daily paid
  rank, D55 $5 entry, D9 ratchet, C1 vocabulary — "claim", never "auction"), the link policy sentence
  (D52), and two doors: **Claim your rank** (the claim form, prefilled) and **Start a new tag** (the mint
  form). Prose is JSX, sourced from rulings, like `/about`.
- **FR-031 (REQUIRED)** `/pricing` — one page, four sections with stable ids: `#buying` (5% on
  top, worked $100 example — D32), `#selling` (10% deducted, $90 on $100 — D32; payout ladder D3 as amended by D91 and D92 — no release before the refusal window closes,
  proven sellers guard-free; instant payouts free at launch, D91(c)), `#ranking` ($5 entry, D55; one UTC day, D48; price only moves
  up while held, D9; refunds — none for claims, C1), `#minimum` ($5 minimum sale, D55). Every figure is
  read from the same constants the API exposes where one exists; otherwise from the ruling, cited in a
  comment. No tier tables: the market has no plans.
- **FR-032 (REQUIRED)** `/manifesto` — the market's manifesto in a manifesto layout
  (kicker · title · lead · beliefs · close · CTA) and voice, about the whole brand: time is the only asset
  everyone owns with no market; Ever Now prices it the honest way (rate = last bid won); anyone includes
  agents (the same market, never the same board — D54); we auction the hour, not the human (the dystopia
  rebuttal: floor, slot size, lead time, refunds, no resale); making time (Ever Labs) and moving time (the
  market) are one company. Copy in the product lexicon's vocabulary; banned words
  excluded by a unit test over the page text.
- **FR-033 (REQUIRED)** `/start` — one screen, three cards: **Buy time** → today's board +
  "how buying works"; **Sell time** → `/sell` + the prefilled claim form; **Sign in** → the magic-link
  form inline (the same server action as `/login`, `?next=` honoured). State lives in the URL
  (`/start?as=buyer|seller|signin`) so every state is linkable and works without a script; the default
  shows all three. Benefits of a profile are stated in the seller card: `now.ever.co/@<handle>`, a public rate,
  the OG card, a page that ranks for your name. No account form exists: the payment creates the account,
  and the page says so.
- **FR-034 (PROPOSED)** `/sell/tags` — the tag index re-framed for sellers (mint block on top, "claim
  it" rows). It reuses the `/tags` loader and rows; only the frame differs.

### Footer

- **FR-040 (REQUIRED)** The footer carries, in this order: Terms `/tos` ·
  Privacy `/privacy` · Cookies `/cookies` · DPA `/dpa` · Sub-processors `/subprocessors` · Security
  `/security` · **Cookie preferences** `/cookies#preferences`. Above it, the market's two standing
  disclosures stay (D64 liveness, D48 ranking) and the `/llms.txt` link stays (CONFIRMED pins in
  `agent-readable.spec.ts` / shell doc). Below it: the © line and the trademark line
  ("Ever Now™, Ever Labs™ … are trademarks of Ever Co. LTD"). The footer prints
  "Ever Co. LTD" for the brand line and leaves the merchant-of-record statement (D66) to the Terms.
- **FR-041 (REQUIRED + PRODUCT LAW D66/D35/D32)** The legal documents are the market's own,
  drafted in the `/tos` pattern (JSX, version line, `noindex`, no sitemap entry):
  - `/cookies`: every cookie the market sets today (CONFIRMED: `ever_now_session` only; `localStorage` keys
    `ever-theme`, `ever-assistant*` are not cookies and are listed as local preferences), purpose,
    lifetime, and a **preferences** section stating there is nothing optional to switch off yet, with
    the control that will hold it (APPROVAL GATE: analytics decisions from Feature 019).
  - `/dpa`: the data-processing addendum for sellers/buyers as controllers of their own customer data,
    the market as processor for order data — scope, sub-processor reference, security reference, breach
    notice window (**APPROVAL GATE** for the window and the governing law; the draft carries placeholders
    labelled as such).
  - `/subprocessors`: the market's processors as CONFIRMED from the codebase: Stripe (payments, D66
    merchant of record), the transactional-mail provider the API uses (read from `crates/` at implementation
    time, not assumed), Cloudflare (edge/DNS), and self-hosted infrastructure on Ever Now's own cluster —
    each with purpose and region (**APPROVAL GATE**: region statements still to be confirmed).
  - `/security`: how the market protects money and identity in plain words, from the code: magic-link
    sessions (D12/007), `__Host-` cookies, no card data touches Ever Now (Stripe), ledger integrity checks,
    rate limits, the disclosure address (**APPROVAL GATE**: `security@ever.co` or another mailbox).
- **FR-042 (PRODUCT LAW, Feature 012)** None of the four is `publishable`. By ruling they carry no
  draft-review banner, and `meta-pages.spec.ts` asserts the banner is ABSENT and the page is `noindex`.

### Namespace and routing

- **FR-050 (PRODUCT LAW — the reserved-slug list: "a new static route enters this list before it ships")**
  Before any new route exists, these names are added to all four copies of the reserved table —
  `crates/core/src/handle.rs::RESERVED`, `apps/web/src/reserved.ts`, `apps/web/serve.mjs`, and
  the product's reserved-slug list: `sell`, `buy`, `pricing`, `manifesto`, `start`, `cookies`,
  `dpa`, `subprocessors`, `security`, `legal`, `terms`, `market`, `labs`. The existing Rust test and
  `reserved.test.ts` are extended; a handle-collision check against the account table is run before the
  deploy (recorded in `quickstart.md`).
- **FR-051 (CONFIRMED, kept)** `routes-runtime.ts` classifies `/sell`, `/pricing`, `/manifesto`,
  `/start`, and the four legal pages as runtime-free; `check-runtime-free.mjs` proves it.
- **FR-052 (CONFIRMED)** `sitemap-static.xml.ts` adds `/sell`, `/sell/tags`, `/pricing`, `/manifesto`;
  `/start` is `noindex` like `/login` and stays out (the e2e asserts its absence), as do the legal
  drafts until Feature 012 flips them.

### Gates that stay green

- **FR-060** `shell.spec.ts`, `a11y.spec.ts` (new pages added to the matrix), `framing.spec.ts`,
  `meta-pages.spec.ts` (new legal drafts), `agent-readable.spec.ts`, `canonical.spec.ts` pass; the unit
  suite passes with `nav.test.ts` extended for `sectionOf` and the per-section sidebars.
- **FR-061** Lighthouse ≥ 0.98 on every page class in `tools/measure.mjs`, accessibility 100, CLS 0,
  LCP element is canvas content (D65). `app.css` compiled ≤ 32 KB; `shell.js` ≤ 1,024 B gzipped; the
  pre-paint script ≤ 512 B.
- **FR-062** `docs/architecture/ui-shell-and-theme.md` records the identity, tokens, fonts,
  header, sidebar sections, footer and measured bytes.

## Open questions

| Id | Question | Seam while open |
|---|---|---|
| OG-025-01 | The real Discord invite URL | one placeholder constant |
| OG-025-02 | Cookie/analytics consent categories once Feature 019 picks a tool | `/cookies#preferences` states "nothing optional yet" |
| OG-025-03 | DPA breach-notice window and governing law | draft placeholders, labelled |
| OG-025-04 | Sub-processor regions and the hosting entity name | draft placeholders, labelled |
| OG-025-05 | Security disclosure mailbox | `security@ever.co` shown as "proposed" |
| OG-025-06 | The light theme's derived palette | ships; the values can change without structural change |

## Assumptions to validate

- A-1: Geist Sans + Geist Mono latin subsets fit in ~70 KB total and do not move Lighthouse below 0.98
  on the mobile board page (measure before merging; if they do, keep Geist Sans only and record it).
- A-2: No existing account holds a handle equal to any newly reserved name (query at deploy time).
- A-3: The e2e suite's pinned selectors survive the header restructure because `header.site-head` still
  wraps the top bar, the drawer/sidebar, the nav named "Site", and the session zone.
