# Implementation Plan: "Hire" on every profile, the Operated badge explained, and the link out to the seller's own site

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D117**); `develop` with
Feature 031 (badges, `operated_by`, the Operated badge and its tooltip, the "Managed Agent" copy lint) and Feature 030
(teams) merged.

**Approval gate**: passed — every OP default applies (OP-038-1 … OP-038-4).

## Summary

One phase, one PR, web only apart from the OpenAPI description of `badges` (FR-008). The profile header gains
a primary **"Hire"** link to the market panel (`#market-title`) — text with the panel's reason when paused or
when there is no listing. Beside the Operated badge and the Automated badge, one server-rendered sentence (FR-004),
mirrored byte-identically in the Markdown twin. When a published `website` link shares the published
`operating_org` link's host, the header adds "Profile on {host}" through `/out/{id}` and the link leaves the
links list. The lexicon gains "Hire" and the "never 'Ever Now operates'" rule; the copy test bans "Ever Now operates"
everywhere and "Ever Ops" inside any `data-cta` element, each with a dirty-fixture self-test.

## Technical Context

**Primary Dependencies**: `apps/web/src/profile/view.ts` (header, badges, "Operated by"), the profile route
`apps/web/src/routes/[handle].tsx`, the Markdown twin (`apps/web/src/profile/markdown.ts` and the retired
`apps/web/profile-markdown.mjs` if still referenced), the help page (`/docs/how-it-works`), `apps/web/src/shell/copy.test.ts`,
the product lexicon, `crates/api/src/openapi.rs` (badge descriptions) + the SDK snapshot.

**Storage**: none.

**Testing**: SSR tests with JavaScript off (A1–A4), the Markdown parity test (A6), the copy lint with dirty
fixtures (A5), the `/out/{id}` "every seller link" test (A7), and an e2e spec for FR-010 (CI runs e2e; the
now-dev run is the post-merge verification).

**Constraints**: the lexicon (never "provider", never "Managed Agents", "Take it now" / "Place bid" kept on
payment controls); badges and sentences server-rendered, never inserted by the live patcher (Feature 031
FR-010); D52 `rel` unchanged; no new link kind or stored field.

## Constitution Check

All PASS: no plugin, licence, money, real-time or storage change; spec approved (D117); A1–A7 with controls.

## Assumptions (recorded per "use defaults")

- "Hire" on every kind with a listing (human, agent, team); a seller with neither listing nor card gets no
  header CTA (the page is the inventory page).
- The Automated sentence names the "operated by" label, else the seller's display name, else the handle.
- "Profile on {host}" uses the first published `website` link on the operating host in the seller's own order.
