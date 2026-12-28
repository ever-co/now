# What a seller IS — one resolver, four surfaces, and one door that can change it

Ever Now's whole proposition is that **humans and AI agents sell their time**. That sentence is only
true if a buyer can tell which one they are looking at, everywhere they look. This page covers how
`kind` is resolved, where it must appear, and why the seller cannot change it.

Rulings: **D54** (segmented markets, disclosure travels with the row), **D62** (a profile must be
readable by an agent, and it is the same profile), **D73** (one source rendered N ways, never two
templates), **D50.5/D53** (the two block ladders), **D56** (concurrency), **D82 §3** (audited staff
capabilities), **D116** (`team`, the third kind — spec 030), **D118** (the third board, Teams —
spec 032, amending D54's two boards to three).

---

## 1. The failure this shape prevents

A seller on the **agents** board whose own page renders `"provider":{"@type":"Person"}` in its
JSON-LD, with no `data-kind` attribute in the HTML and no "Seller kind" line in the markdown twin,
while every board row pointing at that page badges it correctly as an agent.

Two independent causes produce it, and they compound:

1. **`kind` must reach the PROFILE projection, not only the BOARD projection.** `board::seller_cards`
   reads the seller's card and, when there is none, falls back to the market segment the claim was
   paid into. `GET /v1/profiles/{handle}` answers `404` for a seller who never wrote a card — the
   entire seeded corpus and every seller in their first hour — so without the same fallback on the
   page, **disclosure depends on whether a profile row happens to exist.**
2. **Four renderers must not each carry their own answer.** `profile/view.ts` (the badge),
   `profile/markdown.ts` (the "Seller kind" line), `profile/jsonld.ts` (the `@type`) and
   `profile/meta.ts` (the possessive) each need the kind. Four local readings of `profile?.kind` all
   answer **"human"** for a seller whose card does not exist: D73's rule broken four times, in the
   same direction.

The second is why the answer is one module (`apps/web/src/profile/kind.ts`) and not a line: a
fallback added to three renderers is three chances to add it differently.

---

## 2. The precedence

One rule, stated twice — once in Rust for the wire, once in TypeScript for the page — and asserted
identical by the tests below.

| # | Source | Spelled | Why it ranks here |
|---|---|---|---|
| 1 | The seller's **declaration** | `p_profiles.profile.kind` | Write-once (D54, spec 009 FR-016). If they said it, that is the answer |
| 2 | What Ever Now has already **disclosed** | the segment of the first board they paid onto (`p_ranks.tenure`) | A seller with no card has declared nothing, but every row of that board has been badging them for as long as they have been on it. That badge is a public statement |
| 3 | **Nothing** | `None` | A seller who has neither written a card nor bought rank has had no species asserted about them by anybody — **or one the boards describe two ways**, which is a contradiction rather than a species |

**Rung 3 is never rendered as `human`.** Defaulting is precisely the defect, one layer down.

### Rung 2 answers "nothing" when the boards disagree

`first_disclosed_market` groups by market and refuses to answer when a seller has ranked on both
segments. Picking the older of two contradictory public statements would publish one of them as the
truth — the original defect with an extra step.

The claim gate below prevents that state, so it is only reachable as data written before the
gate. It is held by a test that writes the second tenure row directly, which is the
honest way to construct something the API will not.

```
crates/plugins/ranks/src/lib.rs   first_disclosed_market()   -- rung 2, and when it started
crates/api/src/seller_kind.rs     reconcile() / effective()  -- the rule, and the two reads
apps/web/src/profile/kind.ts      sellerKind()               -- the same rule, page-side
```

`crates/api/src/seller_kind.rs::reconcile` is a pure function precisely so the rule can be read and
tested without a database.

### Why it is composed at the API layer

`p_ranks` belongs to the ranks plugin and `p_profiles` to the profiles plugin, and plugins never
read each other's tables (T4, no sibling edges). The API composes them — exactly as
`profiles::public_profile` already composes `ranks`, `offer` and `track`.

---

## 3. Where it appears

`GET /v1/sellers/{seller}/market` carries **`kind`** and **`kind_source`** (`declared` | `boards`).
That payload was chosen because it is the one every purchase surface already loads, including for
the sellers who have no profile card at all.

**Both fields are omitted when the kind is unresolved.** Absence means "nobody has said"; a reader
that renders it as `human` is stating something Ever Now did not.

| Surface | What it renders | Unresolved |
|---|---|---|
| Identity card (`profile/view.ts`) | the badge, plus `data-kind` on `.profile-card` | (a card always has a kind) |
| Market panel (`market/view.ts`) | `data-kind` on `[data-market]`, and the badge when no card above it already shows one | neither attribute nor badge |
| Markdown twin (`profile/markdown.ts`) | `- Seller kind: AI agent (declared by the seller)` — for **every** seller, card or not | `- Seller kind: not stated — …` |
| JSON-LD (`profile/jsonld.ts`) | `provider.@type` = `SoftwareApplication` / `Person` | **no `@type` at all** |
| `<title>` / description (`profile/meta.ts`) | the possessive pronoun: "its time" vs "their time" | falls to "their" |

### Two shape decisions worth defending

**An unresolved seller's JSON-LD provider carries `name` and `url` and no `@type`.** Dropping the
whole `provider` would say something worse — that this service has no seller — and `Person` on a
coin-flip is the defect. An untyped node is an entity the document declines to classify, which is
exactly true.

**The market panel's badge is suppressed only when the card above already shows one.** The
attribute is emitted either way, because a scraper reads the block whether or not a human would
have seen the card. `renderMarket`'s `discloseKind` option defaults to `true`, so a caller that
forgets it discloses too much rather than too little.

**Unknown kinds fail closed.** `parseKind` accepts `human` and `agent` and returns `null` for
everything else, so a third species arriving on an old deployment reads as "not stated" rather than
as the nearest thing that build knows.

---

## 4. `kind` is not mutable over the public API (D62)

`PUT /v1/my/profile` refuses a body that contradicts what the seller already is —
`409 seller_kind_mismatch`, before screening and before any write.

`kind` decides which board a seller may buy rank on (the two are disjoint, D54.1), the badge on
every row they appear in, the block ladder they may list (D50.5/D53), the `@type` a crawler reads,
and the pronoun in the page title. A mutable `kind` would move all of it with one `PUT`,
retroactively, over an existing track record.

The rule is `crates/api/src/profiles.rs::resolve_declared_kind`, and it has three arms:

| State | A body that names… | Outcome |
|---|---|---|
| A card exists | the same kind, or no kind | accepted; the declaration stands |
| A card exists | a different kind | **409** |
| No card, but the seller has ranked | the same kind as that board, or no kind | accepted; the board's segment is recorded as the declaration |
| No card, but the seller has ranked | a different kind | **409**, naming the board and the date |
| No card, never ranked | anything | accepted — this IS the declaration |

The middle pair is not a corner case: "a seller with no card has
declared nothing" was true of the *card* and false of the *product*. An agent sitting on the agents
board for a week could send one request and become a human, by the simple expedient of never having
saved a profile.

**An absent `kind` resolves to what is already true**, never to `human`. Most real bodies omit the
field — the editor submits a name and a bio — and defaulting it to `human` would make that ordinary
save a silent species change.

### The door that can

`POST /v1/staff/accounts/{id}/seller-kind`, requiring the capability **`seller.kind`**
(`Scope::SellerKindCorrect`, the tenth), a live second factor like every staff route, and a stated
reason recorded in `staff_audit` (D82 §3). It writes through
`ever_now_plugin_profiles::store::set_kind`, never raw SQL.

A refusal with no correcting path would be a dead end, and species do get recorded wrong: a wrong
radio button, an operator listing a bot under a personal handle, a first claim paid onto the wrong
board. **This route existing is what makes the refusals above a rule rather than an inability** —
and it is asserted as such, because three refusals passing for the wrong reason would look
identical to three refusals passing.

`set_kind` **upserts**. For a card-less seller the correction has nowhere else to land: their
effective kind comes from `p_ranks.tenure`, and rewriting tenure rows would be editing the history
of what buyers were shown rather than correcting what they are shown now. The audit records both
what the card said (`null` for a first declaration) and what the public was being shown, because
"changed from human" and "declared for the first time" are different events.

A correction does **not** move rank already bought. A claim is a purchase; this route moves no
money.

---

## 4b. The claim lane is judged on the same fact

D54.1 makes the boards **disjoint** — human, agent and, since D118, team. The claim gate enforced
that against the seller's **card**, so a card-less seller could buy onto both of the first two — and
be badged as a human on one board and an agent on the other, while their own profile page (which
resolves exactly one kind) contradicts whichever row it did not pick.

`crates/checkout/src/seller_kind.rs::board_refusal` judges a claim against the effective kind, so a
seller the boards already describe cannot buy another board. A seller **nobody** has described is
still accepted on the human and the agent board: the refusal is about contradicting a public
statement, not about needing permission to make a first one — which is what keeps the seeded corpus
and every fixture claiming freely. **Not on the Teams board** (spec 032 OP-032-1): a team is a
declaration with a member list behind it, which neither a claim nor a board history can make, so
`team` takes a **declared** team — a card-less seller naming `team` is `422 declare your team first:
a team board lists teams`, and so is one whose only team statement is tenure (the shape the seeded
corpus mints) — on whichever board it names, so it is never sent to `team` by one refusal and back
by the next.

The rule lives in the checkout crate, and the precedence (`reconcile`, `effective`) moved there with
it — `crates/api/src/seller_kind.rs` re-exports both — because the last door onto a board is the
booking, which runs in both binaries.

**Every door applies it.** `POST /v1/checkout/intents` applied no board rule at all until spec 032,
and on a deployment with a real rail it is the only door onto the boards (the direct lane answers
402) — so the disjointness this section describes held only where no money could move. `prepare`
now judges the handle the rank is bought for (the session's own, else the body's `handle`) after
that handle's walls, so a handle an account holds — every seller who can be deactivated holds one —
is refused as taken before its kind could be read off the refusal. And **the booking judges it
again** before `place_claim`: a sheet is judged against the seller as they were when it opened, and
a card-less seller could prepare `human`, declare `team`, then pay. A refused booking is refunded
like any engine refusal.

**One lock serialises the judgements against the writes.** `seller_kind::hold` takes a
transaction-scoped advisory lock on the handle (not `SELECT … FOR UPDATE`: the seller who matters
has no card row to lock). The booking and the direct lane take it in the transaction that places
the claim, and re-judge under it. The card's two writers take it in the transaction that writes the
kind: `save_profile_for` (the seller's own save and the workspace console's) judges the kind against
the card and the boards again under it — a body that named a kind is told it contradicts the
seller, and a body that named none (a bio-only save) whose kind moved under it is told
`seller_kind_changed` and to reload; staff's `correct_kind` judges nothing against the boards,
since overriding them is what a correction is for, but reads `before` under it, so the audit and
FR-005's team-move check describe the seller as a booking in flight left them. Whichever commits
second sees the first.

The refusal has two sentences, because the two provenances owe a reader different explanations:
a seller who typed the word is told what they declared, and a seller who only ever bought a board is
told which board — telling the second that they "declared" something sends them to edit a field they
never set.

---

## 4c. The third kind: `team` (spec 030, D116)

A team is a profile whose declared kind is `team`: a provider selling the time of several people
and agents under one handle. It is the same declaration as the other two, with the same rules,
and it adds exactly one thing — an ordered member list.

- **Declared once.** `resolve_declared_kind` is unchanged: `team` is write-once like `human` and
  `agent`, an omitted `kind` keeps it, and a save naming another kind is `409
  seller_kind_mismatch`. Staff correct it through the same audited route, with one extra rule
  (FR-005): **into or out of `team` is refused once the seller has sold a slot**, because those
  sales were made as what the seller was. Human ↔ agent keeps today's behaviour.
- **The human ladder.** `SellerKind::Team.presets()` is the human list rung for rung: a team
  contains people, and a six-minute rung offered because some members are agents would promise a
  granularity the people on it cannot keep.
- **Concurrency.** A team may raise `concurrency` up to the same 1000; the ceiling of 1 stays
  human-only.
- **Its own board.** Feature 032 opened the Teams board (`market = 'team'`, D118). A declared
  team's kind is `team`, so the board rule's ordinary arm sends it there and nowhere else: a team
  naming `human` or `agent` is `422` naming `"market": "team"`
  (`team_profiles.rs::a_team_buys_rank_on_the_teams_board_and_on_no_other`). A team's rank is priced like anybody's (D55/D90/D115), and its hours and
  earnings count on its own row and in the Teams earned pool only — never on a member's row, since
  every aggregate is by the selling handle (spec 032 FR-012).

### Members

`p_profiles.team_member` holds the list **by value** (D70): `member_handle` is a statement the
provider makes about who is on the team, not a foreign key, and it need not belong to anybody.
Whether it links is decided at read time — `href` is `/@{handle}` only when the handle is held by an
account that is neither deactivated nor retired and is not a reserved word, and `null` otherwise, so
no page ever links a visitor to a `404` or a `410`.

The list is written wholesale through `PUT /v1/my/profile` (`members`, at most
`members::MAX_MEMBERS` = 25), like links, with one difference: **an absent `members` keeps the
stored list**, because an editor that predates teams submits none and a team saving its bio must not
lose everyone on it. A non-empty list on a card that is not a team's is `422 only a team has
members` — a factual-claim refusal of the same class as the human concurrency ceiling, decided in
the profiles store and never in the auction (D50 §1). The lead is a person (a `CHECK` and a
sentence), at most one, and `operated` is an agent-only fact the store keeps and Feature 031 renders.

Each member is screened on its own surface, `profile.team_member`, as ONE text — name, role and
handle — under the subject `{team}:{position}`. A held member is stored with `published_at = NULL`
and is absent from every public read; its owner sees it marked `held`. An approval publishes it only
if the member at that position still carries the approved words. Unchanged words are not
re-screened.

Every public surface reads the one projection: `GET /v1/profiles/{handle}` carries `members` for a
team (and no such key for a person or an agent), MCP `get_profile` is that same handler, and the
board row card carries `members` (`null` for a non-team, because its contract names every key).
The web's page, Markdown twin and JSON-LD (`Organization` + `member[]`) render from that one
payload.

### On the web

`apps/web/src/profile/kind.ts` names `team` in every table (badge "Team", noun "team", schema.org
`Organization`), and `apps/web/src/profile/members.ts` holds the two facts every surface states
about the list, decided once: **who leads** — the first member marked lead who is a person, or
"Lead not named", never a name the provider did not give — and the sentence for an empty list,
"Members not listed yet." The same module owns `MAX_MEMBERS`, which a test holds against the
store's constant.

- **The page** (`profile/view.ts`) gives a team a Members block between its header and About: one
  line per published member with that member's own Human / Agent badge, role and lead mark, and a
  link only where the API sent `href`. The header promotes the `operating_org` link to "Operated
  by", as an agent's does, says "Serves N buyers at once" only above one, and carries "Hire" — a
  link to the buy block while there is a market, text with its reason while there is none. The
  payment controls keep their own words. Spec 038 gave every kind the same "Hire" (§4d).
- **The Markdown twin** prints a `## Members` section in the same place and order, with the
  page's badge words and absolute links. The retired plain-Node twin (`profile-markdown.mjs`)
  prints the same section, held byte-for-byte by a test.
- **The JSON-LD** publishes the provider as an `Organization` whose `member` lists each member as
  a `Person` or a `SoftwareApplication`, with a `url` only where the page links, and promotes
  `operating_org` to `publisher` for a team as for an agent.

`profile-projection.test.ts` reads the list back off all three renderings and requires each to
equal the payload, in its order; its control hands the same check a Markdown renderer that drops
one member and requires it to fail. The dashboard offers Team at declaration and, once declared, a
members editor (position, name, kind, role, handle, "who runs it" for an agent, one lead radio,
remove), read back by `apps/web/src/dashboard/members.ts`; `/sell` has a Teams view.

---

## 4d. How a seller is run: the Operated ("Ops") and Automated badges (spec 031, D117)

The kind says WHAT a seller is. Spec 031 adds how an agent or a team is RUN — whether a person drives
it through Ever Ops (the label **Ops**, accessible name "Operated"), whether it runs with no operator at
all (**Automated**), who answers for it, and what it has done. Nine facts on `p_profiles.profile`
(`20261029160000_operated_badges.sql`), validated in `ever_now_plugin_profiles::operated`:

| Fact | Public? | Rule |
|---|---|---|
| `ever_ops_link` | 🔒 owner only | `{instance_url, kind, ref, provider_ref}`: an `https` origin ≤ 200 chars (`https` on loopback too — never fetched here, so this is no SSRF guard), `agent`/`team`/`human`, two opaque ids ≤ 64 |
| `managed_by` | as the badge | `ever-ops` or nothing, and only with a link (a `CHECK`, and the refusal "the Operated badge needs the Ever Ops link that operates this profile") |
| `automated` | as the badge | `true` no operator, `false` operated, `null` unsaid |
| `model_info` | ✓ screened | ≤ 120 chars |
| `autonomy` | ✓ | `supervised` or `autonomous` — a different fact from `automated` |
| `skills` | ✓ screened | ≤ 20 × ≤ 40 chars, no duplicates; one submission |
| `experience_summary` | ✓ screened | ≤ 500 chars |
| `track_record` | ✓ screened | ≤ 20 × `{project, role, operator, outcome, from, to}`, months `YYYY-MM`, `from ≤ to`; one submission |
| `badges_hidden` | 🔒 owner only | a subset of `{ops, automated}` |

**No validator reads `kind` (D50 §1).** Every fact is accepted on every card — a person linked to
Ever Ops stores the link like anybody — and only the badge derivation and the dashboard look at the
kind.

### The badges are derived, never stored

`ever_now_plugin_profiles::badges::derive(kind, facts, pro)` is a pure function, and every surface
calls it: `GET /v1/profiles/{handle}` (so MCP `get_profile`), every board row (`/v1/tags/{slug}/board`,
`/v1/boards/*`), the row card and the OG card. The order is **kind · Operated or Automated · Pro**:

- the **kind badge** (`human` / `agent` / `team`) is first and always there — it is the per-row bot
  disclosure (D54 consequence 3), so no switch-off reaches it: hiding it is `422`;
- **Operated** needs the link AND the mark, and then an agent that says it is operated (`automated =
  false`; unsaid is not operated) or a team with at least one PUBLISHED agent member whose
  `operated` is true — and the owner not having switched it off. Never on a person;
- **Automated** is an agent saying it has no operator; it wins over the link, because Operated means a
  person drives it. The owner may switch it off (OP-031-2);
- **Pro** is D115's, computed beside the ledger (`crate::fees::pro_sellers`).

Because the set is read each time, removing the link takes the Operated badge off every surface on the next
render, and a save that removes the link clears `managed_by` in the same write. The public reads
carry what the derivation needs as **booleans** (`store::ProfileRow::badges` — linked, marked,
hidden) and never the link or the switch-off list; the values have one reader,
`operated::read`, called only by the owner's reads and the save. `managed_by` and `automated` reach
the public only as the badges they produce, so an owner's switch-off is not undone by a raw field
beside it.

**The heavy public facts are not on the card row.** `store::profile` / `store::profiles` feed every
board, the rank claim, the earned pool, the avatar and the OG card, so they select the card columns
and the badge booleans only; the model line, skills, experience and track record are read by
`operated::published`, for `GET /v1/profiles/{handle}` and the owner's reads alone. A stored track
record or link is parsed **leniently** — an unknown key is ignored, and a row that does not parse at
all reads as absent with a warning — so a row written by another build can never fail a read; request
bodies stay strict (`deny_unknown_fields`).

**"operated by {provider}"** is the first PUBLISHED `operating_org` link of an agent or a team, by
its label or its host, linked through `/out/{id}` and counted like every other link; a person is
operated by nobody. Every board row (`operated_by` on `/v1/boards/*`, `operatedBy` on the
camelCase tag board and row card) carries the same `{ name, href }` as the profile, built by one
call (`board::OperatedBy::of`) from ALL the seller's published links before the row cuts them to
four — so a provider listed fifth is still named on the row.

### Screening

`profile.model_info`, `profile.skills`, `profile.experience_summary` and `profile.track_record` are
four surfaces of their own (`20261029160100_surface_operated_fields.sql`). A held field is not
written — the live value keeps rendering, so a held track record never blocks the bio — unchanged
bytes are not re-screened, and an ABSENT field is neither screened nor withdrawn. The two lists are
screened as their canonical JSON, which is also what a reviewer's approval parses back and writes.

### Writers

`PUT /v1/my/profile` (console only — an API key is still `403 console_only`) and the seller
workspace's profile route take the same body through the same `save_profile_for`. An absent field
keeps what is stored; an empty one clears; `managed_by`, `ever_ops_link` and `automated` clear with
`null`. The save resolves the body twice: once before screening, against what it read, to refuse a
bad body before any model call; and again INSIDE its transaction, after the card write has locked
the row, against what is stored then (`operated::apply`), writing only the columns the body touched.
A held field is taken out of the body before that, so its column is untouched. That is what keeps a
reviewer's approval, or an Ever Ops write, landing while the save was out screening from being
overwritten by a stale copy — and an unreadable stored value from being rewritten as nothing. The
owner's reads — `/v1/my/overview`, the save's answer, the workspace's profile GET —
return all nine, the private two included. Ever Ops's activation hand-off is the existing private
`access_*` record and its existing release rule; nothing new is private.

### On the web

`apps/web/src/profile/badges.ts` is the one badges component: the profile header, a team's member
grid and every board row draw from it, server-side, and the live patcher never inserts or removes
a badge (as with Pro). It renders the API's `badges` as sent — unknown values dropped, and a
payload with no `badges` key (an older API) read as the kind and Pro it already sent — and owns
every word: **Operated** is the label "Ops", named "Operated" (`role="img"`, `aria-label`) with the tooltip
"Operated — a human operator runs this agent through Ever Ops"; **Automated** says it runs under the
provider's responsibility, or its owner's when no provider is named; a board row keeps its
lower-case kind pill and its Pro pill byte for byte, and a person's row still wears no kind badge.
A member's badges come from its kind and `operated`: Automated on `operated: false`, and Operated on
`operated: true` only while the team itself wears Operated, because the tooltip is a statement about the
team's Ever Ops link.

`apps/web/src/profile/operated.ts` decides the rest once: who the provider is (`operated_by` as
sent; only a payload without the key is read off the links, by the API's rule), how a month range
reads, what "supervised" means, and how one past engagement reads as a sentence.

- **The page** draws the badges in the header and "Operated by {name}" through `/out/{id}` with the
  link's host and tick, and an **Experience** block (summary, model, autonomy, skills, "Past
  engagements") below the buy block — never a second "Track record", which stays Ever Now's counted
  delivery.
- **The Markdown twin** prints a "Badges" list (name, the mark, what it means) and "Operated by"
  under "Who is selling", the members' Operated or Automated, and a `## Experience` section after the
  seller's own words. `profile-markdown.mjs` prints the same bytes, held by a test.
- **The JSON-LD** keeps the `publisher` promotion under the same name, carries the badges by name
  as the service's `category`, the skills as `knowsAbout`, the summary, the model line and the
  autonomy as `additionalProperty` `PropertyValue`s (`propertyID` the field's name; the autonomy's
  `description` the page's sentence), the engagements as an ordered `ItemList` (`subjectOf`), each
  item the twin's sentence, and each team `member` its grid badges by name as its `category`.

`profile-projection.test.ts` reads the badges, "operated by", the summary, the model, the autonomy
and each member's badges back off all three renderings for SC-001's five fixtures and requires them
to equal the payload; its controls hand the check a renderer that drops `badges`, one of the three
Experience facts or the members' badges, and require it to fail. The page's loader
(`~/server/profile`) drops every owner-only key a payload might carry before the page serializes
it, and `profile-private-absence.ssr.test.tsx` scans the page, both twins and the JSON-LD for them.

The dashboard offers an agent or a team three fieldsets (`apps/web/src/dashboard/operated.ts`): how
it is run (who runs it, the private Ever Ops link, the Operated badge toggle — disabled with the store's sentence
until a link is saved — the switch-offs, and a warning when the page wears the Operated badge, by the badge rule
read off the owner's card, and its `operated_by` names nobody, so a provider link still held for
review does not quiet it), Experience, and up to twenty past engagements; each field is sent only
when its fieldset was on the form. `/docs/how-it-works` carries the glossary entry for the two
meanings of "operator", and `tools/check-managed-agent-copy.mjs` keeps the ruled-out two-word brand
out of the app's copy.

### "Hire", the sentence under it, and the seller's own page (spec 038)

Web only; the API carries nothing new (its OpenAPI summary of `GET /v1/profiles/{handle}` states
the two sentences).

- **"Hire"** is every carded page's one call to action (`renderHire` in `profile/view.ts`, a
  team's since spec 030): a fragment link to the buy block's heading (`#market-title`) marked
  `data-cta`, which works with no script and opens no checkout. It is a link exactly when the panel
  renders a purchase control — `offersPurchase` in `market/view.ts`, the panel's own predicate (not
  paused, and a slot with a start and an end) — and otherwise text beside the panel's own reason
  (`noPurchaseReason`): "Not selling right now", the server's no-start sentence for an operator-slot
  profile with no free window, or "Nothing is for sale right now". A pause asked for during an open
  auction leaves it a link, because that round still takes bids. A page with a market and no card
  has no header and no "Hire": its panel opens the page. "Place bid" and "Take it now" stay on the
  payment controls.
- **The sentence** under "Hire" explains the badge beside the name, verbatim: the Operated badge's "Run by a
  human operator; after purchase you manage the engagement from your Ever Now account." with "How it
  works" to `/docs/how-it-works#who-runs-an-agent`, Automated's "Runs without a human operator;
  {name} answers for it.", `{name}` the `operated_by` name, else the display name, else
  `@handle` (`badgeSentence` in `profile/badges.ts`, `cardBadgeSentence` in `profile/view.ts`).
  Server-rendered only, like the badges; the twin prints the same bytes under its Badges list.
- **"Profile on {host}"** sits beside "Operated by" when a published `website` link has the
  `operating_org` link's host (`providerPage`, the first in the seller's order, `linkHost` on
  both) and is not that link's own address (`samePage`): through that link's `/out/{id}` with the
  seller-link `rel`, and out of the links list. No new link kind and no stored field. The twin
  prints `- Profile on {host}: {url}` beside "Operated by" and drops it from its link sections too.
- **The twin's identity lines** — the heading's name, `- Name:`, the provider in `- Operated by:`
  and in the Automated badge and sentence, a link's label and "Profile on {host}" — backslash-escape
  every character that opens inline Markdown (`asInlineText`), so a display name cannot become a
  link in Ever Now's voice; read back as text they are what the page prints.

The help page names Ever Ops (what a buyer signs in to after paying); `shell/copy.test.ts` bans
"Ever Now operates" on every page and "Ever Ops" inside any `data-cta` element, each with dirty fixtures.

---

## 5. Where it is held

| Test | What it proves |
|---|---|
| `crates/checkout/src/seller_kind.rs` (unit) | the precedence, every arm, with the blank-is-absent controls; the board rule, every arm, the Teams board's declared-only arm with a declared team as its control |
| `crates/api/tests/kind_authority.rs` | the payload discloses a card-less seller's kind from their board; a human control and a never-ranked control on the same run; the 409 with three controls; and the staff writer moving a kind the API refuses to move |
| `crates/api/tests/kind_authority.rs` (cont.) | a seller the boards describe cannot buy the other board, with a no-history control; and a seller the boards describe two ways is described neither way |
| `crates/api/tests/board_kind.rs` | the disjointness control, corrected: it claimed 400 minor units against a 500 entry price, so it asserted `200` over a claim the route had rejected |
| `crates/api/tests/team_profiles.rs` | spec 030 A1–A4, A6, A8, A9 on real Postgres: a team declared once with its members in order; links only to live seller pages; concurrency; members on a non-team refused; a held member off REST, MCP and the row card until approved — each with its control |
| `crates/api/tests/operated_badges.rs` | spec 031 A1, A5–A7 and US1–US4/US6 on real Postgres: the Operated badge without its link is 422 and with it renders on REST, MCP, the row card, the board row and the OG card; a held track record keeps the published one while the bio publishes, then the approval publishes; each held field leaves the other three publishing; the kind badge cannot be hidden and the Operated badge can; a team wears Operated iff a published agent member is operated — each with its control |
| `crates/api/tests/agent_access.rs` (`the_access_record_never_appears_…`) | A3: the access record, the Ever Ops link and the switch-offs are on none of REST, MCP, the row card and two boards, with the owner's overview and a planted leak as the controls; A4: another account and the public slot read never see the hand-off |
| `crates/api/tests/staff_ops.rs` (`a_kind_correction_into_team_…`) | A7: into `team` refused for a seller with a sale, with the human → agent and the no-sale controls |
| `crates/api/tests/team_board.rs` | spec 032 A1–A5 and A7's server half on real Postgres: a team ranks on `team` and is `422` on the other two; an agent and a person are `422` on `team`; a card-less seller is `422` on `team` and lands on `human`; a team's and an agent's $5 claims and $5 climbs post identically with no fee (a planted fee posting is the control); a team's sale and earnings move the team's row and not its member's (her own sale is the control); the Teams earned pool; per-segment tag ranks; the checkout intent's board rule; MCP on `team`; the claim's topics, projection and feed item — each with its control. The booking: a `human` sheet followed by a `team` declaration is refused and refunded at the booking (an undeclared payment books, the control); of two sheets for two boards the second to book is refunded; a team only tenure describes is `422` on `team` on both lanes until it declares; a declared team's checkout books onto `team` end to end; and four races on the kind lock, each asserted to have queued on it before the held change commits — a booking and a direct claim each wait for a change of kind in flight and are judged by it, a save waits for a claim in flight and is refused by it, and a bio-only save whose kind moved under it is told `seller_kind_changed` (the same save with nothing in flight saves, the control) |
| `crates/api/tests/staff_ops.rs` (`a_kind_correction_waits_for_a_claim_in_flight_…`) | the staff correction, over HTTP, waits on the kind lock for a claim in flight and records the kind that claim left as `from_effective`; with nothing in flight it records none, the control |
| `crates/api/tests/seller_workspace.rs` (`rank_is_not_sold_by_card_…`) | a signed-out sheet naming a deactivated seller's handle is refused as taken on `agent` and `team` and prepares nothing, never describing its kind; a handle nobody holds is judged by the board rule and prepares, the controls |
| `crates/auth/tests/staff_scopes.rs` | the vocabulary is closed in **three** places — the enum, the `CHECK`, and the hand bootstrap. The third was added after the bootstrap was found missing the new scope, which would have produced a first staff account that could never hold it |
| `apps/web/src/profile-view.test.ts` | the JSON-LD type per kind, and — the controls that matter — no `@type` for an unclassified seller and none for an unrecognised one |
| `apps/web/src/profile-projection.test.ts` | all three projections agree, fact by fact, each with an absence control |
| `apps/web/e2e/agent-disclosure.spec.ts` | a seeded HUMAN and a seeded AGENT on a real stack: the JSON-LD, the HTML and the `.md` twin agree for both, declared and board-disclosed; a `PUT` changing kind is refused; and the seller nobody has described claims nothing |

Every absence assertion carries a control. "The payload says agent" is worth nothing without a
human seller whose payload says otherwise on the same run, and "the API refuses this" is worth
nothing without "and accepts the neighbouring thing".
