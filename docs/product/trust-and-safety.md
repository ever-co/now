# Trust and safety

Each section states the rule and then what the code does today.

## Two-sided feedback (D5)

At the end of each purchased block, **both parties review each other**, displayed on both profiles:

- **Transaction-gated**: only the two parties to a completed, paid slot can review — no drive-by
  reviews. Payment-gating makes it fake-review-resistant even at low volume.
- **Double-blind reveal**: both submit, then both are revealed (or auto-reveal at a
  deadline), so neither side retaliates.
- Displayed with the reviewer's handle and the slot's tag.
- Feedback attaches to the **block**, the unit of sale — one purchased block → one review pair,
  whatever the rate's denominator (D5, D89).
- A linked-account sale earns **no review weight** (D5, D10) and no board credit (D57).

> **Built.** `crates/plugins/feedback` with `tests/double_blind.rs`, plus
> `crates/api/tests/feedback_hold.rs` and `feedback_weight.rs`, and `apps/web/e2e/feedback.spec.ts`:
> double-blind, held comments invisible on every public surface, and a review's weight composed
> rather than assumed. There is **no public aggregate**: spec 018 FR-076 forbids one until its
> eligibility, weighting, suppression and display are defined, and FR-075 keeps buyers anonymous.

## Wash-trade defences (D10 — product requirements, not hardening)

- Payment-instrument / device / payout linkage blocks.
- Board credit only from **distinct payment fingerprints**; one buyer ≤ 50% of a seller's counted
  board hours; **"sold to N distinct buyers"** displayed beside the rate.
- The Terms (`/tos`) reserve the right to remove proven wash trades from the boards, including
  frozen archives, and retain the fees (D74 §2.20). The credit rules below describe what
  happens when a sale is counted.
- The D9 ratchet raises the wash incentive slightly (a fake sale also raises the floor); the
  defences above stand, and refreshing a faked headline costs real fees every time (D9).
- A "no human can deliver 24 slots a day" heuristic does not hold once sellers are concurrent; a
  check must key on money and counterparties, not volume (D51 §3, D54).

> **As built.**
>
> - **"Sold to N distinct buyers"** is `SellerTrack::distinct_buyers`, `COUNT(DISTINCT s.buyer)`
>   over settled slots, sent on **every** public card including the one with zero — "no blocks
>   delivered yet" and "delivered to nobody in particular" are the same sentence and the renderer
>   has to be able to tell them apart. It is a **count, not a ratio**: "one buyer accounts for 80%
>   of this seller" would be a judgement. It counts buyer **identities as recorded**, not
>   verified-distinct humans, so the page states it as a count of buyers and never as evidence of
>   anything.
> - **The ≤50% rule is an allocation** (spec 019): `crates/plugins/risk/src/board_hours.rs`
>   decides how many of a seller's hours count, trimming the largest buyer to match the rest, so a
>   seller with one client is not refused, only weighted.
> - **Linkage** (spec 019 FR-040/FR-041) reads the payment rail's own card identity through
>   `CheckoutBackend::linked_parties`. A sale bought from an account the market records as the
>   seller's own earns **no board hours, no distinct-buyer credit, no feedback credit and no board
>   earnings** — each published as its own figure with the definition version beside it.
> - 🔑 **The money is untouched, deliberately**: `earned_minor` is the full figure on every surface,
>   and `earned_counted_minor` beside it is the credit. Earned is money; board-earned is credit.
> - The allocation and linkage checks determine board credit. They do not rewrite archived boards.

## No quality warranty — said plainly (D35)

Ever Now warrants the **money mechanics** and nothing about the person: the auction is honest, losing
bids come back in full, the seller shows up or the money comes back, fees are as displayed — and
nothing about quality, satisfaction or outcome. The disclosure is:

- **Plain English, written for buyers** — short sentences, no defined terms; if it reads like the
  Terms it has failed.
