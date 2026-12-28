# Payment page script inventory

> **PCI DSS 6.4.3 and 11.6.1 — the documented obligations (D83 §1).** 6.4.3 requires that every
> script on a payment page is *authorised*, that its *integrity* is assured, and that an
> *inventory* with a written justification is maintained. 11.6.1 requires a mechanism that detects
> unauthorised change to the payment page as received by the consumer browser.
>
> This file is the inventory. It is deliberately short, because the pages are deliberately small.
>
> **The SAQ level is not asserted here.** D83 says it is confirmed with Stripe and the acquirer,
> and nothing in this document claims otherwise. Payments run in Stripe **TEST** mode until D81's
> gate lifts, so this describes a control that is in place before it is needed — which is the only
> order in which it is worth anything.

## 1. Which pages are payment pages

Four route shapes, decided in one place: `isPaymentPage()` in `apps/web/serve.mjs`.

| page | route | why it is in the set |
|---|---|---|
| seller market | `/@{handle}` | the bid sheet mounts the Payment Element |
| claim | `/claim` | rank is bought here |
| activation | `/activate` | D93's Account Activation SKU |
| payment return | `/pay/return` | reached by a redirecting method or the hosted fallback |

`/@{handle}` is matched through the same reserved-name table the markdown routes use, so `/dashboard`
and `/login` are **not** in the set — which is correct twice over: they hydrate, and a hydrating
page may not host card entry (§3).

The seller market is in the set **even on deployments that mount no payment sheet**. `serve.mjs`
cannot see that setting — it lives on the API — and a policy that is sometimes absent is a policy
nobody can test. A header on a page that turned out not to need it costs nothing; the reverse is a
card box with no policy at all.

## 2. The inventory

Every script that may execute on a payment page, and why it is there.

| script | origin | integrity | justification |
|---|---|---|---|
| `/checkout.js` | first-party | built from `apps/web/src/live/checkout.js` by `apps/web/tools/build-checkout.mjs`, served from our own origin under `script-src 'self'` | the checkout state machine: prepares the payment, mounts the Element, polls the outcome |
| `/market.js` | first-party (seller market only) | built from `apps/web/src/live/market.js` by `apps/web/tools/build-market.mjs`, same origin | live board patching and the bid form that opens the sheet |
| the theme script | first-party, **inline** | per-request CSP nonce (`apps/web/src/csp.ts`) | sets the dark class before first paint; an external file cannot beat the paint |
| the JSON-LD block (the seller page, **both** its 200 branches) | first-party, **inline** | per-request CSP nonce | `application/ld+json` structured data (D73), built by `apps/web/src/profile/jsonld.ts` from the same projection the card and the market panel render. Data, not behaviour — but a browser still evaluates it against `script-src` |
| `https://js.stripe.com/v3/` | **Stripe** | none available — Stripe does not publish an SRI hash for `v3`, and pinning one would break the moment they ship a fix | the card fields. It is loaded **on first `start()` only**, never on page load, so a visitor who never opens a payment sheet never fetches it |

`/live.js` — the board patcher every other page loads — is **not** on these pages. They are not
boards.

### The one un-pinned script, stated plainly

`js.stripe.com/v3/` is third-party code that changes without our knowledge, and Stripe requires it
to be loaded from their origin rather than self-hosted (self-hosting it is a violation of their
integration terms and would break PCI SAQ A eligibility besides). SRI is not offered. **The
compensating control is the CSP host pin**: `script-src` names that origin and no other, so the
only third-party script that can run on a payment page is the one from the party we have chosen to
trust with card data anyway.

## 3. Why the policy can refuse inline script at all

`script-src` on these pages carries **no `'unsafe-inline'`**. That is only possible because the
four pages are **runtime-free** (`apps/web/src/routes-runtime.ts`): they ship no framework
bootstrap and no hydration blob, so there is no framework-generated inline script to authorise.

The two inline scripts that do survive — the theme script and the JSON-LD block — carry a
**per-request nonce**, minted in `serve.mjs`, placed in the response's own policy, and forwarded to
the renderer on a request header that is set last so a client cannot supply its own.

Being runtime-free removes the *framework's* inline scripts, not the document's: those two inline
scripts are in the shell and in the route, not in the runtime. A hash is the alternative and is
rejected — it breaks silently the first time somebody edits the theme script's whitespace, and a payment page
whose theme script is quietly blocked looks like a CSS bug.

**Consequence for anyone changing these pages:** moving one of them to the hydrating side of
`routes-runtime.ts` would silently force `'unsafe-inline'` back. The classification test
(`routes-runtime.test.ts`) fails first, on purpose.

## 4. The policy, as served

