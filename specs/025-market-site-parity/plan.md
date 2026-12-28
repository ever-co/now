# Implementation Plan: The market site's look, header and public pages

**Specification**: `specs/025-market-site-parity/spec.md`

**Approach**: restyle and re-frame the existing shell in place; add pages as runtime-free routes; touch no
data path.

## Outcome

now.ever.co wears the shared Ever style — palette, type, header and footer — while keeping everything the market shell already proves: server HTML with no handlers,
the `:target` drawer, the eager assistant (D65), the ≤ 512 B pre-paint script, the ≤ 1 KB `shell.js`, the
32 KB inline-stylesheet ceiling, CLS 0, and every selector the e2e suite pins. Four new public pages and
four legal drafts land as runtime-free routes; the root namespace is reserved for them first.

## Confirmed technical context

- SolidStart app in `apps/web`; the shell is `src/app.tsx` + one hand-written stylesheet `src/app.css`
  (inlined by `serve.mjs` while ≤ 32 KB; compiled 27,250 B at baseline) + `src/shell/{nav,theme}.ts` +
  `src/live/shell.js` (built to `public/shell.js`, ≤ 1,024 B gzipped; 1,009–1,022 B measured).
- Theme: `light-dark()` tokens keyed on `color-scheme`; the OS query and the `data-theme` pin; pre-paint
  script from `prePaintScript()`; `theme.test.ts` pins `shell.js` to the key names.
- The sidebar IS `header.site-head` (banner) containing `.site-bar` (brand + Menu), `#site-drawer` with
  `nav[aria-label="Site"]` and `.site-session`; the e2e suite (`shell.spec.ts`) pins: exactly one nav named
  "Site", the six labels Today/All-time/Daily/Tags/How it works/Docs on every page class, Sign in inside
  `header.site-head`, `[data-theme-toggle]` visible with JS and hidden without, drawer via
  `[data-drawer-toggle]`/`#site-drawer`, assistant via `#assistant`, skip link → `#main`.
- Root namespace: `crates/core/src/handle.rs::RESERVED` (source of truth), `src/reserved.ts`,
  `serve.mjs`, the product's reserved-slug list; `reserved.test.ts` checks the TS copy; the Rust test checks
  the Rust copy.
- The header stays put on scroll: no layout shift and no script.
- Fonts: Geist Sans and Geist Mono, self-hosted.

## Constitution and architecture checks

| Check | Plan response |
|---|---|
| Server HTML, no handlers | The header, dropdowns, language control, sidebar and footer are plain markup + CSS; the only script paths are the existing `shell.js` (theme toggle moved, drawer unchanged) |
| Every page live (D64) | Boards keep their live wiring untouched; new pages are prose and carry no numbers that could go stale |
| Assistant on every page (D65) | The `<aside id="assistant">` and its geometry logic are unchanged; only the grid gains a header row |
| Byte budgets | Page-specific CSS moves to route-level stylesheets (the `dashboard.css` pattern); `app.css` measured before merge; fonts recorded in the shell doc with their bytes |
| Root namespace regime | Reservations land in all four copies BEFORE the routes; collision check at deploy |
| Vocabulary and law on pages | Every figure cites its ruling in a source comment; a unit test scans page text for the product lexicon's banned words |
| Legal (Feature 012) | New documents are labelled drafts, `noindex`, not in the sitemap; nothing flips to publishable |
| Accessibility gates | axe matrix extended to the new pages; header dropdowns are `:focus-within` reachable; target sizes ≥ 24 px |

## Component placement

```text
apps/web/src/
  app.tsx                 header · section-aware sidebar · footer with the legal row
  app.css                 tokens (dark, light derived) · fonts · header/nav/dropdown/footer/sidebar
  shell/nav.ts            sectionOf(pathname, search) · headerItems() · navItems() per section · signInHref (kept)
  shell/nav.test.ts       the section table, current marking, no-sidebar sections
  shell/copy.test.ts      banned-vocabulary scan over the new pages' text
  reserved.ts             + sell buy pricing manifesto start cookies dpa subprocessors security legal terms market labs
  routes-runtime.ts       + the new static pages
  routes/sell.tsx         "Sell your time" (+ sell.css)
  routes/sell/tags.tsx    the seller-framed tag index (reuses tags.tsx loaders/rows)
  routes/pricing.tsx      four anchored sections (+ pricing.css shared with sell)
  routes/manifesto.tsx    the market manifesto in the .pg-mf chrome (+ manifesto.css)
  routes/start.tsx        the three-card wizard, ?as=buyer|seller|signin (+ start.css)
  routes/cookies.tsx      draft, with #preferences
  routes/dpa.tsx          draft
  routes/subprocessors.tsx draft
  routes/security.tsx     draft
  routes/sitemap-static.xml.ts   + /sell /pricing /manifesto /start
  routes/tags.tsx         mint block removed from the buyer view (moved to /sell and /sell/tags)
apps/web/public/fonts/    GeistSans[wght]-latin.woff2 · GeistMono[wght]-latin.woff2
apps/web/serve.mjs        reserved list copy
apps/web/e2e/             shell.spec (section labels), a11y.spec (new pages), meta-pages.spec (drafts)
crates/core/src/handle.rs RESERVED + test
docs/architecture/ui-shell-and-theme.md   the shell's record
docs/product/pages-and-ia.md              page table gains the new routes
```

## Sequencing

1. Reserve the names (Rust, TS, serve.mjs, product doc) and extend both tests.
2. Tokens + fonts + header + footer + sidebar sections in `app.tsx`/`app.css`/`nav.ts`; keep every pinned
   selector; run unit tests and biome after each step.
3. Pages, with their route-level stylesheets and runtime-free classification.
4. Legal drafts, sitemap, `pages-and-ia.md`, the shell doc, this spec's quickstart with measured bytes.
5. Gates: `pnpm test`, `biome check`, `typecheck`, e2e (`shell`, `a11y`, `meta-pages`, `framing`,
   `agent-readable`, `canonical`, `docs`, `tags-page`), `check-runtime-free.mjs`, `measure.mjs`.

## Risks and how they are held

- **`app.css` over 32 KB** → route-level sheets for every page-specific rule; measured in step 4; if still
  over, the aurora/dots and dropdown rules move to a `marketing.css` loaded only by the four marketing pages.
- **Fonts cost Lighthouse points on the mobile board page** → `font-display: swap` + metric-matched
  fallbacks, preload only Geist Sans; measure; fall back to Geist Sans only (recorded) if < 0.98.
- **e2e label pins** → `shell.spec.ts` asserts the section table rather than
  one fixed list; the "one nav named Site" and session-zone pins are kept structurally.
- **Handle collision on a newly reserved name** → deploy-time query recorded in quickstart; the route
  precedence (static → reserved → handle) already protects the page.
