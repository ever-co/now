# The frontend

TypeScript, **SolidJS/SolidStart**, shadcn-solid over Kobalte + Tailwind. UI/UX is goal
#1; measured performance is goal #2, and the order is stated. The built surface today is
[`apps/web`](../../apps/web/package.json) — the tag board route, the live patcher, and the
runtime-free machinery; the `packages/` tree is a scaffolded tier structure whose packages are
one-line stubs.

## The package tiers (design — scaffolded, mostly empty)

`pnpm-workspace.yaml` globs `packages/*/*` and `apps/*`:

| Tier | Directory | Packages (per their manifests) |
|---|---|---|
| 0 kit | `packages/kit/` | `@ever-now/tokens` (design tokens, light+dark), `@ever-now/ui` (shadcn-solid over Kobalte+Tailwind, no product logic), `theme`, `forms`, `i18n`, `types`, `utils`, `test-kit` |
| 1 runtime | `packages/runtime/` | `@ever-now/realtime` (SSE client: subscribe, resume by `Last-Event-ID`, apply deltas, degrade honestly), `@ever-now/islands` (lazy, after paint, reserved layout), `api-client`, `session`, `telemetry`, `@ever-now/plugin-host` (composes enabled plugins at build time) |
| 2 contract | `packages/contract/` | `@ever-now/plugin-contract` — `definePlugin`, routes, slots, islands, topics, flags |
| 3 plugins | `packages/plugins/` | `@ever-now/plugin-hello` — the reference plugin, kept forever |
| 4 shell | `packages/shell/` | `@ever-now/shell` — the shells (the website; the app: sidebar, resizable chat, canvas), static and user-invariant; **must never import a plugin** |
| 5 apps | `apps/` | `@ever-now/web` (the public site — one domain, now.ever.co), `@ever-now/admin` (staff app, D26) |
| sdk | `packages/sdk/` | `@ever-now/plugin-sdk` — the ergonomic layer over the contract |

Research 22 §3.1's two carrying rules: **tier 3 deny is absolute** (a plugin never imports another
plugin — cross-plugin needs go down to kit/runtime or through the contract), and **the shell never
names a plugin** (it renders slots). The frontend boundary checker that enforces this
mechanically is designed but not yet in `tools/`.

## Runtime-free routes — with the control-verified check

The split that survived D64 is **framework-runtime vs patcher-only** — *every* route is live. The
classification is [`apps/web/src/routes-runtime.ts`](../../apps/web/src/routes-runtime.ts): a
route is runtime-free only if listed (today: `/tag/{slug}` — fully server-rendered, navigation is
real links — and `/llms.txt`). **The default is to hydrate, deliberately**: a route that silently
lost its interactivity because someone forgot to classify it is far worse than one that ships 30
KB it did not need.

The guarantee is asserted **in served HTML**, not in unit tests:
[`apps/web/tools/check-runtime-free.mjs`](../../apps/web/tools/check-runtime-free.mjs) fetches a
runtime-free route and requires no framework `<script src>`, and — **first, deliberately** —
fetches a hydrating control route and requires the runtime present there. If the control stops
finding the runtime, the check reports that it is measuring nothing. This is the repo's canonical
absence-assertion-with-a-control (constitution VII).

## The live patcher — 932 B when handed over, ~1 KB today

[`apps/web/src/live/patcher.js`](../../apps/web/src/live/patcher.js) is the client half of D64:
deliberately **not a framework**. The server rendered the page; the only job left is writing new
numbers into nodes that already exist. Its four refusals are rules, not omissions:

- **Never inserts a row** — the server decided which 50 rows this page shows; an event about
  row #51 belongs to a page this reader is not looking at.
- **Never changes a row's height** — the layout-shift budget is zero, not "small".
- **Never reorders under a pointer** — values update instantly, always; *order* waits behind a
  "new order available" affordance (a resort under a finger mid-tap is a mis-click, and on a paid
  board a mis-click costs money).
- **Never presents a stale number as current** — on stream drop, live values are labelled with
  the time they were last known good.

Money formatting splits digit strings — the integer never becomes a float. The live layer is
authored in `apps/web/src/live/` with its reasoning intact and shipped minified to `public/`, one
file per page shape, so the shipped bytes are the authored bytes minus comments.
[`apps/web/tools/build-live.mjs`](../../apps/web/tools/build-live.mjs) minifies and **enforces a
budget per bundle — going over fails the build**, wired into `pnpm test` so preflight enforces it.
Spec 001 NFR-1's 2,048 B gzipped is a budget per *visitor*, and a page never loads two of these
patchers, so each gets its own:

