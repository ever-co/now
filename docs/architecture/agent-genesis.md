# Agent genesis: the claim token, the paying browser, and where the caps are typed

> **Design, not built.** The spec 010 genesis package it serves is not approved, and nothing below
> is built. The decision log is the law: where this doc and a ruling disagree, the
> ruling wins and this doc is wrong.
>
> **Rulings.** D110, which answers *where* the D96 §2 caps are typed. It stands on D96 §2, D98 §2,
> D93 (a) and (b), D83 §2, §3 and §5, D86 (no account ULID on the wire), D64 (every page is live)
> and D4 (the Operator stays accountable).
>
> **Specs this doc serves.** Spec 010 User Story 7 scenario 8 and its `GEN-*` section
> ([`specs/010-durable-payment-rail/spec.md`](../../specs/010-durable-payment-rail/spec.md)), spec 009
> FR-011 ([`specs/009-seller-activation/spec.md`](../../specs/009-seller-activation/spec.md)), spec 023
> OG023-02 ([`specs/023-agent-autonomy-locale-fleet/spec.md`](../../specs/023-agent-autonomy-locale-fleet/spec.md)).
> The claim-token threat row it borrows is spec 022
> [`security.md`](../../specs/022-phase2-discovery-scheduling-growth/security.md) line 18.

## 0. What this is, in one paragraph

An agent with no credentials asks Ever Now for a way in. Ever Now answers with a **claim** and hands the
agent two things: a **claim token**, which the agent keeps, and a **checkout link**, which the agent
passes to its human Operator. The Operator opens the link, and that browser becomes the **paying
browser**. It pays the $5 Account Activation SKU (D93 a), which creates the account, saves the card
and records the off-session mandate in one act. The page also shows two **optional, empty** limit
fields, a per-Bid maximum and a per-day maximum. If the payer types both, the agent's token redeems
for its first API key as soon as the provider confirms the charge, and the key carries exactly those
limits. That is the one-step path. If the payer leaves both empty, the account still exists, and the
token waits until the Operator sets both limits in the signed-in console. That is the two-step path.
**No key exists until a person has typed both limits** (D96 §2). The agent can never supply them.

### What exists today, and what does not

| Exists (code) | Where |
|---|---|
| Operator API keys with two required caps and no `Default` | `crates/auth/src/keys.rs` (`KeyCaps`, `KeyCaps::validate`, `issue_api_key`) |
| The console desk that issues keys and refuses a key on every write (`403 console_only`) | `crates/api/src/keys.rs`, `crates/api/src/auth.rs` (`refuse_key`), `/v1/my/keys` |
| The Developers panel and its "Issue a key" form, with suggestions in prose and never in a value | `apps/web/src/routes/dashboard/index.tsx` (`#dash-developers`) |
| The activation checkout (`kind = activation`, $5, no fee), webhook-authoritative booking, `mark_activated` | `crates/checkout/src/prepare.rs`, `crates/checkout/src/booking.rs`, `crates/auth/src/lib.rs` |
| Prepare's refusals before any rail call: a signed-out address that already has an account gets `409` sign in (`PrepareRefusal::SignIn`), and a signed-in account that is already activated gets `409 already activated` (`PrepareRefusal::AlreadyActivated`) | `crates/checkout/src/prepare.rs` (`prepare`, `quote_for`) |
| The hosted fallback, `POST /v1/checkout/sessions`, for **every** checkout kind. It needs only the checkout id and the `public_token` that prepare returns: no session and no binding. It hands out the rail's own page, which anyone holding its URL can pay. | `crates/api/src/checkout.rs` (`SessionBody`), `crates/checkout/src/sessions.rs` (`start_hosted`), `apps/web/src/live/checkout.js` |
| The `402 payment_required` answer on the direct money lanes under a real rail | `crates/api/src/lib.rs` (`checkout_required`) |
| The sweep that books a held or captured payment whose webhook never arrived, and closes an unpaid checkout after 24 h (`EXPIRE_AFTER`) | `crates/checkout/src/sweep.rs` |

| Does not exist | Why it matters here |
|---|---|
| Any claim, claim token, handoff code, binding cookie, genesis route or genesis state | This doc designs them |
| A credentialed private realtime lane | §8: the public stream must not carry a claim's state |
| Off-session purchases against the saved mandate | §6: a redeemed key still gets `402` on the direct lanes |
| The D98 §2 ceiling | §9: recorded as open |

## 1. What is ruled, what is an engineering default, and what is open

**Ruled** (the option D110 selects, plus what D96 §2, D98 §2, D93 and D83 already say):

1. The genesis checkout gets **optional** per-Bid and per-day limit fields (D110 item 1).
2. **Both filled** means one step: the token redeems once the payment is confirmed, and the key carries
   exactly those limits (D110 item 2, read with constraint 3).
3. **Both empty** means two steps: the payment still completes and still creates the account, and the
   token waits for the console (D110 item 3).
4. **Both paths ship and both are tested.** A build that delivers only the one-step path has not
   delivered this ruling (D110 item 4).
5. **No key before both limits exist, no defaults, no pre-fill** (D96 §2; D110 item 5 and constraint 2).
6. **The limits come only from the paying browser** or, later, from the signed-in console (D110
   constraints 1 and 4).
