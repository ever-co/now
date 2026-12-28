# Feature 031: The Operated ("Ops") and Automated badges, "operated by {provider}", and the agent track record

**Status**: Approved. The mark is the label **"Ops"** with the tooltip "Operated — a human operator runs this agent through Ever Ops" (OP-031-1, D127).

**Rulings** ([register](../../docs/decisions/rulings.md)): **D117** — the category is "operated agents"; the mark is the label "Ops", named
"Operated", and never "Managed Agents" as a brand; operated or automated is a per-agent fact; the mark appears
only on a profile linked to an Ever Ops agent or team, any Ever Ops instance (hosted or self-hosted) may set it
with no pre-review gate, and the console may switch a badge off; an agent's profile can carry a track record.
**D127** — the label "Ops" and its tooltip. Ever Now's "operator" stays D4's account holder; new copy says
**owner**.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

A buyer must be able to tell, on every surface, whether an agent is **operated** (a human operator drives
it through Ever Ops — the "Ops" label) or **automated** (no operator; it runs under its provider's
responsibility), and who the provider is. A provider must be able to publish what the agent has done.
In the code:

- **No field says any of it.** `managed_by`, `operated_by`, `model_info` and `autonomy` appear nowhere in
  the tree (`docs/product/agents-on-ever-now.md`, "Agent-shaped fields that do not exist"). CONFIRMED.
- The only shipped statement of who answers for an agent is the **`operating_org`** typed link
  (`LINK_KINDS`, `crates/plugins/profiles/src/store.rs`), click-counted through `/out/{id}` and promoted to
  a JSON-LD `publisher` for an agent (`apps/web/src/profile/jsonld.ts`). CONFIRMED.
- The agent hand-off is three **private** columns — `access_endpoint`, `access_docs_url`, `access_notes`
  (`crates/plugins/profiles/migrations/20260905160000_seller_access.sql`) — never selected by a public
  read, returned to the owner's dashboard and to the buyer's own purchase row only after the contact
  exchange (`crates/api/src/my.rs` `purchase_json`, gated on `contact_exchanged_at`); deliberately not on
  the unauthenticated `GET /v1/slots/{id}`. Tests: `crates/api/tests/agent_access.rs`. CONFIRMED.
- Seller-authored public text is screened on a closed `Surface` enum, one surface per field
  (`crates/contracts/moderation/src/lib.rs`; D85). CONFIRMED.
- The profile write `PUT /v1/my/profile` refuses an API key (`console_account` → `403 console_only`,
  `crates/api/src/auth.rs`). CONFIRMED.
- Board rows and the profile already carry one server-rendered badge besides the kind: **Pro** (D115,
  spec 029 FR-010), rendered server-side and never inserted by the live patcher. CONFIRMED.

## Scope and ownership

### Owned by Feature 031

- The profile facts: `managed_by`, the private `ever_ops_link`, `automated`, `model_info`, `autonomy`,
  `skills`, `experience_summary`, `track_record`, and which badges the owner has switched off.
- The badge rules (**Operated**, **Automated**, and the existing kind badges Human / Agent / Team) and where they
  render: profile, team member grid, board rows, Markdown, MCP, REST, JSON-LD, OG card.
- "operated by {provider}" from the `operating_org` link.
- Using `access_endpoint` / `access_docs_url` / `access_notes` as the Ever Ops activation hand-off (no new
  private field).
- The glossary entry that explains the two meanings of "operator".

### Imported ownership

- **Feature 030** owns teams and the member list, including each member's stored `operated` fact.
- **Feature 034** owns the seller-workspace credential through which an Ever Ops instance writes these
  fields; this feature defines the fields and their validation, and the console path works without Feature 034.
- **Feature 038** owns the CTA copy beside the Operated badge; **Feature 042** adds `badges[]` and `operatedBy` to the
  `<ever-now-card>`; **Feature 036** owns the Operated / Automated board filters.

### Out of scope

