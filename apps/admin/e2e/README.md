# Admin e2e

Real Chromium against a real stack: the Rust API on `127.0.0.1:8894`, this app's **production**
build served by `serve.mjs` on `127.0.0.1:8895`, and a database of its own.

```bash
pnpm --filter @ever-now/admin run e2e
pnpm --filter @ever-now/admin exec playwright test authority.spec.ts   # one file
pnpm --filter @ever-now/admin exec playwright show-trace test-results/<dir>/trace.zip
```

## What the setup does before a single test runs

- **Recreates `ever_now_admin_e2e`.** Several assertions here are about an EMPTY queue — "no appeals,
  and none can exist yet", "nothing is held" — and those are the ones carrying D76's and D85's
  meaning. Against a surviving database they would pass on the first run and fail on the second.
  It also cannot be done another way: `p_moderation.appeal` and `p_moderation.submission` refuse
  `DELETE` by trigger, deliberately, so there is no truncate to reach for.
- **Boots the API with `EVER_NOW_TOTP_KEY`.** Without it the whole `/v1/staff` router is never mounted
  and every path answers `404` — the deliberate closed door for a deployment that cannot verify a
  second factor. The setup probes `/v1/staff/me` and refuses to continue on a `404`, so that
  configuration mistake surfaces as one clear error rather than fifteen identical failures.
- **Refuses a stale build.** If `apps/admin/src` is newer than `dist/`, the suite stops. A stale
  build gives false reds on new work and — far worse — false greens on a fix, because the suite is
  still running the code from before the change and the passing run is read as proof of it.
- **No worker.** Nothing on this desk depends on deferred work, and a process nothing asserts is
  alive is how the web suite once lost twenty seconds per test to a dead one.

## What the specs are actually for

`login.spec.ts` — the door is **two steps**. The link alone produces a session that can do nothing;
a suite that only checked "sign-in works" would pass against a one-step door. Also: one verdict for
expired/used/never-issued, and a real `401` page rather than a soft 200.

`authority.spec.ts` — the gate, and **the one reason** it gives. Every refusal is paired with the
same page opening under the condition that admits it, because a suite of 403s on its own is equally
consistent with a desk that refuses everybody. The load-bearing case is *enrolment before
presentation*: told "you do not hold moderation.review", a holder goes and asks for a grant they
already have; told the truth, they enrol and it works.

`queues.spec.ts` — the two empty states that must not read as a quiet day. This stack has **no
screen configured**, so under strict hold nothing publishes at all; the desk has to say that beside
an empty queue (D85 §3). And the ledger-entry count around an appeal ruling, which is D76 §3 and
D97 §2 asserted rather than promised.

## Things that will bite you

- **The stack does not reset between tests, only between runs.** Every test mints its own account,
  which is what keeps them independent; the queues are global, which is why `workers: 1`.
- **Selectors must be scoped.** The desk repeats itself on purpose — the nav links to `/appeals`
  and so does the card, the refusal page names the capability in the alert *and* in the prose. Four
  of the first failures here were strict-mode violations against a page that was entirely correct.
  Prefer `getByRole("navigation", …)`, `getByRole("alert")`, `.empty`, `.verbatim`.
- **`connect()` in `helpers.ts` retries transport failures only.** Loopback `fetch` on this Windows
  host intermittently `ETIMEDOUT`s at connect under a suite opening many short-lived connections.
  A response of any status is returned untouched, so a real 403 still fails the test it belongs to.
- **TOTP is implemented twice on purpose.** `helpers.ts` computes codes independently of
  `crates/auth/src/totp.rs`. A test that used the code under test would agree with it however wrong
  both were.
