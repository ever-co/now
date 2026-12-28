# Contract fixtures

- `openapi.yaml` is the draft composition source. Public generation excludes `x-ever-now-visibility: console-private` operations; the internal same-origin view composes those only with Feature 007's exact browser route/session policy. Every operation carries Feature 011 action-generation metadata or is the explicit MCP multiplexer.
- `action-registry.schema.json` validates only a transport projection keyed by the authoritative Feature 011 `(action_id, contract_version, manifest_digest)` and exact six-value side-effect class.
- `credential.schema.json` is deliberately secret-free, permits only API-key/OAuth developer records and rejects Feature 007 session-shaped credentials.
- `webhook-event.schema.json` is a closed discriminated union for F020-owned events. Production generation composes equally closed domain-owner branches at locked digests; no open payload or property-name blacklist is accepted.
- `mcp-http-exchange.schema.json` pins MCP `2026-07-28` JSON-RPC methods and required headers. Standard JSON Schema enforces method agreement through enumerated branches; the typed verifier additionally compares named header/body values.
- `feature020-evidence.schema.json` binds exact repository/run/SHA/dependency/gate/scale/soak evidence and rejects skipped, foreign, pending and self-inconsistent release claims.
- `verify-feature020-evidence.mjs` recomputes cross-field repository/run/SHA/job/gate/dependency invariants that standard JSON Schema cannot express.
- `verify-mcp-http-exchange.mjs` recomputes method/name header-body equality after structural schema validation.
- `examples/` includes canonical positives and surgical negatives for missing/mixed Feature 011 generation, Feature 007 session leakage, nested secrets, buyer identity, evidence uploads, MCP header/body drift, skipped lanes, foreign runs, wrong SHA and unresolved gates. The evidence-upload negatives hold because webhooks carry no evidence files or Feature 027 upload ids (least-data and D82; D109 allows the uploads themselves in-product).

Validate with strict JSON Schema 2020-12 plus format support and lint the composed OpenAPI with Redocly at zero warnings. The fixture runner MUST map every `*.valid.json` and named `*.invalid-*.json` to its intended schema, require every negative to fail, and print instance-path/keyword evidence for the named mutation. Cross-field same-SHA/run/name equality is recomputed by the typed verifier; schema booleans alone are not evidence.