- Shown **where buyers decide**: bid sheet above the pay button; every profile near the rate; a
  "what we do and don't guarantee" page; the first-purchase email; **and the MCP/API purchase
  payload** for agent buyers (D35, D50).
- **Never softened by marketing** — changing it requires a product ruling.
- It pairs with the trust machinery (feedback, track record, typed links, the seller's own site) —
  "do your own due diligence" is fair advice only because the profile gives buyers something to do
  it with (D35 §4, D45).

> **As built.** The sentence is generated once, by `no_quality_warranty(seller, block)` in
> `crates/checkout/src/disclosures.rs`, and reaches:
>
> - the **bid sheet**, as the `quality` field of the `Disclosures` object the checkout renders
>   verbatim, held by `every_purchase_of_time_carries_the_no_quality_warranty`;
> - the **market view** on a seller's page, on every mode (`apps/web/src/market-view.test.ts`);
> - the **`.md` projection**, as its closing line — "Ever Now warrants no quality — only that the time
>   is given" (`apps/web/src/profile/markdown.ts`);
> - the **buyer's win mail**, and deliberately not the seller's
>   (`crates/plugins/notify/src/templates.rs`);
> - **`/about`** and **`/docs/how-it-works`**, in the page's own voice.
>
> `Disclosures` is a serialised object served by the checkout API, so a caller that is not our own
> page — `/docs/api`, the MCP server — receives the same words in the same request. There is no
> dedicated "what we do and don't guarantee" page; `/about` and `/docs/how-it-works` carry the copy.

## Seeded profiles: private until claimed (D38) — and none seeded (D61)

If platform-created profiles are ever added: **nothing seeded is publicly reachable by any
surface** — no page, board, sitemap, API or MCP response — until claimed; nothing seeded ever shows
a rate; going public needs identity proof + a paid rank claim (KYC comes later, at payout — D60 §1).
Today only tags and boards are seeded (D61). The claim flow is the load-bearing security component
(claim links are account-takeover vectors; the bar is higher than ordinary signup); a link proof
satisfies the identity gate **only for hosted software**, never for a human alone (D38, D45, D58).

> **For operators.** `ever-now-admin seed-market` writes synthetic sellers through the same tables the
> live flow writes, and a database seeded with it lists them publicly. Generated rows in development
> and test databases are fixtures (D61 §2): never seed a public deployment with them. The claim flow
> is described in [personas-and-flows.md](personas-and-flows.md): the handle hold, the D84/D99
> reserved wall and the D97 confusable wall, with their tests named.

## Link verification: connect the account (D58)

Verify by **connecting the account wherever the platform allows it** (OAuth — one click), storing
the platform's **immutable id, never the handle** (a freed-and-retaken username would have Ever Now
certifying an impersonation):

| Link | Mechanism | As built |
|---|---|---|
| GitHub, Google/YouTube | OAuth ✅ (Google is the only verifiable link most creators have) | **GitHub only**, and the flow is off — see below. Google/YouTube is not started |
| Own domain / portfolio | `rel="me"` link-back, `.well-known`, or DNS TXT | Not built |
| Agent endpoint | Signed challenge at a well-known path | Not built |
| LinkedIn | ❌ Not possible (OIDC returns no vanity URL) — say so plainly in the dashboard | Correct as ruled; nothing to build |
| Facebook / X | ⏳ Unverified — check before offering | Not started |

Display rule (D45, protected like the D35 copy): **✓ on verified, absolutely nothing on
unverified** — no amber badges, no "unverified" labels, no reordering. A warning is an opinion
about a seller and would quietly violate D35.

