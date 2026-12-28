# Feature Specification: Live routes ship no hydration runtime

**Status**: Draft — awaiting approval (constitution principle VI). **Its two design questions are
settled by ruling (D64, D65).**

**Input**: Constitution principle V (measured performance, not intended performance); the
open Lighthouse point measured against the 100 000-row seeded corpus; rulings **D64**
(every page is real-time — hard requirement) and **D65** (the assistant renders eagerly, initialises
lazily).

> ## 🔴 Every route is live (D64)
>
> There are no static pages on Ever Now: a board showing a frozen number on a product whose premise
> is a live auction is not a fast page, it is a wrong one. The split this spec draws is
> **runtime-free vs framework-runtime**, and *every* route in both groups is live. On the client,
> live update is a requirement and its absence is a defect. **The page must still render and read
> correctly when the stream is down** — degrading to an explicit *"as of {time}"*, never to a stale
> number presented as current.

---

## The problem, measured

The tag board at `/tag/{slug}` is fully server-rendered. Every row, the heading, the title and the
canonical link are in the initial HTML — verified by `ssr-check.mjs`, which passes in both
directions. The page is readable, indexable and complete with JavaScript disabled.

It nevertheless ships the whole client runtime:

| Asset | Raw | Gzipped |
|---|---|---|
| `client-*.js` (Solid + Router + Meta) | 71 910 B | 23 450 B |
| `entry-client-*.js` | 13 818 B | 5 621 B |
| `_slug_-*.js` (the route component again, for hydration) | 2 565 B | 1 250 B |
| **Total** | **88 293 B** | **30 321 B** |

Those 30 KB exist to hydrate markup that has no interactive element in it. They are the difference
between the measured Lighthouse Performance **99** and the constitution's target of **100**, and
they are downloaded, parsed and executed by every visitor and every crawler on the product's most
distributed page.

**This is not a micro-optimisation.** The board is the page whose entire distribution model is
organic search, and it is the page a first-time visitor lands on. Its cost is paid on the worst
connection in the audience, once per visitor, forever.

## What this is NOT

**It is not "no JavaScript".** **D64** requires every page to update live: bid ticks, rank changes and
counters must move without a reload. The goal is therefore **not zero bytes** — it is **the smallest
thing that delivers the live update**, which is a few hundred bytes of DOM patching rather than 30 KB
of reactive runtime that re-derives markup the server already sent.

The distinction matters because "ship no JS" would quietly delete a product requirement, and a
performance win bought by removing a feature is not a win.

**And the 30 KB was never what made a page live.** It made the page *re-derivable on the client*,
which a read surface does not need, because the server already derived it. Dropping it removes a
cost, not a capability — which is the only reason story 1 and story 2 can both be true at once.

---

## User Scenarios & Testing *(mandatory)*

### User Story 1 — A visitor on a slow connection reads the board (Priority: P1)

Someone arrives at `/tag/marketing` from a search result, on a phone, on a poor connection.

**Why this priority**: it is the product's primary acquisition path, and the one where bytes convert
directly into bounces.

**Independent Test**: build, serve, and load the route with the network throttled to the Lighthouse
mobile profile against the seeded corpus.

**Acceptance Scenarios**:

1. **Given** the production build, **When** `/tag/{slug}` is requested, **Then** the HTML response
   references **no Solid runtime, no router and no hydration entry** — verified by asserting on the
   `<script src>` list in the response body, not by inspecting the build directory.
2. **Given** the same response, **When** JavaScript is fully disabled, **Then** every row, the
   heading, the `<title>`, the description and the canonical link are present and correct — the
   existing `ssr-check.mjs` guarantee must not regress.
3. **Given** Lighthouse mobile emulation against the 100 000-row corpus, **Then** Performance is
   **100**, and Accessibility, Best-practices and SEO remain **100**.

---

### User Story 2 — The board stays alive (Priority: P1)

A rank changes while someone is looking at the board. The number updates in place.

**Why this priority**: it is a constitution IV requirement, and it is the reason this feature ships
a patcher rather than nothing at all. Shipping story 1 without story 2 would trade a product
property for a score.

**Independent Test**: with the page open and the full runtime absent, publish a rank-change event
and assert the DOM changed without a reload.

**Acceptance Scenarios**:

1. **Given** a loaded board page, **When** a `rank.changed` event arrives for a visible handle,
   **Then** that row's amount and rank update **in place**, and **Cumulative Layout Shift stays 0** —
   every row already reserves its height, and the patcher must not change that.
2. **Given** the event stream is down or blocked, **When** the page loads, **Then** it renders and
   reads correctly, and any live value degrades to an honest "as of `{time}`" — never to a stale
   number presented as current.
3. **Given** an event arrives for a handle that is **not** on the visible page, **Then** nothing is
   inserted: the row cap (`ROWS = 50`) is a rendering invariant, and a live update must not grow the
   list past it.