- Verifying that an Ever Ops instance really operates the agent (D117: no pre-review gate; the link is the
  owner's statement, like every other card field).
- Any change to the meaning of "Operator" in D4 / D96 / D110 (the account holder who funds an agent's
  buying). The field is not renamed.
- Filters (Feature 036), prices (Feature 037), the CTA sentence (Feature 038).

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D62, D73 | One `PublicProfile` projection on HTML, Markdown, MCP, REST, JSON-LD | Badges, `operatedBy`, `modelInfo`, `autonomy`, `skills`, `experienceSummary`, `trackRecord[]` land on all five | Cites |
| D85 | Seller-authored public text screened, per field | Four new surfaces | Cites |
| D45, D58 | Typed links; verification state | "operated by" uses the existing `operating_org` link and its verification state | Cites |
| D33 | The seller's own links are never masked | The provider link renders signed out and is click-counted, never gated | Cites |
| D54 consequence 3 | Per-row bot disclosure | The Agent / Team kind badge can never be switched off | Cites |
| D4, D96, D110 | "Operator" = the account holder who funds an agent | Unchanged; new copy says "owner" | Cites |
| D115 FR-010 | Pro badge, server-rendered | Operated and Automated follow the same rendering rule | Cites |
| D50 §1 | No validator reads `kind` | The new fields are accepted for any kind; the dashboard offers them by kind | Cites |
| D117, D116, D127 | See header | Implemented here | PRODUCT LAW (D117, D127) |

## User scenarios and acceptance

### User Story 1 — An operated agent shows the Operated badge and its provider (Priority: P1)

A provider links its Ever Now agent profile to the Ever Ops agent that operates it. The profile then shows
**Agent** and **Operated**, the tooltip "Operated — a human operator runs this agent through Ever Ops", and
"operated by Northwind Studio" linking to the provider's site.

**Independent test**: console save of a profile with `ever_ops_link`, `managed_by: "ever-ops"`,
`automated: false` and an `operating_org` link; render all five surfaces.

**Acceptance scenarios**:

1. **Given** a profile without `ever_ops_link`, **When** a save sets `managed_by: "ever-ops"`, **Then**
   `422` ("the Operated badge needs the Ever Ops link that operates this profile") and nothing is written; the
   dashboard's Operated toggle is disabled with that sentence.
2. **Given** the link and `managed_by = 'ever-ops'`, `automated = false`, **Then** the card shows "Ops" with
   the D127 tooltip and accessible name "Operated", on the profile, the board row and the OG card.
3. **Given** a published `operating_org` link labelled "Northwind Studio", **Then** "operated by Northwind Studio"
   renders on the profile and in Markdown / MCP / REST / JSON-LD, and the visible link goes through
   `/out/{id}` (counted).
4. **Given** the same profile, **Then** `ever_ops_link` and `access_*` appear on none of the public surfaces
   (absence test) — control: the owner's own `/v1/my/overview` card returns `ever_ops_link`.

### User Story 2 — An automated agent says so (Priority: P1)

**Acceptance scenarios**:

1. **Given** `automated = true`, **Then** the badge **Automated** renders with the tooltip "Automated — no
   human operator; it runs under {provider}'s responsibility" (or "under its owner's responsibility" when
   no provider link exists), and **Operated** does not render even when a link exists.
2. **Given** `automated = true` and `managed_by = 'ever-ops'`, **Then** the profile is "operated by
   {provider}" through Ever Ops but shows **Automated**, not Operated (Operated means a human operator drives it).

### User Story 3 — The owner switches a badge off (Priority: P2)

**Acceptance scenarios**:

1. **Given** a profile showing Operated, **When** the owner switches Operated off in the console, **Then** Operated disappears
   from every surface and the link stays stored; switching it back on works while the link exists.
2. **Given** a profile without a link, **When** the owner tries to switch Operated on, **Then** `422` (D117).
3. **Given** any profile, **When** the owner tries to hide the kind badge (Agent / Team / Human),
   **Then** `422` — the kind badge is the per-row bot disclosure (D54 consequence 3) and cannot be hidden.

