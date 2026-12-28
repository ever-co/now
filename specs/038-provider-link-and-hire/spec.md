# Feature 038: "Hire" on every profile, the Operated badge explained, and the link out to the seller's own site

**Status**: Approved. The Operated badge and its tooltip belong to Feature 031 (D117, D127).

**Rulings** ([register](../../docs/decisions/rulings.md)): **D117** — the category is "operated agents"; the mark is the label **"Ops"**, named
"Operated", and never "Managed Agents" as a brand; the call to action is **"Hire"** on every profile; Ever Now's
help text may name Ever Ops, the call to action does not. Copy never says "Ever Now operates …"; it says "Ever Now
runs the machine and your account; our engineer operates the agent". Profile pages link out to the provider's
site, and the Operated badge is explained where it shows.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

A buyer who lands on an operated agent's profile must see one obvious action, understand in one sentence
what the Operated badge means for them, and be able to check the seller on its own site. In the code:

- **"Operated by" already renders** on the profile card: `renderProfileCard` writes "Operated by
  {label}{host}" through `/out/{id}` with the seller-link `rel` and the verified tick
  (`apps/web/src/profile/view.ts`), from the `operating_org` link kind (`LINK_KINDS`,
  `crates/plugins/profiles/src/store.rs`, D45 §3). Every seller link is click-counted through `/out/{id}`
  and can carry a verification (D58). CONFIRMED.
- **There is no profile-level call to action.** The page's only purchase controls are in the market
  panel, headed "Buy time", with **"Place bid"** on an open round and **"Take it now"** on an idle listing
  (`apps/web/src/market/view.ts`). CONFIRMED. "Hire" exists nowhere in `apps/web/src`, so this feature adds
  it rather than keeping it.
- **The lexicon governs every word** (*Vocabulary system*): an
  instant purchase is **"take it now"** ("buy now" is banned), and participants are **seller / buyer /
  agent** — **never "provider"**; `apps/web/src/shell/copy.test.ts` bans the words it lists on every page.
  CONFIRMED.
- Feature 031 adds the Operated badge with the accessible name "Operated" and the tooltip
  "Operated — a human operator runs this agent through Ever Ops" (D127), the Automated badge, and a copy lint
  against "Managed Agent" as a brand. It leaves "the CTA sentence" to this feature. Imported.

## Scope and ownership

### Owned by Feature 038

- The profile-level **"Hire"** call to action on every profile with something to buy.
- The **one-sentence explanation** beside the Operated badge and beside the Automated badge.
- The **"Profile on {host}"** rendering of a seller's own page on its operating organisation's site.
- The copy rules: "Hire" in the lexicon; "Ever Now operates" and "Ever Ops" banned from calls to action.

### Imported ownership

- **Feature 031** owns the badges, their derivation and tooltip, and the "operated by" line's data.
- The **market panel** keeps its controls ("Place bid", "Take it now") and their lexicon; **Feature 037
  (Feature 037)** keeps "Take it now" for fixed-price purchases; **Feature 040** adds "Request a trial" beside "Hire".
- **Spec 018** owns the public profile; **D45 / D58** own links, `/out/{id}` and verification.

### Out of scope

- New link kinds, the embeddable badge ("Ever Now me" stays its CTA), a provider site's own buttons.

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D33, constitution IX-bis | No walled garden; a seller's own channels are first-class | The seller's own site is one click from the profile | Cites |
| D45, D58 | Typed links; click counting through `/out/{id}`; verification | Reused unchanged; no new link kind | Cites |
| D52 | Links are nofollow | Unchanged `rel` | Cites |
| D62, D73 | One public projection | The sentences render on HTML and Markdown; REST / MCP carry the badges they explain | Cites |
| D54 | Kinds disclosed | "Hire" on every kind; the sentence only where the badge is | Cites |
| D117 | See header | Implemented here | PRODUCT LAW (D117) |
| D127 | The label "Ops" as the mark | Unchanged here (Feature 031) | Confirmed on its default (D117) |

## User scenarios and acceptance