---

### User Story 3 — A route that needs the framework still hydrates (Priority: P1)

The claim-rank flow, checkout and the dashboard need the full runtime because the **client sends**,
not merely receives.

**Why this priority**: the mechanism must be **per route**, not global. A change that made the whole
app non-interactive would be a regression disguised as an optimisation.

**Acceptance Scenarios**:

1. **Given** a route classified as needing the framework, **When** it is requested, **Then** the full
   client entry is present and the page hydrates normally.
2. **Given** a route with no explicit classification, **When** it is requested, **Then** it
   **hydrates** — the default is the safe direction. A route that silently lost its interactivity
   because someone forgot to classify it is a far worse failure than a route that ships bytes it did
   not need, so the opt-out is explicit and the fallback is correctness.
3. **Given** *any* route in **either** group, **When** it is requested, **Then** it is **live**
   (D64). Hydration decides *how* a page reacts to its own controls; it never decides whether the
   page's numbers move.

---

### User Story 4 — The assistant is there instantly and costs nothing until touched (Priority: P1)

**Ruled (D65).** The assistant sidebar is present on **every** page, for logged-out
visitors too, open by default — and its runtime does not load until someone interacts with it.

**Why P1**: this is the one thing that could have invalidated the whole feature. If the assistant
brings the framework to every page, the patcher saves nothing.

**Acceptance Scenarios**:

1. **Given** any route, **When** it is requested, **Then** the assistant **shell** — panel, header
   and a real `<textarea>` — is present **in the server-rendered HTML**, and no assistant runtime is
   referenced.
2. **Given** the loaded page, **When** the visitor focuses the input and types **before any runtime
   exists**, **Then** the characters appear natively and **no keystroke is lost**: the runtime
   attaches afterwards and **adopts the textarea's existing value**.
3. **Given** the assistant shell, **Then** **CLS remains 0** — the shell is server-rendered with its
   final geometry reserved. **Control**: inject the shell from JavaScript instead → the CLS check
   must go red. This is the scenario that decides the implementation.
4. **Given** Lighthouse on the board route, **Then** the reported **LCP element is board content**,
   not the assistant panel. A score alone does not catch this: the page can score 100 while measuring
   the wrong element.
5. **Given** a connection reporting `saveData` or `effectiveType` `2g`/`slow-2g`, **When** the page
   goes idle, **Then** the runtime is **not** prefetched. Spending a slow visitor's data on a widget
   they have not touched is the cost this design exists to avoid.

---

## Requirements

### Functional

- **FR-1** The document shell decides per request whether to emit the hydration scripts.
- **FR-2** Classification is **runtime-free-by-declaration**: a route omits the framework only if it
  appears in an explicit list. Anything unlisted hydrates (see Story 3 scenario 2). **The list says
  nothing about whether a route is live — every route is (D64).**
- **FR-3** A runtime-free route receives the live patcher instead: a standalone script with **no
  Solid dependency**, subscribing to the stream and patching by `data-handle`.
- **FR-4** The patcher is inert when the stream is unavailable, and never blocks first paint.
- **FR-5** Money is patched from the integer in `data-amount` and formatted for display only —
  the existing rule that money never crosses the wire as a float is unchanged.
- **FR-6** **Transport follows direction, not preference** (D64): **SSE** where the server only
  pushes (boards, counters, ranks, profile stats) — one-way, self-reconnecting, no upgrade
  handshake; **WebSocket** where the client also sends (bidding, the assistant, acting dashboards).
- **FR-7** **Values patch instantly; row *order* does not move under a pointer** (D64). Reordering
  animates, and while a pointer is over the list it defers and surfaces *"new order available"*. The
  number the reader is looking at is always current — but reordering rows under a finger mid-tap is
  a mis-click, and on a paid board a mis-click costs money.
- **FR-8** **The assistant shell is server-rendered on every route** with reserved geometry; its
  runtime loads **on interaction**, may be `prefetch`-ed (never executed) on idle, and is skipped
  entirely on `saveData` / `2g` connections (D65).

### Non-functional

- **NFR-1** The patcher's gzipped size has a budget of **2,304 B**, enforced in CI by
  `tools/build-live.mjs` alongside the existing page budgets; every other live bundle keeps its own.
  The figure carries D114's live "earned today" counter and page-aware ranks on the front page in
  the same script, rather than a second script on the page or a counter that is not live. A patcher
  that grows toward the runtime it replaces has failed its purpose.
- **NFR-2** Lighthouse Performance **100** on the board route, measured against the seeded corpus
  under mobile emulation. Measured, not asserted (principle V).