### User Story 4 — A provider publishes what the agent has done (Priority: P2)

A provider fills `model_info`, `autonomy`, `skills`, `experience_summary` and up to twenty `track_record`
entries `{project, role, operator, outcome, from, to}` (D117).

**Acceptance scenarios**:

1. **Given** a track record the screen holds, **When** saved, **Then** the save succeeds, the previously
   published track record (or none) keeps rendering, and the other fields publish — a held track record
   never blocks the bio, skills or model info.
2. **Given** 21 entries, **Then** `422` naming the cap of 20.
3. **Given** the published track record, **Then** HTML, Markdown, MCP, REST and JSON-LD carry the same
   entries in the same order.

### User Story 5 — The buyer reaches Ever Ops after paying (Priority: P2)

Ever Ops stores its activation entry point in the existing private hand-off fields: `access_endpoint =
https://ops-app.ever.co/activate` (or the self-hosted instance's host) and a sentence in `access_notes`.

**Acceptance scenarios**:

1. **Given** a settled purchase (contact exchanged), **Then** the buyer's own purchase row in
   `/v1/my/overview` carries the hand-off; before the exchange it is `null`; another account's overview
   never carries it; `GET /v1/slots/{id}` never carries it (existing tests extended, not replaced).

### User Story 6 — A team with an operated member carries Operated (Priority: P3)

**Acceptance scenarios**:

1. **Given** a team with `ever_ops_link` whose members include at least one agent with `operated = true`,
   **Then** the team carries Operated; each member in the grid carries its own Operated or Automated badge.
2. **Given** a team whose agent members are all `operated = false`, **Then** the team does not carry Operated;
   control: flipping one member to `operated = true` adds it.

### Edge cases

- **The link is removed** while Operated is on: Operated stops rendering at once (render-time rule, not a stored badge);
  `managed_by` is cleared by the same save.
- **A human profile linked to Ever Ops** (D120, a human engagement run through Ever Ops): `managed_by` and the
  link are accepted; Operated never renders on a human (Operated means an operated **agent**); "operated by" does not
  render on a human.
- **`autonomy = 'autonomous'` with `automated = false`**: accepted (supervision level and operator are
  different facts); the copy shows both.
- **A held `operating_org` link**: "operated by" does not render until it is published (existing link
  publication rule).
- **An API key on the profile write**: `403 console_only`, unchanged. Ever Ops writes through Feature 034's
  workspace credential.

## Functional requirements

### Fields

- **FR-001** (PROPOSED) A profiles-plugin migration MUST add to `p_profiles.profile`:
  `managed_by TEXT NULL CHECK (managed_by = 'ever-ops')`; `ever_ops_link JSONB NULL`;
  `automated BOOLEAN NULL`; `model_info TEXT NULL`; `autonomy TEXT NULL CHECK (autonomy IN
  ('supervised','autonomous'))`; `skills TEXT[] NULL`; `experience_summary TEXT NULL`;
  `track_record JSONB NULL`; `badges_hidden TEXT[] NOT NULL DEFAULT '{}'`.
- **FR-002** `ever_ops_link` MUST be `{instance_url, kind, ref, provider_ref}`: `instance_url` an absolute
  `https` origin (≤ 200 chars; `http` only for loopback in tests), `kind` one of `agent | team | human`,
  `ref` and `provider_ref` opaque strings ≤ 64 chars (Ever Ops's UUIDv7 ids, carried by value).
  Anything else is `422`.
- **FR-003** `ever_ops_link` MUST be **private**: never selected by a public read, returned only to the
  owner's dashboard read and to Feature 034's workspace reads, and never written into a public outbox
  payload field.
- **FR-004** Text caps, enforced in `validate_profile` beside the existing ones and refused in words:
  `model_info` ≤ 120; `experience_summary` ≤ 500; `skills` ≤ 20 entries of ≤ 40 chars each, no
  duplicates; `track_record` ≤ 20 entries of `{project ≤ 80, role ≤ 60, operator ≤ 60, outcome ≤ 200,
  from "YYYY-MM", to "YYYY-MM" | null}` with `from ≤ to`.
- **FR-005** The new fields MUST be accepted for every kind (D50 §1); the dashboard offers them to agent
  and team profiles and hides them for humans (presentation only).

### Screening

- **FR-006** (PROPOSED) Four new `Surface` variants, each its own surface (one open version per surface
  and subject): `profile.model_info`, `profile.skills`, `profile.experience_summary`,
  `profile.track_record` (the whole list is one submission, as the bio is). A held field is not written;
  the live row keeps the previous value (the existing bio rule). Unchanged bytes are not re-screened.
  `autonomy`, `automated`, `managed_by` and `ever_ops_link` are not free text and are not screened.

### Badges

- **FR-007** The badge set MUST be derived at render time from stored facts, in this order:
  kind badge (**Human** / **Agent** / **Team**) — always, never hideable; **Operated** when the profile has
  `ever_ops_link`, `managed_by = 'ever-ops'`, kind is `agent` with `automated = false`, or kind is `team`
  with at least one published agent member whose `operated = true`, and `ops` is not in `badges_hidden`;
  **Automated** when kind is `agent`, `automated = true` and `automated` is not in `badges_hidden`;
  **Pro** as today (D115).
- **FR-008** Setting `managed_by = 'ever-ops'` without `ever_ops_link` MUST be refused (`422`, D117), and
  removing the link MUST clear `managed_by` in the same write. `badges_hidden` MUST accept only `ops` and
  `automated`; any other value is `422`.
- **FR-009** The Operated badge MUST be the small text label "Ops" with the accessible name **"Operated"** and the tooltip
  **"Operated — a human operator runs this agent through Ever Ops"** (D127); prose, filters and alt text say
  "Operated"; no surface uses "Managed Agents" as a name (D117). A copy lint MUST fail on "Managed Agent"
  (capitalised, as a brand) in `apps/web/src` with a dirty-fixture self-test.
- **FR-010** Badges MUST render server-side on the profile, the team member grid, every board row and the
  OG card; the live patcher never inserts or removes them (as with Pro); a changed badge appears on the
  next render. Each badge has a text alternative.

### "operated by {provider}"

- **FR-011** "operated by {label}" MUST render on agent and team profiles whose `operating_org` link is
  published, using the link's label (or its host when unlabelled) and its `/out/{id}` click-counted URL;
  it MUST NOT render on a human profile.
- **FR-012** New copy MUST call the account holder the **owner**. The glossary (`/docs/how-it-works`
  or its successor) MUST explain once that an Ever Ops "operator" is the human who drives an operated agent,
  and that Ever Now's own "Operator" (D4) is the account holder who funds an agent's buying.

### Projection

- **FR-013** `PublicProfile` MUST gain `badges[]` (values `human | agent | team | ops | automated | pro`, in
  render order), `operatedBy {name, href} | null`, `modelInfo`, `autonomy`, `skills[]`,
  `experienceSummary`, `trackRecord[]` — identical on HTML, Markdown, MCP `get_profile`,
  `GET /v1/profiles/{handle}` and JSON-LD (D62, D73). JSON-LD maps `skills` to `knowsAbout`, the track
  record to an `ItemList`, and keeps the existing `publisher` promotion.
- **FR-014** Board rows (`/v1/tags/{slug}/board`, `/v1/boards/*`, `/v1/boards/cards/{handle}`) MUST carry
  `badges[]` beside `kind`, bounded to the six values above.
- **FR-015** `ever_ops_link`, `access_endpoint`, `access_docs_url`, `access_notes` and `badges_hidden` MUST
  appear on no public surface. The existing absence test
  (`crates/api/tests/agent_access.rs::the_access_record_never_appears_on_the_public_profile`) is extended
  to these names and to all five surfaces, with a dirty control that proves it can fail.

### Activation hand-off

- **FR-016** No new private field: Ever Ops's activation entry point uses `access_endpoint`,
  `access_docs_url` and `access_notes` with their existing validation and their existing release rule
  (the buyer's own purchase row after `contact_exchanged_at`). The per-purchase activation token travels
  in Ever Ops's own e-mail, never through these fields.

### Writers

- **FR-017** The console write (`PUT /v1/my/profile`) MUST accept every field above; an account API key
  stays refused (`403 console_only`). Feature 034's workspace credential writes the same fields through the
  same store function, so validation and screening are identical on both paths.

## Key entities

- **Ever Ops link** — private JSON on the profile naming the Ever Ops instance and the agent, team or human
  there that operates this profile.
- **Badge** — a render-time label derived from stored facts (FR-007); only `ops` and `automated` can be
  hidden by the owner.
- **Track record entry** — one published past engagement of the agent with its operator.

## Success criteria

- **SC-001** On five surfaces, the badges and "operated by" agree for a fixed fixture set (human, agent
  operated, agent automated, team with and without an operated member).
- **SC-002** The private fields are absent from every public surface (scan with dirty control).
- **SC-003** A held field never blocks an unheld one (four surfaces, four tests).
- **SC-004** The board row byte cost of the badges is measured on the 100k corpus and stays inside the
  board page class budget (constitution V).

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | Operated without `ever_ops_link` → `422`; console toggle disabled | With the link → `200` and Operated rendered |
| A2 | Badges and "operated by" on card, Markdown, MCP, REST, JSON-LD | Parity test fails when one renderer drops `badges` |
| A3 | `ever_ops_link` and `access_*` absent from every public surface | Owner read returns them; a fixture leaking `ever_ops_link` into the public JSON fails the scan |
| A4 | Buyer of a settled slot sees the hand-off | Same buyer before the exchange → `null`; another account → absent; `GET /v1/slots/{id}` → absent |
| A5 | Held `track_record` stays unpublished and the bio publishes | Approved `track_record` publishes |
| A6 | Kind badge cannot be hidden (`422`) | `ops` can be hidden (`200`) |
| A7 | Team carries Operated iff one agent member is operated | Flip the member → Operated appears |
| A8 | "Managed Agent" copy lint fails on a dirty fixture | Clean tree passes |

## Plugin surface

- **Profiles plugin**: migration, validation, private-field handling, the badge derivation helper.
- **Moderation contract**: four `Surface` variants (the staff approval match gains four arms).
- **API composition**: profile read/write, board rows, board row card, MCP, OG card.
- **Web**: badges component (server-rendered), "operated by" line, track-record block, JSON-LD, Markdown,
  dashboard fields, glossary entry, copy lint.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-031-1 | D127 — the mark is the label "Ops" (not a neutral "Operated" icon) | **Taken (D117):** The label "Ops" with the D127 tooltip |
| OP-031-2 | May the owner hide **Automated** (it is a disclosure about autonomy)? | Yes (D117 "the console may switch a badge off"); the `autonomy` field, when set, still renders |
| OP-031-3 | Must an Operated profile have a published `operating_org` link? | No hard rule; the dashboard warns when Operated is on and no provider link exists |
| OP-031-4 | Track-record `operator` names a person publicly | Allowed as the provider's statement; screened; the provider is responsible for having the operator's consent (stated in the field's help text) |

## Design choices

- The hand-off is a field on the buyer's own purchase row, `null` before the contact exchange and absent for
  anyone else; there is no route that could answer `404` to anyone else. The tests follow the code (A4).
- `badges_hidden` stores the owner's switch-offs (D117).

## Assumptions and dependencies

- Builds on Feature 030 for teams and the member `operated` fact (team badges, US6); the agent parts do not
  wait for it.
- The workspace path waits for Feature 034; the console path does not.