> **As built.** `crates/plugins/profiles/src/verify.rs` is the **only** writer of a link's
> `verified_at`, deliberately, and it enforces three rules rather than trusting them:
>
> 1. **A proof binds to the link it proves.** `mark_verified` writes only when the link belongs to
>    that seller, is of the provider's own kind, and points at the account the proof names — signing
>    in to GitHub proves you hold *an* account, not the one your card links to. The URL match is a
>    parse, not a `contains`: the host must be GitHub and the **first path segment** must be the
>    login, because `url.contains("maya")` is true of `github.com/mallory/maya-is-a-fraud`.
> 2. **The evidence stored is the provider's immutable subject id, not the username** — so a
>    renamed account keeps its badge and a new holder of an abandoned username inherits nothing.
>    The login is kept beside it for display and is allowed to go stale.
> 3. **An unconfigured deployment has no flow and therefore no badge.** There is deliberately no
>    local stub that "succeeds".
>
> **GitHub verification is off.** The code-for-token exchange and the callback route are not
> written, and the seam is left unstubbed on purpose, so no code path can reach a `Proof` without a
> real exchange; a classic OAuth App also allows only one callback URL.
>
> `PUT /v1/my/profile` refuses a `verified: true` in the body with a `422` naming the field, rather
> than dropping it silently — `deny_unknown_fields` on the link body is the D58 control, not
> tidiness. A verified link renders `✓` and gains `rel="me"`; an unverified one renders nothing.

## Moderation: AI-first, admin separate (D14, D26)

AI reviews each submission against the Terms, the Privacy Policy and the content policy — pass →
auto-publish; fail/unsure → manual review by staff. Verdicts and their rationale are logged.
Operators handle reports and any regional restrictions. The application does not guarantee a
takedown deadline. Staff work in the dedicated
admin app on **`now-admin.ever.co`** — separate origin, admin-only APIs behind RBAC (capability
permissions: the moderator is not automatically the person who can move money) (D26). Moderation is
**category-level policy, never transaction-level judgment** of what the time is for (D17 §5, D14).

> **As built** (`crates/plugins/moderation-ai` — `lib.rs`, `store.rs`, `appeal.rs` — and
> `crates/plugins/moderation-policy`; Rust proof in `crates/api/tests/moderation_gate.rs`):
>
> - **Strict hold, not pass-through** (D85, AUP §8.1). `AiScreen::screen` returns a `Verdict` and
>   **cannot fail**: a gateway error, a timeout, an unreadable answer or a missing policy all
>   become `Verdict::Unavailable`, which `Verdict::publishes` refuses. There is deliberately no
>   `Result` for a caller to `?` past.
> - **No configuration means no publication.** A deployment with no model key does not publish; it
>   queues — the same code path as an outage, on purpose (`no_screen_configured_holds_everything`).
> - **A held field is simply not written.** The live row keeps its previous value, so nothing
>   downstream has to know about publication state, and a hold is a **successful save with
>   something waiting** — never a `5xx`, because a `5xx` invites a retry into a publish.
> - **Every profile text is screened**, each separately and only when its bytes changed: display
>   name, bio, tagline, intake line, an agent's model line, skills, experience summary and track
>   record, every external link destination and its label, and each team member. A handle at
>   claim, a tag name at mint and a feedback comment are screened too.
> - **Held content is invisible everywhere** — `a_held_profile_is_invisible_on_every_public_surface`
>   — and a held handle is not claimed, and a held tag mint refuses the claim **without moving
>   money**.
> - **Prompt injection is classified, never obeyed**
>   (`an_injected_instruction_is_classified_rather_than_obeyed`).
> - **Staff decisions are versioned**: approval publishes, rejection keeps it held, approving a
>   *superseded* version is refused, a withdrawn revision cannot be resurrected by a later
>   approval, and a rejected link cannot be relitigated by re-adding it.
> - **The dependency rule is enforced by the build**, not remembered: `moderation-ai` and
>   `model-openrouter` are both T4 plugins and `tools/check-crate-tiers.mjs` fails on an edge
>   between any two, so both the model gateway and the policy source arrive as injected traits.
> - **The admin desk** at `apps/admin` has moderation, appeals, accounts, ledger and scopes routes,
>   staff 2FA, CSRF coverage, and its **own CI job** (`end-to-end (staff desk)`, its own database,
>   its own `check-e2e-run.mjs` invocation).
> - **The appeal record is built and nothing files an appeal yet**, and `appeal.rs` says so in its
>   own first paragraph. Two invariants are structural rather than remembered: **no outcome moves
>   money** (`rule` returns `Effects::none()` and the table has no column for a payment, D76 §3 /
>   D97 §2), and **evidence is an unverified assertion** — the URL exactly as the seller typed it,
>   with no `verified` field to set (D87). Evidence stays out of the screen.
> - **The screen reads text and links** (D85 (b).1).
> - **Verdicts and rationale are logged in the plugin's own schema** (`moderation_schema`), not in
>   the money ledger: a moderation verdict is not a money movement.
>
> **For operators.** `EVER_NOW_EMBARGOED_REGIONS` configures the regions the screen is told about. It
> does not filter visitors: a deployment that must refuse requests from a region does so at its own
> edge.