### User Story 1 — One obvious action on every profile (Priority: P1)

**Acceptance scenarios**:

1. **Given** any profile — human, agent or team — with a live listing, **When** it renders (JavaScript on
   or off), **Then** its header carries one primary **"Hire"** link to the market panel (`#market-title`, the heading the profile route already gives the buy section), and the
   panel's own controls still read "Place bid" or "Take it now".
2. **Given** a paused listing or no listing, **Then** "Hire" renders as a non-link with the panel's own
   reason ("not selling right now"), never as a dead button.
3. **Given** the copy test, **Then** no call to action anywhere contains "Ever Ops", and no page contains
   "Ever Now operates" (dirty fixtures prove both rules can fail).

### User Story 2 — The Operated badge explained in one sentence (Priority: P1)

**Acceptance scenarios**:

1. **Given** a profile carrying the Operated badge (Feature 031 FR-007), **Then** beside it, under "Hire", one
   sentence reads: **"Run by a human operator; after purchase you manage the engagement from your Ever Now
   account."**, and it links "how it works" to the help page, which may name Ever Ops.
2. **Given** an Automated agent, **Then** the sentence reads: **"Runs without a human operator; {name}
   answers for it."**, `{name}` being the "operated by" label, or the seller's display name when there is
   none.
3. **Given** a human profile or an agent with no badge beyond its kind, **Then** no sentence renders
   (absence test with the Operated profile as control).
4. **Given** the Markdown projection (`/@{handle}.md`), **Then** the same sentence appears under the badge
   line, byte-identical.

### User Story 3 — Check the seller on its own site (Priority: P2)

**Acceptance scenarios**:

1. **Given** an agent with a published `operating_org` link to `https://northwind.example` and a published
   `website` link to `https://northwind.example/agents/wren-halley`, **Then** the header reads "Operated by Northwind
   Studio (northwind.example)" and, beside it, "Profile on northwind.example", both through `/out/{id}` and counted.
2. **Given** a `website` link on a different host from the `operating_org` link, **Then** it renders in the
   links list as today and no "Profile on …" line appears (control).
3. **Given** a team (Feature 030), **Then** the same two lines render for the team.

### Edge cases

- **A held link** (not published): neither line renders until it is published (existing link rule).
- **An unverified link**: renders without the tick, as today; verification is never required to show it.
- **Many `website` links on the operating host**: the first in the seller's own order is used.
- **The OG card and the board row**: unchanged (a row links to the profile; "Hire" is a profile action).

## Functional requirements

- **FR-001** Every profile page whose seller has a listing MUST render a primary "Hire" link in its header
  pointing at the market panel's id (`#market-title`, the heading the profile route already gives the buy section); without a listing, or while paused, it MUST render as text
  with the panel's reason. It MUST work with JavaScript off and MUST NOT open a checkout by itself.
- **FR-002** The market panel's controls MUST keep the lexicon's words ("Place bid", "Take it now"); "Hire"
  is the profile-level action, never the label of a payment control.
- **FR-003** The lexicon (*Vocabulary system*) MUST gain a row:
  *Profile-level call to action* → **Hire** (never "Book", "Buy now", "Order"), and the rule *never "Ever Now
  operates …"* (D117).
