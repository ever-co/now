# Notifications — the mail path, the N-catalogue, and D86's contact exchange

> The decision log is the law; where this doc and a ruling disagree, the ruling wins and this doc
> is wrong. Rulings: **D13** (one outbox, many surfaces), **D21** (notifications are a plugin),
> **D25** (the settlement window), **D76 / D78 / D79** (refusal, appeal, release), **D101** (no
> draft banner; see §4), **D86**
> (buyer contact at settlement, plus the relay,
> plus the handle), **D87 as amended by D109** (evidence is links and, once built, files; §5.3).
> Spec **019** FR-001/FR-004/FR-011. Repo rule **2.1** — every absence assertion
> has a control shown red.
>
> Status: **built and proved** for the subset whose source events exist in this codebase. §5 is
> the full N1–N25 map and says which rows are still waiting on which feature.

## 1. The shape, in one paragraph

A domain fact commits to `ever_now_outbox`. Two consumers read that one stream: the realtime
dispatcher feeds open pages, and **`ever-now-plugin-notify`'s fan-out turns the events that name a
PERSON into mail for that person**. Mail is data — rows in `mail_outbox`, written in the same
transaction that claims the event — and `ever-now-plugin-mail-resend` drains that table later.
Nothing in the fan-out changes when a provider is switched on, and nothing about a provider can
lose a notification, because the notification was committed with the fact that caused it.

```
domain fact ──> ever_now_outbox ──┬──> realtime dispatcher ──> open pages   (dispatched_at)
                              └──> notify fan-out ──> mail_outbox ──> mail-resend ──> inbox
                                     (p_notify.done, p_notify.notification)
```

## 2. Two markers, because there are two questions

| Marker | Keyed on | Answers |
|---|---|---|
| `p_notify.done` | the **outbox row** | "has this row been fanned out?" — bounds the pass's work |
| `p_notify.notification` | catalogue version + entry + **source fact** + role + recipient | "has this PERSON been told about this FACT?" — bounds what somebody receives |

Both exist because the first cannot answer the second. A domain fact re-emitted into the outbox —
a replayed job, a re-run close, a backfill — is a **new row with a new ULID**, so `done` is empty
for it and the fan-out mails the same person the same thing again. FR-004 says a logical intent is
unique by the source fact and the audience, not by the transport.

Their answers can also legitimately differ: an outbox row can be handled and produce no mail at
all (a guest bidder has no address), and one source fact can be carried by two outbox rows.

**The claim is the INSERT, not the SELECT.** In `READ COMMITTED` a pass whose statement snapshot
predates another pass's commit sees no marker for a row that pass has already finished, and its
row lock is gone by then, so `SKIP LOCKED` skips nothing. Inserting the marker first makes the
primary key the serialization point. This is not theory — it made the plugin's own exactly-once
test fail in the push gate.

## 3. The rule that governs every money sentence

> **A surface may never say money moved unless a rail fact says it did.**

A hand-written money sentence goes wrong in two ways at once: an outbid mail saying *"your money
was released back"* is false on the capture lane, which **refunds** rather than releases, and it is
false on any lane where the ledger has discharged the obligation but no rail call has moved the
money.

The repair is not better wording. It is to make the sentence a **function of a fact**:

- `ever_now_db::rail_calls::position` reads the movement's `ever_now_rail_call` row and returns one of
  five positions: `Unknown` (no row — booked, not dispatched), `InFlight`, `Accepted`, `Settled`,
  `Failed`. A *resolution* wins over the state: a refund whose call succeeded and which the rail
  later reported failed is `Failed`.
- `ever_now_core::MoneyPosition::line` is the **only** place the claim is worded, and it is total
  over those five positions crossed with the two return mechanisms (`HoldRelease` — the card was
  never charged; `Refund` — a charge is being reversed). A released hold and a refund are
  different events for a reader and are never worded as one.
  `MoneyPosition::counterparty_refund_line` is the same five positions worded for the party who is
  **not** being repaid — the seller of a refused booking — because handing both sides one sentence
  tells a seller their own card is being refunded.
- Both the outbid **mail** and the dashboard's **bids panel** call the same function, so the two
  surfaces cannot word one fact two ways, and neither can word it at all without having looked.