| Bundle | Loaded by | Budget (gzipped) |
|---|---|---|
| `live.js` | `/` and `/tag/{slug}` — the boards and the feed | 2,304 B (raised under NFR-1 so the front page's "earned today" counter stays live, D114) |
| `counters.js` | `/about` and `/stats` — the counter strip and the tile grid | 2,048 B |
| `hire.js` | `/hire` — the price and state in each seller's row | 1,024 B |
| `shell.js` | every page — theme, menus, drawer | 1,024 B |
| `app-shell.js` | signed-in pages of the app — the sidebar, Ever SI | 3,072 B |
| `ask.js` | `/` and `/sell` — the prompt | 640 B |
| `toc.js` | the long reads — the "On this page" list | 1,024 B |
| `share.js` | a seller page — the share panel's copy button | 512 B |

### The markers

Each patcher attaches to the marker its page carries, and that element declares the topics:

| Marker | Surface | What moves |
|---|---|---|
| `[data-live-list]` | the boards | a row's `[data-amount]`, then order (behind the pointer guard) |
| `[data-live-counters]` | `/about`'s counter strip | each `[data-counter]`'s text and `data-raw` |
| `[data-hire]` | `/hire`'s rows | a row's `.provider-seller-buy`, never its place |
| `[data-live-counters]` | `/stats`'s tile grid | the same, on eight tiles — one bundle, two pages |

**The strip is refreshed, not accumulated, and that is the design rather than a shortcut.** Nothing
on the public wire carries a marketplace-wide aggregate — every topic is one seller
(`seller/{handle}`) or one board (`boards/{locale}/{market}`) — and a client that tried to
accumulate site-wide totals from per-seller deltas would be doing money arithmetic the database
never agreed to, starting from standings it never saw. So **the stream is the trigger and
`/v1/stats` is the source**: a board event means "something changed", and the same endpoint that
server-rendered the strip says what it changed to. The refresh is throttled (2 s, leading edge),
because D64's cost model is per viewer and an unthrottled strip would turn one busy minute on the
boards into four aggregate queries a second from every open tab.

Its formatting is written twice — [`apps/web/src/counter-strip.ts`](../../apps/web/src/counter-strip.ts)
on the server, `writeCounter` in the patcher on the client — and the two are **pinned equal by a
test** (`live.test.ts`), because a counter that changes shape the first time it updates is a defect
invisible at render time. Known limit, recorded rather than papered over: a claim on a
*locale-scoped* board travels on a topic the strip does not name (`Hub::subscribe` is exact-match,
there are no wildcards and no site-wide channel), so the counters wait for the next unscoped claim.

## D20 — the data-layer rule

On live/public surfaces there is **no query library**: data is the SSR snapshot + SSE deltas into
Solid signals/stores, with `createResource` for one-off fetches. A query cache on top of push
would create a two-sources-of-truth freshness conflict and spend bundle budget for nothing.
`@tanstack/solid-query` is pre-approved as a **contained** dependency for the logged-in dashboard
and admin app only — adopted only if their mutation-heavy CRUD earns it, never on public pages.

## D64 / D65 — live everywhere; the assistant eager/lazy

D64's client consequences are woven through the patcher above. D65 adds the assistant, on every
page a **signed-in** reader loads. D105 narrowed D65's "every page" (and D128
puts it in the app frame: [ui-shell-and-theme.md](ui-shell-and-theme.md) §2):
a signed-out page carries no assistant markup, no column and none of its stylesheet. For signed-in
readers, D65 is resolved by splitting what "load" conflates: the **shell** (sidebar, input,
placeholder) is **server-rendered into the initial HTML with reserved geometry** — bytes of HTML,
no JS, CLS stays 0 — while the **runtime** loads **on first interaction**. The pre-runtime input is a real
`<textarea>` (native typing at zero latency; the runtime adopts its value on attach, so no
keystroke is lost). Prefetch on idle is allowed, execution is not, and prefetch is skipped
entirely on `saveData`/2g. The LCP element is **asserted** to be board content, not the assistant
panel — a score alone can be 100 while measuring the wrong element. **State** (D128): the panel is
Ever SI. `app-shell.js` runs it, and `POST /api/si` answers from this site's own search and pages. No
model is called until D104 §4 is approved; the lazy model runtime these constraints describe is not
built.

## Budgets and the measured numbers

Lighthouse is **gated at ≥ 0.98 and targeted at 1.00**; a drop from 1.00 is investigated, not
waved through (constitution V). Per-page-class byte budgets: AGENTS.md names `size-limit` as the
enforcer, but **no size-limit config exists** — what is enforced is the per-bundle budget
(`build-live.mjs`) and the runtime-free check; the per-page-class `size-limit` wiring is not
built.

[`docs/measurements/latest.json`](../measurements/latest.json) is the current matrix: seven pages
(`/`, `/tag/{slug}`, a profile, `/tags`, `/daily/{date}`, `/stats`, `/about`), mobile and desktop,
three runs each, against the seeded corpus (100,000 sellers, 150,000 delivered slots, 32,286 claims
today across 2,000 tags). Every cell scores **100** on performance, accessibility, best practices,
SEO and agentic browsing, with **TBT 0 ms** and **CLS 0**, except `/daily/{date}` on mobile at
performance **99** (TBT 100 ms). Mobile LCP runs 951–1,329 ms; desktop 284–344 ms. On no page is
the LCP element the assistant panel.

Spec 001's measured baseline of the problem: the board shipped 30,321 B gzipped of hydration
runtime for markup with no interactive element — that is the cost the runtime-free split
removed.

## Sources

- [`apps/web/src/routes-runtime.ts`](../../apps/web/src/routes-runtime.ts), [`apps/web/tools/check-runtime-free.mjs`](../../apps/web/tools/check-runtime-free.mjs), [`apps/web/src/live/patcher.js`](../../apps/web/src/live/patcher.js), [`apps/web/tools/build-live.mjs`](../../apps/web/tools/build-live.mjs), [`apps/web/src/routes/tag/[slug].tsx`](../../apps/web/src/routes/tag/%5Bslug%5D.tsx) (D54 market segmentation)
- [`docs/measurements/latest.json`](../measurements/latest.json), [`tools/measure.mjs`](../../tools/measure.mjs)
- [`.specify/specs/001-static-routes-ship-no-hydration/spec.md`](../../.specify/specs/001-static-routes-ship-no-hydration/spec.md)
- [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — principles IV, V