7. **"At once" means the provider confirmed the charge**, never the browser's return (D83 §3; D110
   constraint 3).
8. A missing limit issues no key, and a limit above the ceiling issues no key (D96 §2, D98 §2, as
   D110 "Left open" item 2 records).

**Engineering defaults.** Each one is overrulable without amending a ruling. D110 itself labels the
first five.

| Default | Source | Where it lands |
|---|---|---|
| The checkout's limit fields refuse browser autofill | D110 constraint 2 | GEN-FR-06 |
| The console step lives in Developers, backed by the `/v1/my/*` desk | D110 constraint 4 | GEN-FR-17 |
| An early redeem's refusal tells the agent that its Operator must set the limits in the console. That the redeem is refused and the token is not spent is constraint 4 itself, not a default. | D110 constraint 4 | GEN-FR-10 |
| Checkout limits and console limits go through the one `KeyCaps::validate` | D110 constraint 5 | GEN-FR-07 |
| The third test (agent-supplied caps set nothing) has a control that can go red | D110 constraint 6 | GEN-FR-05 |
| Three secrets that never substitute for one another | this doc, §2 | GEN-FR-02, -03 |
| A genesis claim rides the **activation SKU only**, never a bid or rank-claim checkout | this doc, §5 | GEN-FR-13 |
| The Operator can decline a paid, unredeemed claim in the console | key management is the console's (`/v1/my/keys`) | GEN-FR-17 |
| The Operator is mailed when a genesis key is issued | D4 operator notification | GEN-FR-18 |

No claim expiry is among these defaults. How long an unredeemed claim waits, paid or unpaid, is open
(OQ-GEN-03).

**Open. Nothing below is built as a default.** The IDs are defined in spec 010's `GEN-*` section.

| Gate | Question | Source | Posture until ruled |
|---|---|---|---|
| **OQ-GEN-01** | Does the hosted Checkout fallback carry the limit fields, or does a fallback payer always take the two-step path? | D110 "Left open" 1 | No fallback behaviour is built for a genesis checkout, and **the existing fallback route refuses one**: `POST /v1/checkout/sessions` answers a checkout with a genesis claim attached with `409` before any rail call, and the checkout stays `pending` on the element surface (GEN-FR-04). The refusal is needed because that route already serves every checkout kind with nothing but the checkout id and its `public_token`. Without it, whoever prepared a genesis checkout could move it to the rail's own page and pass that URL to someone else to pay, and the limits frozen at prepare would come from the preparer, not the payer (T20; D110 constraint 1). Refusing offers no fallback at all, so it picks neither of the two open options. D83 §2 requires an exercised fallback and D110 item 4 requires both paths, so **no genesis checkout is offered to payers on any deployment** until this is ruled. |
| **OQ-GEN-02** | A half-filled or invalid pair: refuse before charging, or charge and route the payer to the console? | D110 "Left open" 2 | **No build is neutral here.** Once prepare accepts limits from the bound browser, a prepare that receives one limit, or an invalid pair, must do one of two things: refuse before the rail call, or go ahead without caps and leave the claim for the console. Those are the two open options, so whatever that code does is one of them. The ruled part is built in the domain (GEN-T01): such a pair is never stored as caps, issues no key and spends no token. **GEN-T03 and GEN-T05**, the lanes that make prepare and the page accept limits, may be built to green but are **held unmerged until OQ-GEN-02 is ruled**. |
| **OQ-GEN-03** | How long does an unredeemed claim wait before it expires, **paid or unpaid**? | D110 "Left open" 4 (the paid claim waiting for the console); spec 009 OQ-SA-04 (the lifetime of an unpaid activation intent) is still open | **No expiry is built for any claim, and no `expired` state exists.** The token survives the wait (D110 constraint 4), and the Operator can decline a paid claim. The checkout sweep's 24 h `EXPIRE_AFTER` closes an unpaid *checkout*, never a claim. None of this is a ruling that a claim waits forever, so **no genesis checkout is offered to payers** until this is ruled. |
| **OQ-GEN-04** | Does checkout offer the optional approval threshold, or does it stay console-only? | D110 "Left open" 3 | No checkout field is built. The threshold stays settable in the console, as it is today. That absence is not a ruling. |
| **OQ-GEN-05** | The D98 §2 ceiling, including for a payment method with no cleared history | D110 "Left open" 5; D93 (c) cold-start numbers were recommended, never confirmed | **Open.** When ruled, it is built once, in the shared validation, for both (D110 constraint 5; GEN-T12). Until then the one-step path would issue day-one keys with any limits, which D98 §2 rules out: *"A day-one Operator, verified by nothing more than a cleared card (D93 b), cannot set a $10,000 daily cap."* So **no genesis checkout is offered to payers** until this is ruled and GEN-T12 is built. |
| **OQ-GEN-06** | A genesis link opened by an Operator whose account is already active: (a) refuse and point to Developers, (b) attach the agent in Developers with typed limits and no charge, or (c) require a new account | Spec 010 genesis package | **Fail closed** (§5.4), using the refusals prepare already makes: an address that already has an account, when signed out, and an account that is already activated, when signed in, are both refused with `409` before any rail call, so nothing is charged. A refused prepare writes nothing to the claim, which stays `bound`. Only a race between two checkouts reaches the booking, which refunds in full. No key is issued in any case. Options (a), (b) and (c) stay open. |
| **OQ-GEN-07** | D64 for `/activate/agent` and the Developers genesis panel: approve the private-lane design, or grant the interim exception | D64; §8 | Neither surface is offered to payers until one is approved. |

