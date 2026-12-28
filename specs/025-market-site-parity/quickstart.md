# Quickstart — Feature 025, the market site's look, header and public pages

How to run, prove and deploy this feature. The spec is [spec.md](spec.md); the plan is
[plan.md](plan.md).

## Run it

```bash
cd apps/web
pnpm dev            # the shell, every section's sidebar, the new pages, with HMR
pnpm build          # the production bundle serve.mjs serves — required before the e2e suite
```

Pages this feature adds: `/sell`, `/sell/tags`, `/pricing`, `/manifesto`, `/start`
(`?as=buyer|seller|signin`), `/cookies`, `/dpa`, `/subprocessors`, `/security`. The header's four
destinations are Buy (`/?scope=all`), Sell, Pricing, Manifesto; the sidebar follows the section
(`src/shell/nav.ts`).

## Prove it

```bash
cd apps/web
pnpm typecheck && pnpm exec biome check . && pnpm exec vitest run

# The e2e suite wants its OWN, EXISTING database (the seed creates the schema, not the database)
# and a fresh production build (global-setup refuses a stale one).
docker exec ever-now-dev-pg psql -U ever_now -d postgres -c 'create database ever_now_e2e_025'
pnpm build
DATABASE_URL=postgres://ever_now:ever_now@localhost:55440/ever_now_e2e_025 \
E2E_DATABASE_URL=postgres://ever_now:ever_now@localhost:55440/ever_now_e2e_025 \
  pnpm exec playwright test e2e/shell.spec.ts e2e/a11y.spec.ts e2e/meta-pages.spec.ts \
    e2e/tags-page.spec.ts e2e/login.spec.ts
node tools/check-runtime-free.mjs
```

Two things to know:

- **The preflight and an e2e run share the development Postgres** (`max_connections = 100`), and
  `crates/auth/tests/login_rate_limit_race.rs` wants a ~60-connection pool. Run the two one after the
  other, and check `pg_stat_activity` for connections left by an old run.
- **The e2e database must exist.** "database … does not exist" is the seed finding no database, not a
  migration bug.

## Deploy-time gate — the root namespace

The feature reserves thirteen root names in all four copies of the table (`crates/core/src/handle.rs`,
`apps/web/src/reserved.ts`, `apps/web/serve.mjs`, the product's reserved-slug list). A migration that
adds a static route must fail on a handle collision (pages-and-ia.md), so before the
routes go live on stage and on production, run against THAT environment's database:

```sql
select handle from account
 where handle in ('sell','buy','pricing','manifesto','start','cookies','dpa',
                  'subprocessors','security','legal','terms','market','labs');
```

Expected: zero rows. A row is a seller who already owns one of these names; do not deploy over
them — the route would shadow their profile. Escalate with the handle.

## Measured budgets

| What | Budget | Measured |
|---|---|---|
| `entry-client-*.css` (app.css compiled; inlined by serve.mjs only under the ceiling) | ≤ 32,768 B | **31,578 B** (34,397 B without the route-level split) |
| `checkout-*.css` (the checkout block) | — | 2,371 B |
| `marketing-*.css` (glow, dotted grid and aurora, marketing pages only) | — | 1,204 B |
| `tags` / `index` / `profile` / `daily` route sheets | — | 1,796 / 4,392 / 1,136 / 431 B |
| `shell.js` gzipped | ≤ 1,024 B | 987 B (96%) |
| `live.js` gzipped | budgeted in `tools/build-live.mjs` | 1,931 B (94%) |
| `GeistSans-latin.woff2` / `GeistMono-latin.woff2` | — | 29,400 B / 23,128 B |
| Unit tests (`vitest run`) | all green | 323 passed |
| `pnpm typecheck` / `biome check` | clean | clean (biome: one warning in `e2e/gate-identity.spec.ts`) |
| e2e: shell, a11y (24 pages), meta-pages, tags-page, login, **start**, **phone-layout** | all green | **73 passed** (fresh db, production build) |

**What the e2e axe run cannot see.** The e2e axe run uses a desktop viewport, so phone-only defects pass
it: a link whose short label is `aria-hidden` and whose long label is `display:none` on a phone has no
accessible name (`link-name`), and 21px-tall links fail `target-size`, a mobile-only audit. The
`performance` job (`tools/measure.mjs`, Lighthouse 13.4.1) audits accessibility on mobile, and a local
Lighthouse run with the mobile default config and the accessibility category, against a production build,
reproduces it. When a label swaps by breakpoint, audit both breakpoints.

## Performance notes

- Every new page is served by the dev, stage and production images, with the API and SSE through the proxy.
  On a phone, `/sell` has one grid column and `scrollWidth == 390`.
- `/start` is runtime-free: while it hydrated, the `performance` run scored it 89–91 on mobile; runtime-free
  it scores 99 locally and the CI matrix passes (every cell ≥ 0.98).
- The CI matrix now includes `/sell`, `/pricing`, `/manifesto`, `/start` (`tools/measure.mjs`).
