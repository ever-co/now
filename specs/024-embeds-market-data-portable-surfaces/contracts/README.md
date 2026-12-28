# Feature 024 Contracts

| Contract | Boundary |
|---|---|
| `embed-config.schema.json` | pasted snippet/runtime -> public configuration only |
| `ticker-snapshot.schema.json` | F003/F004 redacted state -> ticker runtime |
| `profile-card.schema.json` | F018 public profile -> component/iframe |
| `portable-asset.schema.json` | F018 canonical asset/moment receipt -> render/CDN metadata |
| `index-edition.schema.json` | eligible settlement/correction facts -> aggregate public edition |
| `feature024-evidence.schema.json` | verification -> eight independent roadmap states plus exact whole-block charge/no-unused-time-refund receipt evidence |
| `feature024-lanes.manifest.json` | canonical 11-lane names/count/artifact paths; partial runs cannot lower it |
| `openapi.yaml` | public least-data reads; deliberately no checkout/payment/metered/redemption mutation |

All JSON Schemas are strict Draft 2020-12 with paired positive/negative fixtures. OpenAPI 3.1.1 must lint with zero warnings and resolved references.

Public contracts contain no buyer/account/session/key/private payment/evidence fields. Browser hints never establish money truth. `P2-SURF-002` is exactly `struck_by_D89`; no metered status route exists.

The release verifier must apply the cross-field rule that `d89BlockSale.chargedMinor` exactly equals
`capturedWinningBidMinor`; JSON Schema fixes the other constants, including a zero unused-time
refund, while `tools/check-feature024-d89.mjs --evidence <path>` enforces the equality and
receipt-artifact binding.

`test-results/feature024/run-manifest.json` is generated evidence, not a committed fixture. Every
entry binds a lane artifact digest to one Git SHA. The canonical validator accepts
`--only d89-absence` for that independently complete static lane, but full mode stays red until all
eleven real, non-simulated artifacts exist at the same SHA.
