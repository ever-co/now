# Canonical Ever Now feature specifications

This is the discovery path used by the installed GitHub Spec Kit scripts and templates:
`specs/<number>-<feature>/`.

Each canonical feature lifecycle contains, at minimum:

- `spec.md` — approved behavior and stable requirement IDs;
- `plan.md` — architecture and constitution check;
- relevant research/data/contracts/quickstart artifacts.

Task lists, requirement checklists and traces are kept only where a feature's validator reads them
(features 007, 010 and 021).

The `.specify/specs/001..008` directories hold earlier specifications that predate this discovery path.
They are kept as as-built input. `.specify/specs/007-identity-magic-link/` is the generated
byte-mirror that `007-identity-magic-link/tools/validate-package.mjs` checks; regenerate it whenever the
canonical package changes.

## Rulings

Requirements cite product rulings by id (`D77`, `D105`, …); each id is stated in
[`docs/decisions/rulings.md`](../docs/decisions/rulings.md). An open question keeps its id until a ruling
answers it, and each Status line states what is true now. "The payment creates the account" is a rule of the
product that is cited by that name.

## Index

| Canonical feature | Status |
|---|---|
| [`007-identity-magic-link`](007-identity-magic-link/) | Built. Open questions are listed in its spec. `tools/validate-package.mjs` checks the package and its `.specify` mirror. |
| [`008-mvp-verification-gates`](008-mvp-verification-gates/) | Draft. |
| [`009-seller-activation`](009-seller-activation/) | Draft; open questions are listed in its spec. |
| [`010-durable-payment-rail`](010-durable-payment-rail/) | Partly built. The section "Agent genesis under D110" is a draft, and genesis is offered to no payer until its open questions are settled. `tools/validate-trace.mjs` checks the package. |
| [`011-shared-action-authority`](011-shared-action-authority/) | Draft; open questions are listed in its spec. |
| [`012-legal-publication-consent`](012-legal-publication-consent/) | Draft. Real charges wait for the published legal set. |
| [`015-purchased-time-fulfilment-recovery-reputation`](015-purchased-time-fulfilment-recovery-reputation/) | Draft; open questions are listed in its spec. |
| [`016-public-marketplace-discovery`](016-public-marketplace-discovery/) | Draft; the parts that are built say so. |
| [`017-account-dashboard-lifecycle`](017-account-dashboard-lifecycle/) | Draft; open questions are listed in its spec. |
| [`018-public-profile-availability-sharing`](018-public-profile-availability-sharing/) | Draft; open questions are listed in its spec. |
| [`019-marketplace-integrity`](019-marketplace-integrity/) | Draft; open questions are listed in its spec. |
| [`020-developer-platform`](020-developer-platform/) | Draft; open questions are listed in its spec. |
| [`021-assistant-conversation-voice`](021-assistant-conversation-voice/) | Draft; open questions are in `approval-gates.md`. `contracts/validate-contracts.cjs` checks the contracts. |
| [`022-phase2-discovery-scheduling-growth`](022-phase2-discovery-scheduling-growth/) | Draft; open questions are in `approval-gates.md`. |
| [`023-agent-autonomy-locale-fleet`](023-agent-autonomy-locale-fleet/) | Draft; open questions are in `approval-gates.md`. |
| [`024-embeds-market-data-portable-surfaces`](024-embeds-market-data-portable-surfaces/) | Draft; open questions are in `approval-gates.md`. |
| [`025-market-site-parity`](025-market-site-parity/) | Built. |
| [`026-identity-verification`](026-identity-verification/) | Draft (D102). Not built. |
| [`027-uploads-media-storage`](027-uploads-media-storage/) | Draft (D109). Not built beyond the avatar upload. |
| [`028-assistant-voice-messages`](028-assistant-voice-messages/) | Draft (D109). Not built. |
| [`029-tiered-monthly-fees`](029-tiered-monthly-fees/) … [`047-workspace-takeover`](047-workspace-takeover/) | Each spec's Status line says what is built. |
| [`048-unified-ever-layout`](048-unified-ever-layout/) | Built (D128): the website and app layout, the prompt on the home page, Ever SI's panel and the app launcher. |
| [`049-minimum-bid-and-standard-price`](049-minimum-bid-and-standard-price/) | Built (D129): a seller's standard price beside a lower minimum bid, on every page that states a price. |
| [`050-hire-page`](050-hire-page/) | Built (D130): `/hire`, everyone for hire on one public page, and the first few of them on the home page. |

A draft describes intended behaviour; it is not a promise that the behaviour exists.