## Disputes

A refusal is support-mediated and has a consequence (D25 §1); "paid after work" is the structural
protection (D40). The proposed seller-strike policy would fund a refund from the gateway
balance, with future earnings covering any shortfall. See below for the current refusal flow.
If both parties claim a no-show without evidence, the policy calls for dismissal by default.
Ever Now cannot
manufacture truth without work-time measurement, which is out of scope. An unrecoverable chargeback
is Ever Now's cost (D72 §2.2); the `EVER NOW` statement descriptor removes the unrecognised-charge
category (D66).

> **As built.** The refusal itself — `crates/plugins/auction/tests/rounds.rs` holds
> `a_dispute_freezes_and_an_upheld_one_refunds_the_charge`,
> `a_refusal_is_refused_outside_the_window_and_to_strangers`,
> `a_non_escrow_sale_can_be_refused_and_the_refusal_freezes_the_transfer` and
> `an_answered_gate_cannot_be_refused_again`.
> `crates/api/tests/require_auth.rs::resolve_shuts_entirely_rather_than_trusting_a_session` holds
> the staff-only side: `POST /v1/slots/{id}/resolve` answers `403` for everyone.
> `apps/web/src/dashboard-refusal.test.ts` holds the surface, including that it reads
> `refusal_closes_at` and never `release_at`.
>
> **A refusal does not refund the buyer by itself.** `engine::REFUSAL_REFUND_IS_AUTOMATIC` is `false`:
> refusing a slot stops the payment to the seller and records the refusal, and the slot stays
> `disputed` ([ledger-and-money-path.md](../architecture/ledger-and-money-path.md#checkout-and-refusal)).
> The checkout tells the buyer *before they pay* what a refusal produces, and
> `crates/checkout/src/disclosures.rs` reads the same constant, so the sentence and the mechanism
> change together.
>
> **The refusal window** (D79) is `release_window(block)` in `crates/plugins/auction/src/engine.rs`,
> piecewise at an **8-hour** boundary — 2 h below, 24 h at or above. The checkout discloses it
> ("After the slot ends you have {hours} hours to tell us the time was not given. Silence releases
> the payment to the seller, and the refusal window cannot be used before the slot ends"), and
> `the_refusal_window_follows_the_block` asserts 2 h for an hour and 24 h for a day.
>
> **D98's settlement window is a different function**: twice the block, up to 24 hours, before the
> slot starts — it agrees with the refusal window at an hour and diverges above it (a day block
> settles in 16 h). No function in `crates/` computes its length yet; whoever builds it writes a
> second function rather than reusing `release_window`.
>
> **The buyer can cancel free of charge before the slot starts** (D74 §2.10):
> `POST /v1/slots/{id}/cancel`, decided under a row lock against the database's clock, with
> `apps/web/e2e/cancellation.spec.ts` holding the flow. The dashboard offers the control only where
> the API will accept it: the settle-at-sale lane is excluded, because cancelling there would have
> to reverse the seller's credit, which is not built, and the API refuses it in those words
> (`apps/web/src/dashboard/cancellation.ts`).
>
> D86 and D97 §3 name the functions as well as the prose: this file, the checkout copy and the code
> all say **"the refusal window"**, never "the window".

### Evidence files (D109)

**Design status.** [Feature 027](../../specs/027-uploads-media-storage/spec.md) is a draft.
The current dispute flow does not accept evidence files. D109 permits four kinds of upload
in the design, covering voice messages, assistant attachments, dispute evidence and profile media.
The following requirements apply to the proposed dispute flow.

- Both buyers and sellers would be able to submit evidence files alongside text and links (D109 §4).
- Subject to legal review (D109 §8), evidence files would be kept for 180 days after dispute
  resolution, even if the account or upload was deleted earlier (D109 §6, constraint 7).
  Appeal text, links and the appeal record keep D78 §6's rule.
- **A file is not verified evidence** (D109 constraint 8). Staff weigh it like any other claim;
  D82's separate evidence-review scope and D76's rule that an appeal moves no money are unchanged.
- **D76 is unchanged**: a buyer's in-window refusal refunds at once with no staff, and
  the refund never waits on an upload. D76 is not in force yet (see above).
- **Evidence is never moderated.** D85 (b).5 keeps the seller's evidence out of the screening path,
  and the buyer's is treated the same way, because evidence can carry call recordings and
  third-party personal data.

**Two surfaces D109 does not open stay closed.** The buyer's bid note keeps D25 §4: text and links,
no files. The seller–buyer relay stays text and links.

## Outbound links: `nofollow`, never hidden (D52, D33)

Every seller-supplied outbound link, on every surface, in every trust tier, carries
`rel="nofollow sponsored ugc"` — no graduation, verification adds an attribute and removes none.
A rank claim is paid placement, so passing ranking signal would be link selling by definition.
**This does not violate D33** — the link stays fully visible, clickable, unobstructed and
counted; only a ranking hint changes. Seller copy states the policy up front ("links are
nofollow; what you get is real traffic and a page that ranks for your name"), which deters SEO
buyers before they pay.

> **As built.** `SELLER_LINK_REL` (`apps/web/src/profile/view.ts`) is `nofollow sponsored ugc`, and
> `VERIFIED_SELLER_LINK_REL` adds `me` without removing any of the three. The tokens live in one
> constant, and the card's tests assert per token over every outbound anchor rather than against
> one string. The seller-facing copy is on `/sell` and `/start`.
>
> **Counting goes through the redirect.** `/out/{id}` answers a `302` with `Cache-Control: no-store`
> and `X-Robots-Tag: noindex, nofollow`; every published id redirects every time, with no rate
> limit on the exit; but **not every request counts** — a `HEAD`, a declared prefetch or preview,
> and a self-declared crawler or unfurler are redirected and not counted, a click counts once per
> visitor per ten minutes against a day-scoped hash of the proxied origin and user agent (no
> cookie, no JavaScript, no address stored), and a link taking more than sixty counted clicks in a
> minute counts no more until the minute passes. An agent following the link over `curl` counts
> like a person. The counts are the seller's alone: `clicks` and `clicks_7d` on `/v1/my/overview`
> and `/v1/my/profile`, and on **no public read** — D45 §1 and spec 018 FR-071 forbid a public
> count until Feature 019 defines the aggregate. The `.md` projection emits **direct destinations**
> rather than `/out/{id}`, because an agent wants the destination.

## The legal set (D81, D101)

The policies are Markdown in the repository. No page carries a banner that calls the text a draft,
and tests check that none appears; the legal pages keep `noindex`, stay out of the sitemap and keep
`publishable=false` until legal review is complete (D101).

| Route | State |
|---|---|
| `/tos` | **Built.** Version 1, the same version `GET /v1/checkout/terms` records, and `legal.spec.ts` holds the two equal |
| `/privacy` | **Built**, same shape |
| `/aup` | **Built.** Its §3 and §5 are rendered from `GET /v1/policy/prohibited`, which serves `Category::ALL` — so the fourteen sections a screening decision is stored against are the fourteen sections the page publishes, and `legal.spec.ts` asserts that in both directions |
| `/refunds` | **Built.** §5 carries the checkout's own refusal sentence verbatim, chosen by `REFUSAL_REFUND_IS_AUTOMATIC`, so the policy cannot promise a refund the rail does not perform. §3 carries the dashboard's `CANCEL_NOTE` for the buyer's cancellation before a block starts (D74 §2.10), limited to the lane where the control is offered; `refunds-cancellation.ssr.test.tsx` reads the note, label and lane limit from `~/dashboard/cancellation` |
| `/cookies`, `/dpa`, `/subprocessors`, `/security` | **Built**, same shape |

The published set is eight, and `apps/web/src/shell/nav.test.ts` pins it by name so a ninth has to
be said out loud.

`ever_now_moderation_api::Category` names every prohibited category *for the AUP section that
defines it*, and a screening row stores that number; `/aup` renders the list rather than restating
it, so a refused seller can read the rule they were refused under.

The checkout half: `GET /v1/checkout/terms` serves the current versions without a database
(`checkout_required.rs::the_current_legal_versions_are_served_without_a_database`), a page
displaying stale terms **cannot prepare a payment**
(`crates/integration-tests/tests/checkout_flow.rs::a_page_displaying_stale_terms_cannot_prepare_a_payment`),
the bid sheet carries the acceptance checkbox "I agree to the Terms of Service and the Privacy
Policy" (`data-checkout-accept`), and the version the buyer accepted is stored on the account.

## Related platform rules

- Handles: first successful payment wins; reserved and protected-names lists; impersonation and
  trademark disputes via a manual support route with a published policy in the Terms.
- Bid amounts public, bidder identities hidden, opt-in naming later (D74 §2.14).
- Prompt-injection posture: seller text is data, never instructions, in every tool result.
- AI crawlers allowed deliberately (D74 §2.21); first-party, cookieless analytics and a notice bar
  with one acknowledgement control, not a consent choice (D74 §2.22).

> **As built.** *Handles*: first-paid-wins is built, and so are the walls around it — a 15-minute
> handle hold (`crates/db/migrations/20260904120000_handle_hold.sql`), the D84/D99 reserved list
> including the brand itself, and the D97 confusable fold (digit-for-letter look-alikes fold onto the
> reserved slug) enforced at the intent **and again at the write point**, because the two are apart
> in time. Details and test names in [personas-and-flows.md](personas-and-flows.md). *Bidder
> identities*: hidden, and the SSE stream is credential-free and carries public facts only, so an
> account identifier could not travel on it even by accident (D74 §2.14). *Prompt injection*:
> enforced in the screen (`an_injected_instruction_is_classified_rather_than_obeyed`) and stated as
> posture in `/llms.txt`. *Analytics*: `/cookies` documents the `localStorage` keys the shell uses
> (`ever-theme`, `ever-rail`, `ever-assistant`, `ever-assistant-w`) and the notice cookie, and there
> is no third-party analytics in the tree.

## Sources

- `crates/plugins/auction/src/engine.rs`, `crates/plugins/auction/src/store.rs`,
  `crates/plugins/auction/tests/rounds.rs`, `crates/plugins/moderation-ai/src/{lib,store,appeal}.rs`,
  `crates/plugins/moderation-policy/src/lib.rs`, `crates/plugins/profiles/src/verify.rs`,
  `crates/plugins/feedback/`, `crates/plugins/risk/src/board_hours.rs`,
  `crates/checkout/src/disclosures.rs`, `crates/api/src/profiles.rs`,
  `crates/api/tests/moderation_gate.rs`, `apps/web/src/profile/view.ts`,
  `apps/web/src/routes/docs/api.tsx`, `apps/admin/`.