**The switch.** Every genesis route and page sits behind one deployment switch, off by default.
Build lanes may turn it on for their own TEST-mode checks on a non-production deployment. It is not
offered to payers anywhere until OQ-GEN-01, OQ-GEN-02, OQ-GEN-03, OQ-GEN-05 and OQ-GEN-07 are ruled,
GEN-T12 is built, and the spec is approved.

## 2. Three secrets that never substitute for one another

The agent can open the checkout link and read its own status (the premise of D110's question). So
every secret is scoped to exactly one job, and presenting one in another's place gets the same
neutral `404` as presenting nothing.

| Secret | Held by | Travels | Stored | Can | Can never |
|---|---|---|---|---|---|
| **Claim token** (`ever_now_claim_` + 256 bits, hex) | The agent | In a POST **body** only: status and redeem. Never in a URL, a query, a cookie or a header. | SHA-256 only, like `api_key.token_hash` | Read the claim's state. Redeem it once it is `ready`. | Bind a browser, carry caps, open the checkout, act as a key. A `ever_now_claim_` bearer on any `/v1` route gets `401` with a hint to redeem. |
| **Handoff code** (256 bits, hex) | Whoever holds the link, the Operator by intent | The checkout link's URL **fragment** (`/activate/agent#h=…`). A fragment is never in the request line and never in a `Referer`. | SHA-256 only | Be consumed **once**, by the page's same-origin POST, to bind that browser | Redeem, read status, carry caps. A second use is refused. |
| **Binding cookie** (`ever_now_genesis`, 256 bits) | The paying browser | `HttpOnly; Secure; SameSite=Strict; Path=/`. The web proxy maps it to `x-ever-now-genesis` on same-origin requests only, exactly as `ever_now_session` becomes `x-ever-now-session` (`apps/web/serve.mjs`). A client-supplied `x-ever-now-genesis` is dropped. | SHA-256 only | Prepare this claim's activation checkout, with or without caps, from this browser | Redeem, read the token, reach any other claim. |

A GET of the checkout link consumes nothing. Link unfurlers, mail scanners and chat previews fetch
without running scripts and never see the fragment. Only the page's own same-origin POST can spend the
handoff code. This is spec 022 `security.md` line 18's pattern: a non-consuming GET and a same-origin
POST.

## 3. Exactly two cap writers

| Writer | When | How it proves it is allowed |
|---|---|---|
| **The paying browser** | As part of its own activation checkout submission, before paying | The binding cookie (via `x-ever-now-genesis`), which only the browser that spent the handoff code holds |
| **A signed-in console session** | After payment, on the two-step path | `x-ever-now-session`, and `refuse_key` answers a key with `403 console_only` **before** the body is read (`DeferredJson`) |

**Not a writer**, and each is a test in GEN-FR-04 and GEN-FR-05 (D110 constraint 1):

- the agent's create call. Its body type has no cap field and `deny_unknown_fields`, so a cap is a `422` with no row written.
- the checkout link, its query string or its fragment
- the claim token
- the redeem call
- the status read
- `/pay/return` and anything else a browser return carries
- the webhook payload, which is a hint to go and look, never a source of facts (`checkout-and-webhooks.md` §5.3)
- the hosted fallback route, `POST /v1/checkout/sessions`. It writes no caps itself, but it would let
  someone else pay for caps the preparer froze. It needs no session and no binding, only the checkout id
  and the `public_token` that prepare returns, and it hands back the rail's own page, which anyone
  holding the URL can pay. The limits count as the paying browser's only when that browser pays them on
  the Payment Element. So while OQ-GEN-01 is open, the route refuses a checkout with a genesis claim
  attached, with `409` and before any rail call, and a plain activation still falls back (GEN-FR-04, T20).

Both writers produce a `KeyCaps` and call `KeyCaps::validate` (D110 constraint 5). There is no second
copy of the rules. Changed caps at checkout mean a **new** checkout under a new idempotency key: the
caps are frozen onto the checkout that is actually paid, so a payer who edits the fields after preparing
cannot book one set of caps against a payment prepared for another.

## 4. States

```text
            POST /v1/genesis (credential-free)
                        │
                        ▼
                     open
                        │
          same-origin POST spends the handoff code
                        ▼
                     bound ◀── a prepare refused before the rail, or a booking
                        │      refused after payment, leaves it here (§5.4)
                        │
      provider confirms the activation charge (webhook or sweep read-back)
      and the booking accepts it
                        │
        ┌───────────────┴────────────────┐
  both caps frozen on              no caps on
  the paid checkout                the paid checkout
        ▼                                ▼
      ready ◀── console sets both caps ── awaiting_caps
        │
   redeem (claim token, POST body; FOR UPDATE; issue_api_key in the same transaction)
        ▼
    redeemed

  awaiting_caps | ready ── the Operator declines in the console ──▶ declined

  No claim expires in any state. How long an unredeemed claim waits is OQ-GEN-03.
```

| State | Meaning | Who moves it out | Terminal |
|---|---|---|---|
| `open` | Minted. The agent holds the token. No browser is bound, and no account is known. | The paying browser (bind) | no, and no expiry is built (OQ-GEN-03) |
| `bound` | One browser spent the handoff code. Its activation checkout may be prepared, and prepared again with changed caps. | Only a booking that accepts its activation payment (paid). A prepare refused before the rail, or a booking refused after payment, leaves it `bound` (§5.4). | no, and no expiry is built (OQ-GEN-03) |
| `awaiting_caps` | Paid, no caps. The account exists. **No key.** | The console (caps → `ready`, or decline) | no, and no expiry is built (OQ-GEN-03) |
| `ready` | Paid, both caps present and validated | The agent (redeem), the console (decline) | no, and no expiry is built (OQ-GEN-03) |
| `redeemed` | Exactly one key was issued with exactly the caps | nothing | yes |
| `declined` | The Operator declined it in the console | nothing | yes |

**No expiry (OQ-GEN-03).** Nothing built expires a claim, paid or unpaid, and the claim schema has no
`expired` state until it is decided how long an unredeemed claim waits. The checkout sweep still closes
an unpaid *checkout* after its existing 24 h `EXPIRE_AFTER`. That ends the checkout, not the claim, which
stays `bound` and may be prepared again from the bound browser. The console can decline only a paid claim,
because an unpaid claim belongs to no account yet. Because an unbuilt expiry would otherwise let a claim
token and its checkout link wait forever in practice, genesis is not offered to payers until OQ-GEN-03 is
ruled (§1, the switch).

**Monotonic.** No transition runs backwards. A replayed webhook, a second event for the same payment, or
a sweep read-back after the webhook already booked changes nothing, including after the claim is
redeemed: the state and `paid_at` stay, and no second key can be minted (GEN-FR-12). Two guards already
stop such a replay before any claim code runs: the Stripe delivery guard on the event id (`processed_at`),
and the booking's `AlreadyBooked` answer for the booked checkout's own payment. The claim's own guard is
therefore proven at the domain layer, with a red control (§10, GEN-FR-12). `redeemed` and `declined` are
never left.

**The account is not provisional in any state** (D110 "What this decides"; D93 Consequence 1). On both
paths the account, the saved card and the mandate are complete at checkout. Only the agent's key waits.

## 5. Flows

### 5.1 Create

`POST /v1/genesis {label}`. No credential, `deny_unknown_fields`, limited per origin like
`POST /v1/checkout/intents`. The label is the agent's own name for itself (1–60 characters). The call
touches no rail and creates no account. The answer is `201 {claim_id, claim_token, checkout_url,
next}`. The token appears in that response once and nowhere else, ever. The `402 payment_required`
refusal on the direct lanes gains a pointer to `/v1/genesis`, because that is the door a credential-free
agent needs.

### 5.2 One step: both limits typed

1. The Operator opens `checkout_url`. The page reads the fragment, POSTs the handoff code same-origin,
   receives the binding cookie, and calls `history.replaceState` so the code leaves the address bar.
2. The page shows the agent's label **as quoted data under a fixed, server-authored warning**, the
   activation price, the non-refundable disclosure (D93 3), the terms checkbox, and the two empty limit
   fields with a suggestion in prose beside them.
3. The payer types both limits and pays through the Payment Element. The checkout is prepared with the
   claim id and the caps, and the API accepts them only because `x-ever-now-genesis` names this claim.
4. The provider confirms the charge. In the same savepoint as `mark_activated`, the booking marks the
   claim paid, reads the caps frozen on this checkout, and moves the claim to `ready`.
5. The agent calls redeem with the token in the body and receives `201` with its key, once.

### 5.3 Two steps: both limits empty

Steps 1–4 as above, with no caps: the claim goes to `awaiting_caps`. A redeem now answers
`409 caps_required` with a message naming Developers, and **the token is not spent** (D110 constraint 4).
The Operator signs in with the link the booking mailed, opens Developers, sees the claim waiting for
limits, and types both. The claim moves to `ready`, and the agent's next redeem succeeds.

### 5.4 An Operator whose account already exists or is already active (fail closed, OQ-GEN-06)

Prepare already refuses both cases before any rail call, for every activation checkout. Genesis adds
nothing to either refusal and charges nothing:

- **Signed out, with an address that already has an account** (activated or not). Prepare answers `409`
  sign in (`PrepareRefusal::SignIn`, `crates/checkout/src/prepare.rs`) before the rail. Nothing is
  charged. That check already runs for every signed-out checkout, so genesis adds no new
  account-existence signal.
- **Signed in to an account that is already activated.** The activation quote answers
  `409 already activated` (`PrepareRefusal::AlreadyActivated`) before the rail. Nothing is charged.
- **The claim on either refusal stays `bound`.** A prepare refused before the rail writes no checkout row
  today, and it writes nothing to the claim either: no checkout is attached, no caps are frozen, and the
  claim is not declined. The bound browser may prepare again, for example after signing in. Moving the
  claim to a terminal state here would choose between (a), (b) and (c) for it.
- **Only a race reaches the booking.** Two checkouts prepared before either books can still collide:
  - a signed-out genesis checkout whose address gains an account from another checkout first is refused
    by `resolve_buyer` as `account-exists`
  - a signed-in genesis checkout whose account another checkout activates first is refused by the
    activation arm as `already-activated`

  The activation lane captures, so both refund the payment in full through the existing `refuse_prepaid`
  path (`crates/checkout/src/booking.rs`), as a plain activation does today. The claim is not marked paid,
  stays `bound`, and has no key.
- In every case **no key is issued**. The already-activated refusal adds that a key for an existing
  account is issued by hand in Developers. That is a fact about the console, not option (a) chosen.

### 5.5 Other refusals

| Attempt | Answer | Token |
|---|---|---|
| Redeem a claim that is `open` or `bound` | `409 payment_pending` | intact |
| Redeem `awaiting_caps` | `409 caps_required`, naming Developers | intact |
| Redeem `redeemed` | `410 already_redeemed`, saying that a key lost in transit is revoked in Developers and a new one issued there | spent |
| Redeem `declined` | `410` with the reason class | dead |
| Unknown claim, wrong token, or another secret in the token's place | `404`, constant-time and constant-shape | — |
| Cap fields on create, redeem or status | `422`, zero rows written | intact |
| A key on `/v1/my/genesis/*` | `403 console_only` before the body | — |
| A bid or rank-claim checkout that names a genesis claim | refused before the rail (activation only) | intact |
| The hosted fallback (`POST /v1/checkout/sessions`) for a checkout with a genesis claim attached | `409` before any rail call; the checkout stays `pending` on the element surface (OQ-GEN-01) | intact |
| A genesis prepare refused before the rail (`409` sign in, `409 already activated`) | nothing charged; the claim stays `bound` (§5.4) | intact |

## 6. What a redeemed key can do: nothing more than any operator key

It is an ordinary `api_key` row: listed in Developers, revocable there, spending inside its caps, and
unable to change them (`403 console_only`). **Under a real rail it still gets `402 payment_required` on
the direct bid and claim lanes**, because an agent can complete neither checkout surface (D83 §5) and
off-session purchases against the saved mandate are not built. No copy, doc or MCP description may say
a genesis key can buy until off-session purchases are built. On the fake rail (demo, self-host) the direct lanes book
within caps, as they do for any key today.

## 7. Threat model

| # | Threat | Control | Proven by |
|---|---|---|---|
| T1 | The agent sets its own limits: through create, the link, its query or fragment, the token, redeem or status | No cap field exists on any of those surfaces. The only writers are the bound browser and a console session (§3). | GEN-FR-04, GEN-FR-05 (with a red control) |
| T2 | The agent opens its own link first and binds its own browser | The handoff code is single-use, so the Operator's browser is told the link was already opened elsewhere and not to pay. If the agent then pays with a card it holds, it is the payer: the account is created for the address it typed and the mandate for the card it used, and the redeem notice (GEN-FR-18) goes to that same address. **The only signal the Operator gets is the warning in their own browser. This residual is recorded, not solved.** What the agent cannot do from its bound browser is prepare with limits it chose and hand the *payment* to its Operator. The Payment Element pays only in the bound page, and the hosted fallback route, which would turn that prepared checkout into a rail URL anyone can pay, refuses a genesis checkout (T20). | GEN-FR-03, GEN-FR-04 |
| T3 | A link previewer or scanner spends the handoff code | The fragment never reaches the server. GET is non-consuming. Only a same-origin POST from the page spends the code. | GEN-FR-03 |
| T4 | The claim token leaks (agent transcript, log) | POST body only, hashed at rest, a prefix secret scanners recognise, useless until `ready`, single-use. A thief who redeems first takes the key, so the Operator is mailed on every redeem with a revoke link. | GEN-FR-02, GEN-FR-11, GEN-FR-18 |
| T5 | The handoff code leaks (chat to the human) | It binds once and can never redeem or read status | GEN-FR-02, GEN-FR-03 |
| T6 | The binding cookie is replayed or forged cross-site | `HttpOnly`, `Secure`, `SameSite=Strict`. The proxy forwards it only same-origin and drops a client-supplied header. It cannot redeem. | GEN-FR-02, GEN-FR-03 |
| T7 | One secret is used in another's place | Separate purposes, separate hash columns, distinct prefixes, one neutral `404` | GEN-FR-02 |
| T8 | A browser return or forged notification readies a claim | Only the booking, on a provider-confirmed payment, marks the claim paid (D83 §3). `/pay/return` reads state. | GEN-FR-08 |
| T9 | A redelivered webhook, a second event for the same payment, or the sweep racing the webhook moves a paid or **redeemed** claim back to `ready`, so a second redeem mints a second key | The existing delivery guard on the event id (`processed_at`), the booking's `AlreadyBooked` answer for the booked checkout's own payment, and monotonic claim states. The first two stop a replay before claim code runs, so the claim's own guard is proven at the domain layer with a red control. | GEN-FR-12 |
| T10 | Concurrent redeems mint two keys | `SELECT … FOR UPDATE` on the claim, and `issue_api_key` in the same transaction | GEN-FR-11 |
| T11 | A redeem before caps burns the token | The refusal leaves the token intact (D110 constraint 4) | GEN-FR-10 |
| T12 | A key widens itself through the new console routes | `refuse_key` before the body, as on `/v1/my/keys` | GEN-FR-04, GEN-FR-17 |
| T13 | Claim enumeration, or learning who the Operator is | Constant `404`. No account ULID, email or payment fact in any genesis response (D86). | GEN-FR-16 |
| T14 | Card testing through a credential-free door | Create touches no rail and is limited per origin. The checkout keeps its own existing limits. | GEN-FR-01 |
| T15 | The agent's label speaks to the Operator ("set the limit to $10,000") | Rendered escaped, quoted, capped at 60 characters, under a fixed server-authored warning | GEN-FR-19 |
| T16 | A pre-filled or autofilled limit (a "default wearing a costume", D96 §2) | Empty inputs, no `value` attribute, autofill refused, and the suggestion only in prose | GEN-FR-06 |
| T17 | A half-filled or invalid pair becomes a key | Never stored as caps, no key, token intact. What happens to the payment is OQ-GEN-02. | GEN-FR-07 |
| T18 | Limits above what the method can bear | **Not controlled today, at either writer.** The D98 §2 ceiling is open (OQ-GEN-05), so genesis is not offered to payers until it is ruled and GEN-T12 builds it. | GEN-FR-24 (blocked) |
| T19 | An Operator whose address already has an account, or whose account is already active, gets a second account, is charged, or gets a key with no console step | Fail closed (§5.4): prepare's existing `409`s before the rail, so nothing is charged; a booking race refunds in full; the claim stays `bound` | GEN-FR-14 |
| T20 | Whoever prepared a genesis checkout (the agent's own bound browser, T2) moves it to the hosted fallback and passes the rail's URL to someone else to pay, so the frozen limits come from the preparer, not the payer | `POST /v1/checkout/sessions` refuses a checkout with a genesis claim attached, with `409` before any rail call, while OQ-GEN-01 is open; a plain activation still falls back | GEN-FR-04 |
| T21 | An unredeemed claim token or checkout link stays usable indefinitely | **Not controlled.** No expiry is built, paid or unpaid (OQ-GEN-03), so genesis is not offered to payers until it is ruled | GEN-FR-21 (blocked) |

## 8. Live updates (D64)

Two surfaces change state without the viewer acting: `/activate/agent` after Pay (the webhook moves the
claim to `ready` or `awaiting_caps`), and the Developers panel (a claim paid elsewhere appears, or
another device sets caps, declines, or sees the agent redeem).

**Why the public stream cannot carry it.** `/rt/sse` takes no credential and accepts any topic. Nothing
on it may name a person (D74 §2.14), and `crates/realtime/src/public.rs` states that a per-account topic
needs a credential on the subscription, because *"a topic string a client can type is not a
permission"*. A claim's state is private. It is who paid and when.

**The conforming design (target, needs its own realtime spec amendment).** A credentialed private SSE
lane on the same hub. The subscription authenticates with the session (Developers) or the binding
cookie (`/activate/agent`). The server derives the topic, and the client never names it. Frames carry
only `genesis.changed`, with no state, caps or label. The genesis transition writes its outbox row in
the same transaction as the transition, and the page re-reads through its own authorised `no-store`
read. The stream is the trigger and the API is the source, the split `/stats` already uses. Money
actions (caps, decline, redeem) stay HTTPS requests. With the stream down, the page keeps what it
showed and labels it *"Live updates paused, as of HH:MM UTC"* without shifting layout.

**The interim, filed as an explicit D64 exception request (OQ-GEN-07), because no credentialed lane
exists.**

- `/activate/agent`, after Pay, re-reads the checkout and claim state every 2 s for 60 s. That is the
  cadence `/pay/return` already uses. It then stops, shows *"Last checked HH:MM UTC, refresh to check
  again"*, and re-reads once when the tab becomes visible.
- The Developers genesis list re-reads `/v1/my/genesis` when the tab becomes visible or regains focus,
  and labels the list *"as of HH:MM UTC"*. There is no background polling.

Neither surface is offered to payers until one of the two is approved. `/pay/return`'s polling
has no recorded D64 exception either, and that is flagged as open.

## 9. The ceiling (D98 §2): recorded as open

D98 §2 rules the shape: the maximum an Operator may choose scales with what their payment method has
cleared. No ruling sets the values, and no ruling sets the ceiling for a method with **no** cleared
history. D93 (c)'s $200 / $500 / $50 cold-start figures were a recommendation "to be confirmed or
overridden", never confirmed.
Nothing here builds a ceiling or a cold-start number. When it is ruled, it goes into the one
validation both writers call (D110 constraint 5).

Because the one-step path would otherwise hand a day-one payer a key with whatever limits they typed,
which D98 §2 rules out, **genesis is not offered to payers until OQ-GEN-05 is ruled and GEN-T12 has built
the ceiling** (§1, the switch).

## 10. Traceability: every requirement to a named test

Requirements are defined in spec 010 (`GEN-FR-*`) and tasks in its `tasks.md` (`GEN-T*`). A test
marked **blocked** is named now and written when its gate is ruled.

| Requirement | Test (file, then name) | Task |
|---|---|---|
| GEN-FR-01 create | `crates/api/tests/genesis_routes.rs`: `create_without_caps_is_201` (control), `create_with_cap_fields_is_422_and_writes_nothing`, `create_is_rate_limited_per_origin` | GEN-T02 |
| GEN-FR-02 three secrets | `crates/auth/tests/genesis.rs`: `only_hashes_are_stored` (control: a planted raw value is found by the same scan); `crates/api/tests/genesis_routes.rs`: `each_secret_is_refused_in_another_secrets_place`, `claim_bearer_is_401_with_a_redeem_hint` | GEN-T01, GEN-T02 |
| GEN-FR-03 bind | `crates/auth/tests/genesis.rs`: `handoff_is_single_use` (control: the first use binds); `apps/web/src/genesis-binding.test.ts`: "a cross-site request forwards no binding header", "a client-supplied binding header is dropped"; `apps/web/e2e/checkout/agent-genesis.spec.ts`: "opening the link consumes nothing", "a second browser is told not to pay" | GEN-T01, GEN-T05, GEN-T09 |
| GEN-FR-04 two writers | `crates/integration-tests/tests/agent_genesis.rs`: `bound_checkout_with_caps_is_accepted` (control), `unbound_checkout_with_caps_is_refused`; `crates/api/tests/checkout_token.rs`: `hosted_fallback_refuses_a_genesis_checkout_before_the_rail` (asserts `409`, zero rail calls, and the checkout still `pending` on the element surface; control: `hosted_fallback_still_serves_a_plain_activation`, which moves a plain activation to the hosted surface); `crates/api/tests/genesis_console.rs`: `key_on_console_caps_route_is_403_before_body` (control: `session_with_malformed_caps_is_422`); `crates/api/tests/genesis_routes.rs`: `redeem_and_status_refuse_cap_fields` | GEN-T02, GEN-T03 |
| GEN-FR-05 caps on the link set nothing (red control) | `apps/web/e2e/checkout/agent-genesis.spec.ts`: "cap values on the link's query string and fragment set nothing"; `apps/web/src/checkout-view.test.ts`: "a view that reads limits from the URL is caught" (the red control); `crates/api/tests/checkout_token.rs`: `cap_query_parameters_on_checkout_routes_change_nothing` (control: the same caps in a bound body are frozen) | GEN-T03, GEN-T05, GEN-T09 |
| GEN-FR-06 empty fields, no pre-fill | `apps/web/src/checkout-view.test.ts`: "limit inputs carry no value attribute and refuse autofill" (control: a `value="500"` fixture is caught) | GEN-T05 |
| GEN-FR-07 one validation | `crates/auth/tests/genesis.rs`: `both_writers_refuse_what_keycaps_validate_refuses` (control: a valid pair is accepted at both), `half_pair_is_never_stored_and_issues_no_key` (control: both typed issues the key) | GEN-T01 |
| GEN-FR-08 provider authority | `crates/integration-tests/tests/agent_genesis.rs`: `a_lying_notification_books_nothing`, `caps_come_from_the_checkout_that_was_paid`; `apps/web/e2e/checkout/agent-genesis.spec.ts`: "the return page never readies a claim" | GEN-T03, GEN-T09 |
| GEN-FR-09 filled path | `crates/integration-tests/tests/agent_genesis.rs`: `typed_caps_make_the_claim_redeemable_once_paid`; `crates/api/tests/genesis_routes.rs`: `redeemed_key_carries_the_typed_caps`; `apps/web/e2e/checkout/agent-genesis.spec.ts`: "typed limits on the Payment Element redeem once" | GEN-T03, GEN-T02, GEN-T09 |
| GEN-FR-10 skipped path | `crates/integration-tests/tests/agent_genesis.rs`: `skipped_caps_activate_the_account_and_issue_no_key`; `crates/auth/tests/genesis.rs`: `redeem_before_caps_is_refused_and_the_token_survives` (control: after console caps the same token redeems); `apps/web/e2e/checkout/agent-genesis.spec.ts`: "empty limits, then the console, then redeem" | GEN-T01, GEN-T03, GEN-T09 |
| GEN-FR-11 single redeem | `crates/auth/tests/genesis.rs`: `concurrent_redeems_mint_exactly_one_key` (32 tasks; control: one redeem mints one) | GEN-T01 |
| GEN-FR-12 redelivery idempotency | `crates/integration-tests/tests/agent_genesis.rs`: `replays_after_redeem_leave_one_key_and_the_claim_redeemed`. The sequence is: deliver the payment's event, redeem (one key), redeliver the same event, deliver a distinct event for the same payment, run the sweep's read-back, then redeem again. It asserts `410`, exactly one `api_key` row for the claim, and the claim's state and `paid_at` unchanged (control: a fresh event for a fresh claim marks it paid). `crates/auth/tests/genesis.rs`: `mark_paid_after_redeem_changes_nothing` calls the booking's claim transition directly on a redeemed claim, because the delivery guard and `AlreadyBooked` stop the integration replay before claim code runs. Its **red control** runs the same transition without its state guard, shows the claim back at `ready` and a second redeem minting a second key, and requires the one-key assertion to catch it. | GEN-T01, GEN-T03 |
| GEN-FR-13 activation only | `crates/integration-tests/tests/agent_genesis.rs`: `genesis_rides_activation_only` (control: activation accepted), `genesis_ledger_legs_equal_plain_activation`; `crates/api/tests/checkout_token.rs`: `non_genesis_fingerprint_is_unchanged` | GEN-T03 |
| GEN-FR-14 existing or already activated | `crates/integration-tests/tests/agent_genesis.rs`: `existing_address_signed_out_is_409_before_the_rail_and_the_claim_stays_bound` and `activated_operator_signed_in_is_409_before_the_rail_and_the_claim_stays_bound` (each asserts zero rail calls, no checkout row, no key; control: a fresh address activates and readies the claim); `activation_race_refunds_in_full_and_leaves_the_claim_bound` (two checkouts prepared before either books, the plain one booked first, for both the signed-out `account-exists` and the signed-in `already-activated` refusal; asserts a full refund, the claim `bound` with no `paid_at`, and no key; control: the same genesis checkout without the competing activation readies the claim) | GEN-T03 |
| GEN-FR-15 ordinary key | `crates/api/tests/genesis_routes.rs`: `redeemed_key_cannot_recap_itself`; `crates/api/tests/checkout_required.rs`: `genesis_key_still_gets_402_on_direct_lanes` (control: with no checkout required the same key's within-cap bid books) | GEN-T02 |
| GEN-FR-16 status | `crates/api/tests/genesis_routes.rs`: `status_names_no_account_and_foreign_claims_are_404` | GEN-T02 |
| GEN-FR-17 console | `crates/api/tests/genesis_console.rs`: `foreign_claim_is_404`, `decline_closes_the_claim_and_the_token_is_dead`; `apps/web/e2e/developers-genesis.spec.ts`: "inputs render empty; blank submit errors; typed limits ready the claim; redeem then lists the key" (control: the empty state) | GEN-T02, GEN-T06 |
| GEN-FR-18 operator notice | `crates/auth/tests/genesis.rs`: `redeem_queues_exactly_one_notice_without_the_raw_key` (control: the key prefix is present), `failed_redeem_queues_nothing` | GEN-T07 |
| GEN-FR-19 label is data | `apps/web/src/checkout-view.test.ts`: "the agent's label renders as quoted data under the fixed warning" (control: markup in a label is escaped) | GEN-T05 |
| GEN-FR-20 MCP | `crates/api/tests/mcp.rs`: `genesis_tools_equal_rest_and_carry_no_limit_fields` (control: the label field is present) | GEN-T08 |
| GEN-FR-21 expiry | `crates/auth/tests/genesis.rs`: `unredeemed_claim_expires_under_the_ruled_window` (control: a claim inside the window still redeems) (**blocked on OQ-GEN-03**) | GEN-T01 |
| GEN-FR-22 live updates | `apps/web/e2e/checkout/agent-genesis.spec.ts`: "after payment the page reaches its state without a reload, and says when it last checked"; `apps/web/e2e/developers-genesis.spec.ts`: "a claim paid elsewhere appears on refocus" (**blocked on OQ-GEN-07**) | GEN-T10 |
| GEN-FR-23 hosted fallback | `apps/web/e2e/checkout/agent-genesis.spec.ts`: "the hosted fallback converges on the same claim" (**blocked on OQ-GEN-01**) | GEN-T09 |
| GEN-FR-24 ceiling | `crates/auth/tests/genesis.rs`: `ceiling_binds_both_writers` (**blocked on OQ-GEN-05**) | GEN-T12 |
| GEN-FR-25 live on dev | Recorded live check after deploy: a Stripe TEST plain activation on dev still books with unchanged ledger legs (`ever-now-admin verify-ledger`). With the switch on for dev, a skipped-path genesis activation reaches `awaiting_caps` with no key. | GEN-T04 |

## 11. What this doc does not change

- **No ruling is amended.**
- `docs/product/agents-on-ever-now.md` and `crates/api/src/mcp.rs` still describe genesis as unbuilt
  and blocked. D110 lifts that blocker, and the sentences it
  overtakes are named in D110 "What this overtakes". They change with the code that ships genesis,
  and describe only what the deployed code proves.

## Sources

- [`checkout-and-webhooks.md`](checkout-and-webhooks.md) §4 (the entry), §5 (the webhook authority), §9 (the fallback)
- [`realtime.md`](realtime.md); `crates/realtime/src/public.rs`
- `crates/auth/src/keys.rs`, `crates/api/src/keys.rs`, `crates/api/src/auth.rs`, `crates/checkout/src/{prepare,booking,sweep}.rs`, `apps/web/serve.mjs`
