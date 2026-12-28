// SPDX-License-Identifier: Apache-2.0
/**
 * A retired handle's Markdown twin is a 410, like its page (D88).
 *
 * The twin used to fall through to the 404 body, "This seller lists no time on Ever Now", which is
 * the sentence that tells an agent a name is for sale. A rename retires the old name, so this is
 * the address an old link reaches. The control is the same route for a name nobody holds, which
 * must keep that 404 body: without it the first test passes on a route that answered 410 for
 * every name.
 */
import type { APIEvent } from "@solidjs/start/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GET } from "./routes/api/markdown/[handle]";
import { profileForSeller } from "./server/profile";

/** The API as this route reads it: each path's status and JSON body; anything else is a 404. */
function api(replies: Record<string, { status: number; body?: unknown }>) {
  return vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    for (const [path, reply] of Object.entries(replies)) {
      if (url.includes(path)) {
        return new Response(reply.body === undefined ? "" : JSON.stringify(reply.body), {
          status: reply.status,
          headers: { "content-type": "application/json" },
        });
      }
    }
    return new Response("", { status: 404 });
  });
}

function twin(handle: string) {
  return GET({ params: { handle } } as unknown as APIEvent);
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("the Markdown twin of a retired handle", () => {
  it("is 410, says retired, offers nothing, and stays out of search", async () => {
    vi.stubGlobal(
      "fetch",
      api({
        "/v1/profiles/gone-name": { status: 410, body: "handle_gone" },
        "/v1/handles/gone-name": { status: 200, body: { state: "retired" } },
      }),
    );
    const response = await twin("gone-name");
    expect(response.status).toBe(410);
    expect(response.headers.get("x-robots-tag")).toBe("noindex");
    const body = await response.text();
    expect(body).toContain("@gone-name is retired");
    expect(body).not.toContain("lists no time");
    expect(body.toLowerCase()).not.toContain("reason");
    expect(body).not.toContain("is available");
  });

  it("CONTROL: a name nobody holds keeps the 404 that offers it", async () => {
    vi.stubGlobal(
      "fetch",
      api({ "/v1/handles/free-name": { status: 200, body: { state: "available" } } }),
    );
    const response = await twin("free-name");
    expect(response.status).toBe(404);
    expect(await response.text()).toContain("lists no time");
  });
});

describe("profileForSeller", () => {
  it("reads the API's 410 for a retired name as no card, so the page can say retired", async () => {
    vi.stubGlobal("fetch", api({ "/v1/profiles/gone-name": { status: 410 } }));
    await expect(profileForSeller("gone-name")).resolves.toBeNull();
  });

  it("CONTROL: any other failure still throws", async () => {
    vi.stubGlobal("fetch", api({ "/v1/profiles/broken-name": { status: 500 } }));
    await expect(profileForSeller("broken-name")).rejects.toThrow("500");
  });
});