Set by `paymentPolicy()` in `apps/web/serve.mjs`:

```
frame-ancestors 'none';
base-uri 'none';
object-src 'none';
script-src 'self' 'nonce-<per request>' https://js.stripe.com;
frame-src https://js.stripe.com https://hooks.stripe.com;
form-action 'self' https://checkout.stripe.com
```

It is **additive**: there is no `default-src`, so it only narrows directives that would otherwise be
unset and cannot break an image, a font or a fetch that works on the same markup elsewhere.
`frame-ancestors 'none'` is carried forward from the origin-wide denial, so the Stripe hosts do not
relax the framing boundary — asserted in `apps/web/e2e/framing.spec.ts`, which lists these pages
beside every other page and additionally has a control: an ordinary page must carry
*only* the origin-wide denial, so the payment assertions are reading a policy chosen for these
pages rather than one sent everywhere.

### Verified against real Stripe

The policy above is exercised by a browser that loads Stripe's script, mounted the
Payment Element, types `4242 4242 4242 4242` into Stripe's own iframe and confirms a real
test-mode payment: `apps/web/e2e/checkout/element-bid.spec.ts`. That spec collects every
`securitypolicyviolation` the document fires and asserts the list is **empty** — and then, because
an empty list is also what a listener that never fires produces, appends a script from a host the
policy does not name and requires the collector to notice it. Both halves hold.

So `script-src` and `frame-src` as written are sufficient for the real Element, and the pin is
doing its job rather than being permissive enough not to matter.

One fact about `frame-src`: Stripe's card frame itself nests further frames
(`m.stripe.network`, `b.stripecdn.com`, an hCaptcha challenge). Those are **not** governed by this
policy — CSP applies per document, and those are children of Stripe's own cross-origin document —
so naming `js.stripe.com` and `hooks.stripe.com` is both necessary and enough. A future reviewer
who sees those hosts in a frame list should not add them here.

### What is deliberately NOT in the policy, and why

`connect-src` and `img-src`. Stripe.js talks to a set of hosts wider than its documentation lists
(fraud and telemetry endpoints among them), and a wrong enumeration does not degrade gracefully —
it stops the card box loading, on a page where that failure is invisible until a buyer meets it.

**Still open, and testable.** The end-to-end run above would catch a wrong host — a blocked Stripe
request shows up as a failing assertion rather than as a support ticket — so enumerating them is
not an unverified trade. It is a separate change: the hosts must be read off a real run's network log rather than off Stripe's documentation, and the same
spec re-run to prove nothing broke.

### `form-action` may name a host the account does not use

`form-action` lists `https://checkout.stripe.com`. A Stripe account can serve hosted Checkout from
its **own domain** (a CNAME onto `hosted-checkout.stripecdn.com`), and the end-to-end run prints the
host it was sent to on every run (`apps/web/e2e/checkout/hosted-fallback.spec.ts`). Nothing breaks: the fallback is
a `location.href` navigation, which `form-action` does not govern, so the directive is inert rather
than wrong. But it is a line that authorises somewhere we never send anyone, and if a form submit
is ever introduced on that path it would be refused. Either widen it to the account's real
Checkout domain or drop the third-party host; do not leave it as a directive nobody has checked.

## 5. Change detection (11.6.1)

Two mechanisms, and one that is named rather than claimed:

1. **The CSP itself.** An injected inline script is refused, and a script from any origin other
   than our own or `js.stripe.com` is refused. This is the control that actually stops the attack.
2. **The build gates.** `/checkout.js` and `/market.js` are generated from tracked sources by
   tracked build scripts with enforced byte budgets, and both are rebuilt in `pnpm test` — a
   change to what ships is a change to a file in the repository, not to a file on a server.
3. **Not claimed:** a runtime tamper-detection endpoint (CSP `report-to` / `report-uri`, or a
   client-side integrity beacon) that would report change *as received by the consumer browser*.
   That is 11.6.1's literal wording and this does not do it. It is not built, and is listed here so
   the gap is on the record rather than papered over.

## 6. What a reviewer should check when these pages change

- Did a payment route move off the runtime-free list? (`routes-runtime.test.ts` must fail first.)
- Did a new `<script>` appear on any of the four pages? If inline, it needs `cspNonce()`; if
  external, it needs a row in §2 and an origin in `script-src`.
- Did `CSP_NONCE_HEADER` change in one of its two homes (`apps/web/src/csp.ts`,
  `apps/web/serve.mjs`) and not the other? They must move together — they are a deliberate copy
  because `serve.mjs` is plain Node and cannot import TypeScript.
- Does `apps/web/e2e/framing.spec.ts` still pass, including its control?
