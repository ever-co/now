// SPDX-License-Identifier: Apache-2.0
/**
 * `POST /api/si`, its door: who may ask, from where, and with what. The answers themselves are
 * `si/answer.ssr.test.tsx`'s.
 */
import type { APIEvent } from "@solidjs/start/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const currentAccount = vi.hoisted(() => vi.fn());
const lookUp = vi.hoisted(() => vi.fn());
vi.mock("~/server/session", () => ({ currentAccount }));
vi.mock("~/server/search", () => ({ lookUp }));

const { POST } = await import("./routes/api/si");

const ask = (body: string, headers: Record<string, string> = { "sec-fetch-site": "same-origin" }) =>
  POST({
    request: new Request("http://ever.test/api/si", { method: "POST", body, headers }),
  } as unknown as APIEvent);
const question = (text: unknown) => JSON.stringify({ text });

beforeEach(() => {
  currentAccount.mockResolvedValue({ email: "a@b.test" });
  lookUp.mockResolvedValue({ state: "results", results: { sellers: [], tags: [] } });
});
afterEach(() => vi.clearAllMocks());

describe("POST /api/si", () => {
  it("answers a signed-in person on this site, and nothing may be cached", async () => {
    const response = await ask(question("find a plumber"));
    expect(response.status).toBe(200);
    expect(response.headers.get("cache-control")).toBe("no-store");
    expect(lookUp).toHaveBeenCalledTimes(1);
    expect(lookUp).toHaveBeenCalledWith("plumber", 6);
  });

  it("refuses a page of another site, a sibling's included, before it reads anything", async () => {
    for (const headers of [
      { "sec-fetch-site": "same-site" },
      { "sec-fetch-site": "cross-site" },
      { origin: "https://elsewhere.test" },
      {},
    ] as Record<string, string>[]) {
      expect((await ask(question("rust"), headers)).status, JSON.stringify(headers)).toBe(403);
    }
    expect(currentAccount).not.toHaveBeenCalled();
    expect(lookUp).not.toHaveBeenCalled();
  });

  it("refuses a signed-out visitor", async () => {
    currentAccount.mockResolvedValue(null);
    expect((await ask(question("rust"))).status).toBe(401);
    expect(lookUp).not.toHaveBeenCalled();
  });

  it("refuses what is not a question", async () => {
    for (const body of [
      "",
      "null",
      "[]",
      "{",
      question(7),
      question("  "),
      question("x".repeat(1001)),
      // Past any question there could be: not even read to its end.
      `{"text":"rust","more":"${"x".repeat(100_000)}"}`,
    ]) {
      expect((await ask(body)).status, body.slice(0, 20)).toBe(422);
    }
    expect(lookUp).not.toHaveBeenCalled();
  });

  it("does not look up a question that has a page, and says when the search is down", async () => {
    await ask(question("What are the fees?"));
    expect(lookUp).not.toHaveBeenCalled();
    lookUp.mockResolvedValue({ state: "unavailable" });
    const answer = (await (await ask(question("plumber"))).json()) as { text: string };
    expect(answer.text).toContain("Search is not answering");
  });
});
