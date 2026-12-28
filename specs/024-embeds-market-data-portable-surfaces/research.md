# Feature 024 Research and Decision Notes

## Binding decisions

- D17 preserves only cheap embed doors now: one action layer, opaque IDs, `partner_ref`, hosted checkout.
- D52/D62/D73 make link/profile/structured-data parity binding.
- D64/D74 require real-time with explicit stale state, anonymous buyers by default, accessibility/mobile and performance proof.
- D87/D109: uploads exist on four surfaces only (D109); embeds take no uploads.
- D89 withdraws per-minute pricing/metered settlement: the bought block is paid in full, unused time is never partially refunded, and `get_redemption_status` has no product state to report.

## Web platform findings

The WHATWG HTML Standard defines custom elements and EventSource/SSE. Feature 024 uses custom elements only as progressive enhancement over semantic HTML and treats EventSource reconnect/event IDs as transport hints requiring canonical snapshot reconciliation.

CSP Level 3 `frame-ancestors` is the correct navigation-response control for which origins may embed a document; it does not inherit from `default-src` and cannot be supplied via a meta element. Therefore a central route/header inventory must prove every route except the explicit card is `'none'`.

Subresource Integrity lets a host bind a cross-origin script/link to expected bytes, but the current SRI 2 publication remains a Working Draft and cross-origin integrity depends on CORS. The snippet policy must pin exact immutable loader bytes/digest and test real browsers rather than assume future integrity-policy support.

Primary sources:

- WHATWG custom elements: https://html.spec.whatwg.org/multipage/custom-elements.html
- WHATWG Server-Sent Events/EventSource: https://html.spec.whatwg.org/multipage/server-sent-events.html
- W3C Content Security Policy Level 3: https://www.w3.org/TR/CSP3/#directive-frame-ancestors
- W3C Subresource Integrity: https://www.w3.org/TR/SRI/

## Resolved consequences

1. No-JS anchor/server HTML is the product; JavaScript adds convenience/live patches only.
2. Checkout stays top-level; postMessage/browser navigation is never payment truth.
3. One shared viewport-aware stream prevents connection explosion and uses F004’s redacted public projection.
4. F018 owns moment semantics; Feature 024 owns portable rendering/delivery/cache/fallback.
5. Ever Now Index is aggregate settled-market evidence, not a row-level data dump or hidden FX product.
6. D89 means absence tests and a struck roadmap state, not an empty metered endpoint.

## Open decisions

- Loader/runtime size, SRI/version/CORS/cache and analytics/retention.
- Ticker fields, fallback, connection/reconnect/freshness values.
- Iframe ancestor/sandbox/referrer/permissions/navigation policy.
- Asset/shields templates/copy/cache/download and buyer opt-in naming.
- Index methodology/cadence/cells/FX/suppression/formats/licensing/correction.
- Host/browser/CDN/render/fanout/100k/1m SLOs.