**The map is tested apart from the query it feeds.** `position` is a database read plus
`rail_calls::position_of`, a pure `(state, resolution) -> MoneyPosition`. That split is not tidiness:
three of the map's outcomes cannot be produced from a row this build can write — `resolution_kind`
carries a `CHECK` allowing only `refund_settled`/`refund_failed` — and a mutation flipping the
terminal-failure arm to `Accepted`, which makes a **declined** refund mail *"a refund of $X is on
its way back to the card you paid with"*, would leave a query-level test green. `position_of` is
exhaustively tested in `crates/db/src/rail_calls.rs`, and `crates/db/tests/rail_calls.rs` proves the
query carries both columns into it against real Postgres.

`Unknown` is a value rather than an error on purpose. A movement is booked seconds before a worker
dispatches it, and a bid displaced before these columns existed has no row at all. Both are
honestly unknown, and both must still produce a sentence — a surface that renders nothing where
the money goes is a surface that lets the reader assume. So the unknown case states the
**obligation** and refuses to state the arrival.

On the web, `apps/web/src/dashboard/bids.ts` carries the sentence through or leaves it `null`, and
the panel renders a branch for null. **There is no third option and there must never be one.**

## 4. The money flag is a catalogue field, not a memory

`Entry::mentions_money` is a **catalogue field**, so which mails state money terms is a declared
fact rather than a template author's memory, and the template tests assert the implication in both
directions: a money template that lost its flag fails, and a flagged template that stopped
mentioning money fails too. A future money footer, and every reviewer, needs that fact to be
honest.

There is **no draft banner** on any surface (D101). `templates::tests`, `tests/notify.rs`,
`apps/web/e2e/meta-pages.spec.ts` and `apps/web/e2e/notify-d86.spec.ts` assert its absence —
fragment by fragment, with the money sentence as the control — so it cannot drift back.

## 5. The catalogue (019 FR-001)

`crates/plugins/notify/src/catalogue.rs` is the only way a workflow is enabled. Notification code
otherwise grows by somebody adding an arm to a dispatch `match`, and every property the spec asks
for then lives in that arm's author's head.

**This build enables the subset whose source event exists in this codebase.** An entry whose source
event nothing emits would be a workflow that is enabled and silent — indistinguishable from a
broken one — so those rows are absent from the code rather than present-and-disabled, and are
listed here instead.

| N | Fact | Audience | Source event here | State |
|---|---|---|---|---|
| N2 | rank claim made | payer (resolved by the claimed handle) | `rank.claimed` | **built** |
| N4 | the slot sold | seller | `time.slot_won` | **built** |
| N5 | displaced by a higher bid | displaced bidder | `auction.bid_leading` (`displaced` party) | **built** |
| N7 | won the slot | buyer | `time.slot_won` | **built** |
| N8 | a refund's lifecycle | payer | `money.refund_started` / `_settled` / `_failed` | **built** |
| N9 | contact exchange (D86) | both parties | `slot.contact_exchange_ready` | **built** |
| N10 | the block ended — the buyer's refusal window opens | both parties | `time.slot_ended` | **built** |
| N19 | a buyer refused a slot (D78) | seller | `escrow.disputed` | **built**, with the appeal surface stated as absent |
| N20 | the refusal was ruled | both parties | `escrow.resolved` | **built**, both halves |
| — | relay message (D86 §2) | the other party | `slot.relay_message` | **built** |
| — | the Gauzy connector needs a new token (spec 041 FR-011) | the workspace's owner and admins, or the seller who connected | `gauzy.needs_credentials` (topic `gauzy/{connection}`) | **built** |
| — | a trial was asked for (spec 040) | seller | `trial.applied` | **built** |
| — | a trial was approved, with the time left to pay, or declined (spec 040) | applicant | `trial.approved` / `trial.declined` | **built** |
| N1 | account created by payment | the account | `account.created_by_payment` | waiting on the event |
| N21 | rank claim displaced | seller | `rank.*` | waiting on the event |
| N3 | buy-now won | buyer | `slot.buy_now_won` | served by N7 here — one close event names both |
| N6 | your bid leads | bidder | `auction.bid_leading` | not enabled: noise on every bid |
| N11 | slot cancelled | both parties | `slot.cancelled_by_seller` | waiting on the event |
| N12 | wallet top-up | account holder | `wallet.topup_completed` | **not a feature: Ever Now holds no stored value (D2)** |
| N13, N15 | withdrawal initiated / payout failed | seller | `payout.*` | waiting on the events |
| N14 | KYC state changed | seller | `kyc.state_changed` | waiting on Connect |
| N16, N23 | calendar lost, slot reminder | seller, both | `calendar.*`, `slot.start_reminder_due` | **Feature 022** |
| N17 | sign-in link | mailbox | the auth flow | already mailed by `auth`, outside this fan-out |
| N18 | report received | reporter | `case.report_received` | waiting on the report route |
| N22 | ending and not highest | prior bidder | `auction.ending_not_highest` | waiting on the event |
| N24 | weekly digest | seller | `seller.weekly_digest_due` | **digest policy open** |
| N25 | negative balance applied | seller | `wallet.negative_balance_applied` | waiting on the event |

