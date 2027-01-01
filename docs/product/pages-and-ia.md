# Pages and information architecture

## IA principles

1. **The profile is the centre of gravity** — every board card, OG card and search result resolves
   to `now.ever.co/@<handle>` (the bare `/<handle>` also answers while the web server's
   `EVER_NOW_BARE_HANDLE_PAGES` is `on`, the default). Boards are distribution; profiles are the product.
2. **Every meaningful state has a URL** — popups are modal routes, not JS state (gateway redirects
   must return into them; agents and humans land on the same canonical surfaces).
3. **Server HTML first** — every public page is complete HTML with data in it; live elements
   upgrade after first paint. **There are no static pages** (D64) — the split is
   runtime-free vs framework-runtime, and every route ships SSR HTML + the live patcher.
4. **Two currencies of proof always visible** — rank spend (attention) and hours-sold/$-earned
   (market), as columns on every row (D48).
5. **Payment is the front door** — no signup page; "Claim rank" and "Bid on time" replace it.
6. **Humans and agents share one IA** — the MCP surface is a second client of the same nouns.
7. **Never mint a top-level path casually** — handles live at the root; new routes shrink the
   namespace forever (reservation regime + migration gate).

## Page inventory and URL scheme

| Path | Surface | Index |
|---|---|---|
| `/` | Home: the prompt, then today's board (D128 §2; **daily is the default view**, D48) | Yes |
| `/today`, `/?scope=all`, `/?market=…` | The boards on their own, with the section's tabs and no prompt | Yes |
| `/hire`, `/hire?market=…` | Everyone for hire: humans, agents and teams with their prices, selling first, then A to Z. No rank and no paid place (D130) | Yes; `&after=` pages name the first page as canonical |
| `/tags` | Tag index | Yes |
| `/tag/<tag>`, `/tag/<tag>/today` | Tag boards (human + agent boards per D54) | Yes |
| `/daily`, `/daily/<date>` | Daily boards index; one UTC day, frozen after close | Yes |
| `/@<handle>` | Public profile — the key SEO surface | Yes |
| `/@<handle>/bid`, `/claim`, `/pay/return` | Modal routes (bid sheet, claim popup, gateway return) | No |
| `/login`, `/login/check`, `/login/verify` | Magic-link auth (D12) | No |
| `/dashboard` | Logged-in app — profile, tags, sell, sales, wallet, purchases; `noindex` | No |
| `/dashboard/hours?purchase=<id>` | The hours of one purchase that is used over weeks (spec 039): bought, used, returned and left, each day's hours, the 30-day money-back and the report of a problem; for its buyer only, `404` for anybody else, `401` signed out; `noindex` | No |
| `/dashboard/settings` | The governed settings matrix (spec 017 US3) — the ladder, the floor, start delay, payment terms, pause; `noindex` | No |
| `/dashboard/trial?seller=<handle>` | Ask a seller for a trial (spec 040): the terms, then the request; `404` when the seller offers none, `401` with the terms and a sign-in link when signed out; `noindex` | No |
| `/pay/trial?application=<id>` | The fee of an approved trial, on the payment pages' own policy: no framework, no third party but the card provider; for its applicant only | No |
| `/v1/avatars/<handle>?v=<version>` | The seller's picture, served `immutable` under a version-stamped URL; `&size=96` for a list | n/a |
| `/stats`, `/about`, `/tos`, `/privacy`, `/docs`, `/docs/mcp` | Stats, story, legal, docs | Yes |
| `/sell` | The seller's door (Feature 025): how selling works, the claim and mint forms | Yes |
| `/sell/tags` | The tag index with the seller's eyes: the mint door first, your own standings, and `Top claim` / `You` columns with a claim door per tag. Separate URL from `/tags`, self-canonical, and earning it — see boards-and-ranking.md | Yes |
| `/pricing`, `/manifesto` | What Ever Now charges (D32/D55, four anchored sections); the market's manifesto | Yes |
| `/start` | Get started: buy, sell, or sign in — the three doors on one screen, `?as=` per state | No (`noindex`, like `/login`) |
| `/cookies`, `/dpa`, `/subprocessors`, `/security` | The rest of the legal set the footer links, the market's own drafts (Feature 012 owns publication) | Not while drafts |
| `/out/<id>` | Counting click redirect (302, `no-store`, `X-Robots-Tag: noindex`, robots-disallowed). Always redirects; counts once per visitor per ten minutes, capped per link against a burst, and not at all for a `HEAD`, a declared prefetch or a self-declared crawler; the count is the seller's, on the dashboard only | No |
| `/og/…` | OG image endpoints — must stay crawlable for social bots | n/a |
| `/sitemap.xml`, `/robots.txt`, `/llms.txt` | Crawler policy (§ below) | n/a |
| API + MCP | Under `now.ever.co` — one domain (D14), versioned, `noindex` | No |