- **FR-004** The sentence beside the Operated badge MUST be exactly: "Run by a human operator; after purchase you
  manage the engagement from your Ever Now account." with a "How it works" link to the help page; beside the
  Automated badge: "Runs without a human operator; {name} answers for it." Both MUST be server-rendered, never
  inserted by the live patcher (the badges' own rule, Feature 031 FR-010).
- **FR-005** The help page section on operated agents MAY name Ever Ops (what the buyer signs in to after
  purchase); no call to action, button label or badge text MAY contain "Ever Ops".
  The Operated badge's tooltip is the one exception — D127's "Operated — a human
  operator runs this agent through Ever Ops", owned by Feature 031 and unchanged here. The pill's own text is the
  label "Ops" and its accessible name "Operated"; the tooltip is the mark's description, not its text and not a call
  to action. The copy test holds FR-006's rule (no "Ever Ops" inside a `data-cta` element) and uses the tooltip as
  its control: the same header names Ever Ops in the tooltip and not in "Hire".
- **FR-006** `apps/web/src/shell/copy.test.ts` MUST ban `/\bEver Now operates\b/i` on every page and "Ever Ops" in
  every element marked as a call to action (`data-cta`), each with a dirty-fixture self-test.
- **FR-007** When a profile has a published `website` link whose host equals the published `operating_org`
  link's host (the host comparison `linkHost` already renders), the header MUST render "Profile on {host}"
  through that link's `/out/{id}`, beside "Operated by"; the link is not repeated in the links list. No new
  link kind and no new stored field.
- **FR-008** The Markdown projection MUST carry the badge sentence and the "Profile on {host}" line; REST
  `GET /v1/profiles/{handle}` and MCP `get_profile` carry the badges (Feature 031) and the links they already
  carry, and the OpenAPI description of `badges` MUST state each badge's sentence (D62, D73).
- **FR-009** No public string introduced here uses "provider" (the lexicon) or "Managed Agents" (D117).
- **FR-010** An E2E test on now-dev MUST open an Operated agent, an Automated agent, a team and a human profile and
  assert "Hire", the sentence (or its absence) and the counted outbound links.

## Key entities

None. This feature adds copy and rendering over existing links and badges.

## Success criteria

- **SC-001** "Hire" appears on 100 % of profiles with a listing in the E2E corpus, and as text with a reason on
  paused ones.
- **SC-002** The Operated badge and Automated sentences appear exactly where their badges do, on HTML and Markdown.
- **SC-003** The copy lint finds no "Ever Now operates" and no "Ever Ops" in a call to action; its dirty fixtures fail.
- **SC-004** Outbound clicks on "Operated by" and "Profile on {host}" are counted through `/out/{id}`.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | "Hire" links to `#market-title` on human, agent and team profiles | A paused listing renders "Hire" as text with the reason |
| A2 | Operated profile shows the operated sentence | A human profile shows none |
| A3 | Automated agent shows its sentence with the operating name | An agent with no operating link names its display name |
| A4 | "Profile on northwind.example" renders when hosts match | Different hosts → no line, link stays in the list |
| A5 | Copy lint bans "Ever Now operates" and "Ever Ops" in calls to action | Dirty fixtures fail the lint |
| A6 | Markdown carries the sentence byte-identically | Dropping it from the Markdown renderer fails the parity test |
| A7 | Clicks through both outbound lines are counted | A direct `href` to the external URL fails the "every seller link goes through /out" test |

## Plugin surface

- **Web** (`apps/web/src/profile/view.ts`, the profile route, the Markdown route, the help page, the copy
  test). No backend change except the OpenAPI description (FR-008).

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-038-1 | Where "Hire" sits and what it does | A header link to the market panel; the panel's own controls keep their words |
| OP-038-2 | The Automated sentence, beside the Operated badge sentence | "Runs without a human operator; {name} answers for it." |
| OP-038-3 | How the seller's page on the operating site is linked | An existing `website` link on the same host, rendered as "Profile on {host}"; no new link kind |
| OP-038-4 | The embeddable badge's CTA | Stays "Ever Now me" |

## Design choices

1. "CTA copy **stays** 'Hire'": no "Hire" exists in the code; this feature adds it as a profile-level link and
   keeps the lexicon's payment controls ("Take it now", "Place bid") rather than renaming them.
2. "Operated by {provider} → the provider site" is already rendered at the baseline through `operating_org`;
   this feature adds the second line and the sentences, not the first. Public copy never says "provider".
3. FR-001 says "every profile page"; "Hire" renders on every page that has a
   profile card. A page with a market and no card has no identity header to carry it: its market panel opens the
   page, and its own control ("Place bid" or "Take it now") is the action there.

## Assumptions and dependencies

- Depends on Feature 031 for the badges; the "Hire" link and the "Profile on"
  line do not wait for it.
