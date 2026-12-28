import fs from "node:fs";

const namedMethods = new Set(["tools/call", "resources/read", "prompts/get"]);

export function verifyMcpExchange(exchange) {
  const headers = exchange.headers;
  const body = exchange.body;
  if (headers["mcp-protocol-version"] !== "2026-07-28")
    throw new Error("protocol_version_mismatch");
  if (headers["mcp-method"] !== body.method) throw new Error("method_header_body_mismatch");
  if (namedMethods.has(body.method)) {
    if (!headers["mcp-name"]) throw new Error("name_header_missing");
    if (headers["mcp-name"] !== body.params.name) throw new Error("name_header_body_mismatch");
  } else if (headers["mcp-name"] !== undefined) {
    throw new Error("name_header_forbidden");
  }
  return true;
}

if (process.argv[2]) {
  const exchange = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
  verifyMcpExchange(exchange);
  process.stdout.write("MCP_EXCHANGE_SEMANTICS_OK\n");
}
