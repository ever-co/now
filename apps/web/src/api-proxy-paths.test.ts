// SPDX-License-Identifier: Apache-2.0
/**
 * Which paths `serve.mjs` hands to the API rather than rendering — a decision that acquires holes
 * when nothing can test it.
 *
 * 🔴 **`/mcp` must be on the list.** Without it, `POST /mcp` falls through to SSR and answers
 * **404 with an HTML page** at every public origin, while `crates/api/src/mcp.rs` serves five
 * tools in every environment. With `/mcp` missing, a host answers `/v1/boards/today` with 200
 * `application/json`, `/rt/sse` with 200 `text/event-stream`, and `/mcp` with 404 `text/html`.
 *
 * The one surface built FOR agents would be the one surface an agent cannot reach, failing in the
 * way that reports itself least: a JSON-RPC client gets a content type it cannot parse and no hint
 * that the route exists one hop away.
 *
 * The list is a module so this file can exist: a missing path is a symptom of a decision nobody
 * can assert against.
 */
import { describe, expect, it } from "vitest";
import { API_EXACT_PATHS, API_PATH_PREFIXES, proxiesToApi } from "../api-proxy-paths.mjs";
import { RESERVED_ROOT_NAMES } from "./reserved";

describe("paths that belong to the API", () => {
  it("proxies the MCP endpoint", () => {
    expect(proxiesToApi("/mcp")).toBe(true);
    // A client that appends a slash is asking for the same endpoint, not a directory.
    expect(proxiesToApi("/mcp/")).toBe(true);
  });

  /**
   * The header's autocomplete fetches the lookup from the BROWSER, through this origin,
   * so `/v1/search` answering with an SSR page would break it with a 200 that is not
   * JSON. The prefix already covers it; this pins it, query string and all.
   */
  it("proxies the search lookup the header's autocomplete calls", () => {
    expect(proxiesToApi("/v1/search")).toBe(true);
    expect(new URL("https://ever.test/v1/search?q=ada&limit=6").pathname).toBe("/v1/search");
    // The control: the human search PAGE is this app's, and must render.
    expect(proxiesToApi("/search")).toBe(false);
  });

  it("proxies every subtree the API owns", () => {
    for (const path of [
      "/rt/sse",
      "/v1/boards/today",
      "/out/01JA6R3",
      "/og/market.png",
      "/badge/x",
    ]) {
      expect(proxiesToApi(path), `${path} must reach the API`).toBe(true);
    }
  });

  /**
   * The control that matters most, because the root namespace is where sellers live.
   *
   * SSR answering an API path with a page is one bug; the proxy swallowing a seller's page is the
   * opposite one, and it is worse — a seller's URL would answer with whatever the API says about a
   * path it has never heard of.
   */
  it("leaves the root namespace alone", () => {
    for (const path of [
      "/",
      "/maya-chen",
      "/maya-chen.md",
      "/@maya-chen",
      "/@maya-chen.md",
      "/rtx", // a handle that merely starts with a proxied prefix's letters
      "/v1000",
      "/outdoors",
      "/ogilvy",
      "/badges",
      "/mcphee", // 🔑 the exact-match rule earning its keep: a seller, not the endpoint
      "/mcp-tools",
      "/docs/mcp", // the human page ABOUT the endpoint, which must render
    ]) {
      expect(proxiesToApi(path), `${path} must render, not proxy`).toBe(false);
    }
  });

  /**
   * Every first segment this module claims is reserved at the root, so the proxy can never take a
   * name a seller could have held.
   *
   * `RESERVED_ROOT_NAMES` is the TypeScript copy of `crates/core/src/handle.rs::RESERVED`, which is the source
   * of truth; `serve.mjs` keeps a third copy because it is plain Node. This assertion is what makes
   * adding a proxied path safe: a future entry whose name is claimable would fail here rather than
   * quietly shadow somebody's page.
   */
  it("claims only names the handle namespace already reserves", () => {
    const segments = [
      ...API_EXACT_PATHS.map((path) => path.replace(/^\/|\/$/g, "")),
      ...API_PATH_PREFIXES.map((prefix) => prefix.replaceAll("/", "")),
    ];
    // The control: the list is populated, so the loop below is an assertion and not a vacuous pass.
    expect(segments.length).toBeGreaterThan(4);
    for (const segment of segments) {
      expect(
        new Set(RESERVED_ROOT_NAMES).has(segment),
        `${segment} is proxied but claimable as a handle`,
      ).toBe(true);
    }
  });
});
