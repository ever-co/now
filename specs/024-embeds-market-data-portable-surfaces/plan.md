# Feature 024 Implementation Plan

## Strategy

Keep semantic truth in existing features. Feature 024 adds portable read/delivery adapters, a small dependency-free browser runtime, an explicit one-route framing exception, and a reproducible aggregate Index projector. The D89 metered row is implemented only as a negative release gate and roadmap decision state.

## Architecture

- `packages/embed-runtime/**`: versioned custom elements, one shared public stream, no-JS enhancement only.
- `crates/contracts/embeds/**`: embed config/public card/ticker/hint contracts.
- `crates/plugins/share/**`: F018-owned asset contract adapters/render/cache/fallback; no raw money inference.
- `crates/plugins/market-index/**`: eligible settled-fact aggregate editions/methodology/corrections.
- `crates/adapters/http/src/feature024/**`: public embed/assets/shields/Index reads and frame/security policy.
- Existing F003/F004/F010/F016/F018/F019/F020 ports remain truth and transport owners.

## Delivery order

1. Freeze dependency/decisions and enumerate every HTML/API route security policy.
2. Define strict public embed/card/ticker/share/Index schemas and no-meter negative inventory.
3. Land no-JS buy anchor and loader/runtime with SRI/version/host isolation.
4. Add ticker over F004 redacted snapshots/events and shared viewport connection.
5. Add full-profile card component and explicit iframe route; prove every other route non-frameable.
6. Add F018 asset delivery/shields/QR/extended cache/fallback without duplicating moment truth.
7. Add Index projector/publication only after methodology/privacy/legal gate.
8. Run host-before/after, 100k/1m, browser/framing/privacy/D89 mutation and same-SHA evidence.

## Rollback

No-JS anchors/public pages remain canonical. Flags independently disable loader/live ticker, iframe card, extended assets and Index. CDN generation switches roll back atomically. Immutable editions/evidence remain. No canonical profile/auction/payment/settlement facts are deleted.

## Verification

Strict schemas/OpenAPI; route/frame inventory; no-JS/CSP/blocker/browser origins; shared stream/event mutations; 100k components/topics/assets; 100k/1m Index; privacy/buyer anonymity; D89 source/schema/runtime mutations; host before/after web vitals; WCAG 2.2 AA; exact evidence.