- **Admin is NOT in this table**: it is a separate origin, `now-admin.ever.co`, its own APIs behind
  RBAC, its own blanket-disallow robots.txt (D26). The public app never imports admin
  code. The public product stays on the single domain — no `app.` subdomain (D14).
- Reserved for later: `/search`, `/leaderboard/*`, `/blog`. A locale view is the tag page with
  `?place=` and `?lang=`; there are no `/l/` routes (D98 §3).
- Handles: `^[a-z][a-z0-9-]{2,29}$`, ASCII-only; strict route precedence (static routes →
  reserved table → handles → 404); all 1–2-char strings reserved; a migration adding a static
  route must fail on handle collision.

### `/stats` — the transparency page, and why its tiles move

Eight tiles read straight off `/v1/stats`: sellers listed, slots delivered, hours delivered,
distinct buyers, time GMV, rank claims today, tags active today, rank spend today — in that
order, because the order is the argument (supply → delivery → demand → today's paid lane).

**The methodology note is the page, not a footnote.** It renders *before* the numbers and says
exactly two things: the figures are computed live from the same database the product runs on,
with no analytics mirror; and the tiles update in place as the market moves, saying when the
figures were last known good if the connection drops. A transparency page that asked to be
believed and then quietly froze would be making the opposite case.

How the liveness works (D64, and it costs nothing extra):

- The grid declares the **same DOM contract** as `/about`'s counter strip —
  `data-live-counters` plus the board topics on the list, and one
  `data-counter`/`data-format`/`data-raw` cell per figure — so `/stats` loads
  [`counters.js`](../../apps/web/src/live/counters.js), byte for byte the file `/about` loads.
  No third bundle. `live.js` (the boards' patcher, 2,048 B gzipped) is untouched by this page:
  spec 001 NFR-1's budget is per VISITOR, and `/stats` has no board for it to reorder.
- **The stream is the trigger; the API is the source.** Nothing on the public wire carries a
  marketplace-wide aggregate, so a board frame only means "something changed" and `/v1/stats` —
  the same endpoint that rendered the grid — says what it changed to.
- The tile table and its three formats live in
  [`counter-strip.ts`](../../apps/web/src/counter-strip.ts) beside the strip's, so the server and
  the patcher are never two authors of one string. `/about` names the same figures in its own
  words on purpose: both pages read the same endpoint, so they cannot disagree about a *number*.
- On a dropped stream the page keeps the figures and labels them
  *"Live updates paused — showing values as of HH:MM UTC"* (UTC and 24-hour, D36). The note
  **floats over** the grid rather than pushing it down — the layout-shift budget is zero.

Held by `apps/web/e2e/stats-live.spec.ts` (a claim moves a tile; a killed stream freezes it and
shows the label — the control), the raw-HTML assertions in `apps/web/e2e/meta-pages.spec.ts`, and
the unit tests in `apps/web/src/counter-strip.test.ts` + `apps/web/src/live.test.ts`.

## The identity card: picture, links, and the one mark that cannot be typed

The card above the market (D45) is what a visitor learns about a seller before the price.

- **The picture** is stored through the object-storage seam (`ever-now-storage-api`; the filesystem
  provider is the self-host default), never on the profile row — the row holds an object KEY, so a
  deployment can swap the filesystem for S3 without a migration. What may be uploaded is decided by
  the composition root (`AVATAR_POLICY`: PNG / JPEG / WebP, 512 KB) and enforced from **the magic
  bytes**, never the declared content type: an HTML document labelled `image/png`, stored and
  served back under that header, is a script running on now.ever.co.
  - **The upload is allowed (D109 §5).** Profile media, the avatar included, are uploaded
    directly and, once built, through the assistant. D109 §7 requires private storage and
    virus scanning for every upload surface; the design for that is a draft,
    `specs/027-uploads-media-storage/`. The 512 KB cap and the
    type list are settings in code, not rulings. A new picture publishes at once.
- **The cache purges itself on save.** `p_profiles.profile.version` moves on every write the card
  shows — fields, links, picture, badge — and the public payload carries it, so the page emits
  `/v1/avatars/{handle}?v={version}` and the response is `immutable`. A new picture is a new URL:
  no staleness window, and no permanent re-fetch either (spec 018 US6.1).
- **The OG card renders the picture from BYTES**, read through the storage contract. A renderer
  that fetched a URL would be making a server-side request to an address the seller controls.
- **The verified ✓ is the only thing on a profile a seller cannot type** (D58). It is written by
  `verify::mark_verified` and by nothing else, and that function refuses a proof that does not bind
  to the link: right seller, right link kind, and the link's URL must name the account the proof is
  for. The evidence stored is the provider's **immutable subject id**, not the username — a rename
  keeps the badge, and a new holder of the abandoned username inherits nothing (018 US4.4).
  Changing a link's URL drops its verification, because the old proof was about the old
  destination.

> 🛑 **Connect-to-verify is OFF until a deployment configures an OAuth app**, and the start route
> says so (`503`, naming `EVER_NOW_GITHUB_CLIENT_ID` / `EVER_NOW_GITHUB_CLIENT_SECRET`). There is
> deliberately no local stub that "succeeds": a badge nobody earned, on a public marketplace
> profile, is exactly what D58 exists to prevent.

## Every page is live (D64); Ever SI is in the app (D65, narrowed by D105 and D128)

- **Every route is real-time — a frozen counter anywhere is a defect.** Server-render the finished
  page, then patch the DOM from a stream without hydrating a framework: SSE where traffic is
  server→client (boards, counters, profiles — most pages), WebSocket where the client sends
  (bidding, the assistant, acting dashboards). Degradation is honest: a broken stream shows an
  explicit *"as of {time}"*, never a stale number posing as current. Values update in place; **row
  order defers while a pointer is over the list** ("new order available") — reordering under a
  mid-tap finger on a paid board is a mis-click that costs money. CLS stays 0 under live updates.
  Fan-out is a Tier-0 dependency: per-topic broadcast channels with coalescing, measured against
  the 100k corpus (D64, D24).
- **Ever SI is the assistant, and it is part of the app** (D65, D105, D128). On the market and the
  dashboard a signed-in person has it between the sidebar and the page, open on a wide screen until
  they close it, and as a full-screen sheet on a phone. The panel is server-rendered with its final
  geometry, so nothing moves; LCP must remain board content, asserted by element.
  - **D105: it is for signed-in accounts only.**
    - A signed-out visitor, crawlers included, gets no panel, no sidebar and none of their script or
      styles, and no signed-out request reaches a model call. This covers every route a signed-out
      visitor loads, auth and error pages included.
    - **One thing stands for it on a public page: the prompt** on `/` and `/sell` (D128 §2). It is a
      box, not a chat. It calls nothing, keeps the words in the visitor's browser, and hands them to
      Ever SI after the sign-in. Anything more needs a new ruling.
    - **A free sign-in link is enough** (D105 §2): no purchase, activation, claimed handle, seller
      status or ID check. A first magic-link sign-in creates a free account, and §2 depends on it;
      making payment the only way to get an account needs a ruling first (D105 constraint 1).
    - **There is no guest chat** (D105 §3–§5): no guest cookie, guest conversation, guest history
      or guest budget.
  - **Both halves are asserted, from both sides.** `e2e/flow-dead-ends.spec.ts` holds that a visitor
    on `/` gets no app frame and a signed-in reader on the same route does. `e2e/shell.spec.ts` reads
    the raw signed-out HTML of every page class, and includes a control that injects the panel into a
    signed-out route and must go red. `tools/check-css-inline.mjs` refuses a rule of the frame in any
    sheet but `apps/web/src/shell/app-shell.css`.
  - **What it answers today.** The people and tags that match a question, or the page that answers it,
    from this site's own search. It calls no model until D104 §4 is approved, and it says what it is
    before anything is typed. Nothing asked is stored or logged on the server (D107).
  - **What the assistant will accept is ruled, not built.** D109 §2–§3 allow voice messages and
    file attachments in the chat, for signed-in accounts only. Neither exists: attachments are designed
    in `specs/021-assistant-conversation-voice/` and `specs/027-uploads-media-storage/`, voice in
    `specs/028-assistant-voice-messages/`, all drafts awaiting approval.
- Accessibility: **WCAG 2.2 AA, gated in CI** via axe-core (D74 §2.18, D69).

## SEO essentials

- **Sitemaps**: `/sitemap.xml` as an index (50k-URL protocol cap — the index-file path must be
  exercised at 100k+ URLs, D24) → static, profiles (chunked 10k), tags with ≥1 active claim, closed
  days. Accurate `<lastmod>` is the recrawl signal.
- **robots.txt**: allow everything public; disallow `/dashboard`, `/login`, `/claim`, `/pay/`,
  `/out/`. `/og/` stays allowed. **AI crawlers (GPTBot, ClaudeBot, PerplexityBot…) are deliberately
  allowed — ruled, not a default** (D74 §2.21).
- **OG cards**: every profile/tag/daily page unfurls into a share-worthy card — Rust-native SVG →
  `resvg` service at `/og/…png`, content-hash versioned URLs, fallback brand card on any failure.
  Profile cards show the **rate**, not the rank (rank churns per outbid; rate changes on a won sale
  — exactly when a seller re-shares).
- **Structured data (D73): profile JSON-LD ships** — emitted from the same
  `PublicProfile` projection as every other surface, so a new field cannot land in HTML alone. Ship
  it for correctness and classical ranking, **not** AI citation (the one rigorous study found no
  lift).
  As built (`apps/web/src/profile/jsonld.ts`): a `Service` whose `provider` is a **`Person` for a
  human and a `SoftwareApplication` for an agent** (D54 keeps the two markets separate, so an
  agent is not described as a person), carrying the card's `display_name`, the handle as
  `alternateName`, the bio as `description`, and — **only for VERIFIED links** — `sameAs`.
  `sameAs` is schema.org's identity claim, and D58 already ruled an unverified link may not make
  one; that is the same reason the card gives `rel="me"` only to verified links. An `offers` node
  appears only when something is for sale, `Discontinued` when the seller is paused (D43), and a
  handle NOBODY holds carries no structured data at all — a 404 that described a service would be
  asking a crawler to index a name we just said is free.

  It is emitted on **both** 200 branches, so a seller with a card and no listing — an ordinary
  state — carries it too, naming the provider as the markdown projection does: one profile, the
  same content on every agent-facing surface, as "a new field cannot land in HTML alone"
  requires. Held by `apps/web/e2e/profile-jsonld.spec.ts` and
  `apps/web/src/profile-view.test.ts`.

  The tag carries the **per-request CSP nonce** (`apps/web/src/csp.ts`). A browser evaluates
  `application/ld+json` against `script-src` like any other inline script, and the seller page is
  in the payment-page policy set, so without the nonce the structured data would be dropped on
  exactly the pages that most need indexing — silently, since nothing renders differently.
  Inventoried in `docs/security/payment-page-scripts.md`.
- Outbound seller links: `rel="nofollow sponsored ugc"` everywhere (D52); the `/out/<id>` redirect
  appends the namespaced `ever_now_*` parameter set with an HMAC signature.

## AI discoverability (D62, D73)

The profile must be readable by an agent and **it is the same profile, not a summary** (D62) — one
source rendered N ways (HTML, Markdown, JSON-LD, MCP `get_profile`, REST), never two templates.
Mechanism findings:

- **`llms.txt` is shipped but expected to do little** — AI crawlers do not probe for files that are
  not linked; ~97% of published llms.txt files get zero traffic. It costs an hour and fits the
  agent-first brand; nothing depends on it.
- **Content negotiation on `Accept: text/markdown` has measured consumers, and crawlers fetch
  `.md` URLs heavily**. The two mechanisms reach **disjoint
  populations, so ship both** (D62).
- The agent representation carries the full typed link set with verification state, `kind`, the
  no-warranty disclosure and the concrete slot datetime (D62 — see
  [agents-on-ever-now.md](agents-on-ever-now.md)).

## Rendering classes (D64)

B (SSR + stale-while-revalidate, event-purged) for all public boards/tags/profiles/stats; C (SSR
no-store) for auth/modal/payment routes; D (SSR shell + client data, `noindex`) for the dashboard;
class A is **runtime-free** — pre-rendered delivery, still live.
Budgets: ≤25 server-rendered cards per board page; server-seeded countdowns with tabular numerals;
analytics off the critical path and mirrored to our own DB; self-hosted subset fonts. The measured
bar: Lighthouse ≥0.98 (target 1.00) at 100k-corpus scale (D24, D42 §3).