Two catalogue ids are served by **one** source event: `time.slot_won` names both the buyer (N7) and
the seller (N4). That is the shape FR-004's tuple was written for — one source fact, two intents,
distinguished by `audience_role`.

### 5.1 The dedupe key is the FACT, chosen per event type

`source_key` is whatever identifies the domain fact: the **sale** for a close, the **movement key**
for a displacement or a refund, the **slot** for a contact exchange or a case, the **message id**
for a relay message. Deliberately not the outbox id, and deliberately not a hash of the payload — a
payload gains fields over time, and a hash would re-notify everybody the day one did.

> 🛑 **Why both emit sites publish `sale`.** A source key that only one emit site sets fails
> silently on the other: a buy-now sale with no stable identifier resolves no source key, returns
> an empty mail list, is marked handled, and tells **neither party**, with a green build. Both the
> auction close and the buy-now site publish `sale` (the capture reference, which derives from the
> bidder's idempotency key and so is stable across replay). The regression control is
> `a_buy_now_sale_tells_both_sides_exactly_once`, on the buy-now payload shape verbatim; the
> end-to-end one is `apps/web/e2e/notify-d86.spec.ts`, which does not fail loudly when the key is missing —
> it times out waiting for mail that never comes, which is the production symptom exactly.

> 🛑 **The same class, held at the emitter.** The fan-out addresses a buyer by account id and skips
> a payload that names none, so `escrow.resolved` must name the buyer or N20's buyer half cannot
> fire — and a plugin test whose fixture hand-writes a `buyer` would pass anyway. The regression
> control is therefore in the EMITTER
> (`a_resolution_names_the_buyer_so_their_half_of_n20_can_fire`, `crates/plugins/auction/tests/
> engine.rs`), where a fixture cannot supply the missing field.

### 5.2 What a ruling may say about money

A ruling's mail cannot say *"the payment is released to the seller on the ordinary schedule"* in
the same breath as *"the ruling itself moves no money"*. Both halves cannot be true, and under
D97 §2 / D76 c.3 / D78 §3 the second is the one that is: **a ruling is a decision about the
record.**

So the payload carries the charge, the buyer, and — on the **upheld** branch only, the one that
books a refund — the `movement_key` of that refund's `ever_now_rail_call` row, composed beside the
`MoneyCommand` by `engine::resolution_refund_money` for the same reason `DisplacedMoney` is
(a consumer that re-derived it would silently find no row, which reads as "nothing has happened").
The fan-out reads the position from it and words it per side.

The **dismissed** branch carries no key deliberately: nothing is refunded, so there is no movement,
and a key that found no row would render as *"the refund has not been sent yet"* about a refund
nobody owes. Its sentence states the **absence** of a refund — a fact the ruling itself carries —
and quotes the sum that was paid, which §3's rule permits (what was *bought*, never where it *is*).

### 5.3 N19 names a right the product cannot yet exercise, and says so

D76 gives the seller **72 hours** to contest a refusal and D78 §3 gives that contest a body;
D87 shapes the evidence as links, and D109 allows files on four surfaces, evidence files among them
(below). N19 does not promise *"72 hours to appeal and to attach evidence"* against a `#dash-sales`
link, because nothing exists to do it with: `grep -rni appeal crates/ apps/web/src` finds only this
plugin's own strings. There is no endpoint, no field, and no staff role: `Principal::Staff` is a type no account
carries (D76 c.4), which is why `POST /v1/slots/{id}/resolve` hard-refuses under `EVER_NOW_REQUIRE_AUTH`.

A deadline pointed at a control that does not exist is the same defect as an input box that always
refuses, with a clock on it. So the mail states the ruled right, states plainly that the surface and
the staff role for it are not built, says the 72 hours will not be held against a form that does not
exist, and steers the seller to the one channel that IS built and IS the record a review would read
— the relay (D86 c.5). It says "links to evidence", D87's wording, not "attach".

> **D109: evidence files are allowed. Ruled, not built.** D109 lifts D87's upload ban on four
> surfaces and only those: voice messages and file attachments in the assistant chat, dispute
> evidence files from buyers and from sellers, and profile media. So the ruled shape of an appeal
> is not "links only". D78 §3's "attach evidence" means files as well as links, and links and free text stay beside files (D109 item 4, a reading the ruling marks
> as such). Evidence files are purged 180 days after the dispute is resolved (item 6).
>
> **Nothing of it is built.** There is no evidence-file field, route or store. The design is
> `specs/027-uploads-media-storage/`, a draft awaiting approval. Nothing files an appeal at
> all yet. The buyer's path has no flow to attach a file to: under D76 a refusal is one step with
> no staff, and no ruling defines a buyer evidence step or a no-show claim. What "resolution" means
> for the 180 days is also open.
>
> **🟠 Two sentences of N19's copy are stale.** This mail is product copy, and a docs change does
> not rewrite it. `appeal_opened` in `crates/plugins/notify/src/templates.rs` sends:
>
> - *"Ever Now's rules give you 72 hours to contest a refusal, with links to evidence …"* followed by
>   *"Links only"*. That states as **Ever Now's rule** a links-only limit D109 does not have. The rule
>   allows evidence files beside links. What is missing is the control, not the right.
> - *"Ever Now accepts no uploads."* That is **false**, about the product as a whole: `PUT
>   /v1/my/avatar` is mounted in `crates/api/src/lib.rs` and accepts a profile picture (D109 item 5),
>   and D109 withdrew the rule the sentence restates (D87's *"No upload surface exists anywhere in
>   the product at launch"*).
>
> What the mail can still say truthfully is narrower: nothing files an appeal today, and no
> evidence-file control exists. The correction is a copy change that rewrites N19 against D109. At
> the latest it must land in the same change that ships **the next upload
> surface of any kind**, not only an evidence-file control: chat attachments (spec 021 FR119–FR121),
> voice (Feature 028), evidence files (spec 027) or another profile-image route. Each of those makes
> the sentence false a second way. The template's own doc comment (*"evidence is **links**, never an
> upload"*), the notify test that holds `!body.contains("attach")`, and that test's comment citing
> D25 §4 as a product-wide upload ban are revised in that change, not switched off (D109 binding
> constraint 4).
>
> **Two surfaces D109 did not open stay closed.** The buyer's bid note keeps D25 §4: text and links,
> no files. The relay (§6.4) stays text and links until it is decided.

## 6. D86 — the buyer's contact at settlement

D86 rules **all three**: the buyer's email is revealed to the seller at settlement, an Ever Now relay
exists for either side that prefers it, and the buyer's handle is shown when they have one.

### 6.1 When settlement is, and the one column that says so

D25 places the settlement window between the auction's **close** and the **slot's start** — contact
exchanged at escrow release would reach the seller *after* the hour they were supposed to deliver.
Contact exchange belongs to the purchase, not to the payout.

The gate is the **capture**, not the settle and not the release
(`crates/plugins/auction/src/settlement.rs`). A slot row exists the instant an auction closes while
the buyer's charge may still be in flight, or may yet be declined; reading a slot's existence as
settlement would hand a seller a stranger's address for a payment that never happened. An escrowed
sale therefore exchanges contact at once, with its money still held against the release gate —
which is the ruling's whole point.

**The fact is stored once, in one column: `p_auction.slot.contact_exchanged_at`.** Every surface
asks that column — the address disclosure, the relay, the mail. Two definitions of "settled" would
eventually disagree, and the direction they would disagree in is a channel to a stranger about a
payment that never happened.

### 6.2 🛑 Two windows, near-identical numbers, opposite sides of the slot

| Window | Ruling | Spans | Values |
|---|---|---|---|
| **Settlement window** | D25 | auction close → **slot start** | 1–2 h for hour slots, 24 h for day and longer |
| **Refusal / release window** | D79 | **slot end** → auto-release | 2 h under an 8 h block, 24 h at or above |

D86 records this as a **naming constraint, not a suggestion**: they must carry distinct names in
code and in copy. Never "the window".

### 6.3 The ULID is off the dashboard and the mail — and NOT yet off every endpoint

D86 consequence 1: an internal identifier shown to a user is a leak *whatever else is displayed
beside it*. The sales payload is therefore projected into a shape that **has no buyer id**
(`sale_json` in `crates/api/src/my.rs`), and `SlotSummary` on the web types no `buyer` field —
a field the wire does not carry cannot be reached for.

The previous dashboard rendered `data-buyer={slot.buyer}` on every row, with the cell reading "a
buyer". The id was in the payload and in the markup. That is why the e2e assertion is on the
rendered **markup** rather than on a field.

D86 consequence 6: an absent handle is the **common** case — the schema leaves `handle` NULL until
an account first lists, because a buyer needs no handle — and must render as a real state, never an
empty link and never a fallback to the id.

> 🛑 **The ruling is not closed, and this section is not a claim that it is.** D86 consequence 1
> says the raw ULID must stop being user-visible *"under every reading of this ruling"*. The
> surfaces above are closed. **`GET /v1/slots/{id}` still returns `buyer` as a raw account ULID to
> an unauthenticated caller** (`crates/api/src/slots.rs`, via `service::slot_view`), and
> `apps/web/e2e/gate-identity.spec.ts` pins that as current behaviour. It predates this work and is
> not changed by it; it is recorded here so the heading above cannot be read as a product-wide
> guarantee. Closing it is its own change — the endpoint feeds the release gate, so it needs a
> projection and a caller audit, not a field deletion.

### 6.4 The relay (D86 §2)

`POST` / `GET /v1/my/slots/{id}/relay`, one thread per slot, both parties, stored on Ever Now and
mailed through the same outbox. Gated on the same `contact_exchanged_at`; rate limited per
sender (20 an hour, pinned by a test because a limit's *value* is a product decision); the body is
capped and stored.

**Both sides, and readable.** D86 §2 gives the channel to "either side that prefers to use it". It
first shipped mounted only on the seller's sale rows and with no reader at all — `GET` had no web
caller — while the settlement mail told the *buyer* "you can message them through Ever Now" and the
seller's contact mail told them to "keep the conversation on Ever Now". Two mails naming a control that
was not on the page, and a channel whose record neither party could see. The thread now renders on
`SaleRow` and `PurchaseRow` alike, history first, and every message is attributed by SIDE
(`dashboard/relay.ts`) because D86 consequence 1 applies to a thread as much as to a table.

**It is stored rather than merely forwarded because of D86 consequence 5.** A seller who holds the
buyer's address can press them about a refusal off-platform and unlogged. The relay thread is the
record a dispute can actually be reviewed against, so anything dispute-related is steered here even
though direct email exists — and both the mail and the dashboard say so.

Two properties worth stating:

- **The event names the message; it does not carry its text.** The outbox is read by the realtime
  dispatcher too, and one party's words to another are not a public fact. The fan-out re-reads the
  body from the row it is about to mail.
- **A caller who is not a party learns nothing.** An unknown slot and somebody else's slot get the
  identical `404`, status and body. A distinct "not yours" would make slot ids probeable for
  existence, and a slot id is a join key to a buyer's account.

## 7. Adding an entry

1. Make sure the **source event actually exists** and carries a stable identifier for its fact. If
   it does not, add that first — §5.1 is what happens otherwise.
2. Add the `Entry` to `CATALOGUE` with its `role` and, honestly, its `mentions_money`.
3. Write the template in `templates.rs`. If it states a sum or a money outcome, the flag is `true`
   and the catalogue test checks the copy against it (§4).
4. If it says where money **is**, take the sentence from `MoneyPosition::line`. Do not write one.
5. Add the arm in `addressed_for`, choosing `source_key` per §5.1.
6. Test it in `crates/plugins/notify/tests/notify.rs` **with its control** (rule 2.1): an assertion
   that something is absent must sit beside one showing the same code path producing it.

## 8. Where it all lives

| Concern | File |
|---|---|
| The catalogue | `crates/plugins/notify/src/catalogue.rs` |
| Templates | `crates/plugins/notify/src/templates.rs` |
| The fan-out pass and its two markers | `crates/plugins/notify/src/lib.rs` |
| The relay | `crates/plugins/notify/src/relay.rs`, `crates/api/src/relay.rs` |
| The money-state vocabulary | `crates/core/src/money_position.rs` |
| The rail fact behind it | `crates/db/src/rail_calls.rs::position` (map: `position_of`) |
| The relay thread's view model | `apps/web/src/dashboard/relay.ts` |
| The settlement pass (D86's gate) | `crates/plugins/auction/src/settlement.rs` |
| The seller's projection (no ULID) | `crates/api/src/my.rs` |
| The bids panel's view model | `apps/web/src/dashboard/bids.ts` |
| Dashboard surfaces | `apps/web/src/routes/dashboard/index.tsx` |
| Tests | `crates/plugins/notify/tests/notify.rs`, `crates/db/tests/rail_calls.rs`, `crates/plugins/auction/tests/engine.rs`, `crates/api/tests/my_sales.rs`, `apps/web/src/dashboard-bids.test.ts`, `apps/web/src/dashboard-relay.test.ts`, `apps/web/e2e/notify-d86.spec.ts` |