- **NFR-3** CLS remains **0** — including with the assistant shell present and under live updates.
- **NFR-4** **Fan-out is measured, not assumed** (D64). A live connection per visitor on the SEO
  surface is a different system from one on a dashboard: on a hot tag a naive broadcast is
  `O(viewers × bids)`. Per-topic channels **coalesce** to at most `N` updates/sec, sending latest
  state rather than every intermediate tick — nobody can read 40 ticks a second, so sending them is
  pure cost. Measured against the 100k corpus at a realistic concurrent-viewer count (D24).
- **NFR-5** **The LCP element on the board route is board content**, asserted by name rather than
  inferred from the score.

---

## Verification plan

Every claim below is checked by something that can fail, and each check has a known-good control —
principle VII's rule that an absence assertion without a dirty control is not a test.

| Claim | How it is verified | Its control (must fail) |
|---|---|---|
| No framework on runtime-free routes | Assert the served HTML's script list is empty of the client entry | Classify the board as needing the framework → the check must go red |
| SSR content intact | `ssr-check.mjs`, unchanged | Already verified in both directions |
| Patcher under budget | `size-limit` on the patcher chunk | Raise the budget artificially low → red |
| Performance 100 | `tools/measure.mjs`, mobile emulation, seeded corpus | Reported with the corpus size, never without |
| Live update works, CLS 0 | Drive an event; assert DOM changed and layout did not | Patch a row's height → CLS check must go red |
| **Every route is live** (D64) | Drive an event against each route; assert each patched | Omit one route from the patcher → red |
| **Stale is labelled, never silent** | Kill the stream; assert the page reads correctly and shows *"as of {time}"* | Leave the last value unlabelled → red |
| **Assistant shell is server-rendered** | Assert the `<textarea>` is in the HTML with JS disabled | Inject it from JS → CLS check goes red |
| **No keystroke lost** | Type before the runtime loads; assert the value survives attach | Re-create the input on attach → red |
| **LCP is board content** | Read the LCP element from the Lighthouse report by name | Let the assistant win LCP → red, even at score 100 |
| **Fan-out holds** (NFR-4) | Load test at a realistic viewer count against the 100k corpus | Remove coalescing → the update rate must exceed the budget |

---

## What is built

| | |
|---|---|
| ✅ **The patcher** | `apps/web/src/live/patcher.js` — authored with its reasoning at 7,925 B, shipped minified at **932 B gzipped, well inside NFR-1's budget**. The budget is *enforced* by `tools/build-live.mjs`, which fails the build over it, and preflight runs it |
| ✅ **Its tests** | Ten, on a real DOM (Vitest 4 + happy-dom, the ruled test stack). Only the *transport* is faked, using the frame shape `crates/api/tests/http.rs` verified on the wire |
| ✅ **Control-verified** | Removing the pointer guard fails exactly the deferral test; allowing unknown-handle inserts fails exactly the row-cap test. Each breaks one test, and the right one |
| ✅ **Story 2 · scenario 1** | An event for a handle not on the page inserts nothing |
| ✅ **Story 2 · scenario 2** | Stream down → the list carries `data-stale-since`, so a value is labelled rather than presented as current |
| ✅ **FR-5, FR-7** | Money patched from the integer, formatted by splitting digits — never divided. Order defers under a pointer behind a *"new order available"* affordance |
| ⏳ **FR-1, FR-2** | **The shell still emits hydration scripts unconditionally.** The runtime-free route list does not exist yet, so the board currently ships *both* the patcher and the Solid runtime. **The 30 KB this spec is about has not actually been removed yet** — the patcher is in place to replace it, and the shell change is the next step |
| ⏳ **NFR-2** | Performance 100 cannot be claimed until FR-1 lands, for the same reason |

> **One honest note on the CLS claim.** The *"new order available"* affordance is appended inside a
> positioned wrapper and absolutely positioned over the list, so it displaces nothing. **happy-dom
> has no layout engine**, so the unit tests cannot prove zero shift — that assertion belongs to
> `tools/measure.mjs`, and it is not yet asserted there. The structure is right; the measurement is
> outstanding, and saying so is cheaper than discovering it in a Lighthouse run.

---

## Rulings that settle the design

1. **Which routes hydrate — D64.** **There are no static pages**: every route is live. The split
   is *runtime-free vs framework-runtime*, a technical question about whether the **client sends**,
   not a product statement.
2. **The assistant and the patcher — D65.** "Loads" means two things. The **shell** is
   server-rendered (so it is instantly there, and CLS stays 0); the **runtime** loads on
   interaction. The measurement above assumes exactly this.

*Both answers are recorded in full, with their consequences and the risks they carry, in the
decision log under **D64** and **D65**.*

## Still open, raised by these rulings

- **Mobile "open by default"** — a persistent left sidebar does not fit a 375 px viewport beside a
  board. Recommendation: a docked bar that expands on tap; the shell stays server-rendered either
  way, so CLS 0 and the eager/lazy split are unaffected. **Decision, still open.**
