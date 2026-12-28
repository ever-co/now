# Feature 023 Research and Decision Notes

## Binding internal decisions

- D4 makes the human/entity operator the legal buyer at MVP and requires scoped keys, caps, mandate, notifications and operator-visible logs.
- D31 deletes token/credit/request pricing from the product core. TIME is the only sellable unit; ledger debit/credit polarity is unrelated.
- D39 makes locale/trades conditional on geography-aware ranking and proof that travel/materials/licensing/insurance do not break pure time.
- D41 requires an agent-principal primitive and `attestation_ref`, but fully autonomous crypto payout inherits later rail/regulatory gates.
- D54 requires separate human/agent boards and per-row disclosure.
- D82 requires exact capability actions, not a staff boolean.
- D109 allows uploads on four surfaces only: dispute evidence files (from buyers and sellers, through Feature 015 and Feature 027 by upload id), chat voice and attachments, and profile media. Delivery attestation is not one of them, and D109 item 1 keeps every unnamed surface closed, so Feature 023's references are typed opaque links/receipts.

## Web Bot Auth state

RFC 9421 is the stable IETF Standards Track base for HTTP Message Signatures. It defines ordered covered components and signature parameters via `Signature-Input` plus signature bytes via `Signature`; applications must add their own acceptance requirements and security policy.

Web Bot Auth itself is still evolving in the IETF Web Bot Auth working group. Current group documents include `draft-meunier-webbotauth-httpsig-protocol-00`, `...-httpsig-directory-00`, and registry drafts. Therefore Ever Now must pin an exact draft/profile/config digest and treat upgrades as new compatibility evidence, not silently follow “latest.”

Cloudflare documents a deployed Web Bot Auth profile and important implementation limits: its present `Signature-Agent` wire form/version differs across draft generations, short expiries mitigate replay but do not replace origin replay policy, and some RFC 9421 component parameters are unsupported. Ever Now must not equate “edge says signed agent” with Ever Now account authentication or authority; edge metadata needs an authenticated edge-origin boundary or origin verification.

Primary sources:

- IETF RFC 9421: https://datatracker.ietf.org/doc/html/rfc9421
- IETF Web Bot Auth document index: https://datatracker.ietf.org/group/webbotauth/documents/
- Current HTTP-signature protocol draft family: https://datatracker.ietf.org/doc/draft-meunier-webbotauth-httpsig-protocol/
- Current directory draft family: https://datatracker.ietf.org/doc/draft-meunier-webbotauth-httpsig-directory/
- Cloudflare Web Bot Auth implementation profile: https://developers.cloudflare.com/bots/reference/bot-verification/web-bot-auth/
- Cloudflare verified-bot meaning: https://developers.cloudflare.com/bots/concepts/bot/verified-bots/

## Resolved design consequences

1. Web Bot Auth is identity evidence for requests, not Ever Now login/authorization/quality.
2. Signature directory retrieval is an SSRF/cache/revocation boundary and must be bounded/versioned.
3. Agent classification and operator relationship are canonical identity facts, never profile/board form fields.
4. “Autonomous seller” is ambiguous across current rulings. Feature 023 defaults it off and requires OG023-03 to define a legal Phase-2 subset without specifying prohibited Phase-4 money work.
5. Locale scope is explicit seller coverage, not inferred precise location.
6. The D19 token/credit item is struck by D31; no implementation generality is preserved for it.

## Open decisions

- Exact classification activation/correction and incompatible-history reconciliation.
- Fleet quotas/caps/approval UX/currency behavior.
- Phase-2 autonomy definition, legal/payout principal and attestation boundary.
- Exact Web Bot Auth draft/wire profile, algorithms, components, fetch/replay/cache and badge threshold.
- Locale normalization/expansion/routes and paid-claim correction law.
- Trades categories/jurisdictions and pure-time proof.
- Operational limits/SLOs/protected edge environment.
