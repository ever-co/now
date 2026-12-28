// SPDX-License-Identifier: Apache-2.0
/**
 * The web's legs of the Ever ID door (spec 044), against a recorded cookie jar and a stubbed API.
 *
 * In the SSR project only because it is the one with the `~` alias and the node runtime this
 * server-only module runs in; nothing here renders.
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Write = { name: string; value: string; options: Record<string, unknown> };

const { jar, writes } = vi.hoisted(() => ({
  jar: new Map<string, string>(),
  writes: [] as Write[],
}));

vi.mock("@solidjs/start/http", () => ({
  getCookie: (name: string) => jar.get(name),
  setCookie: (name: string, value: string, options: Record<string, unknown>) => {
    writes.push({ name, value, options });
  },
  deleteCookie: (name: string, options: Record<string, unknown>) => {
    writes.push({ name, value: "", options: { ...options, maxAge: 0 } });
  },
}));

import { finishEverId, forgetSignInDoors, signInDoors, startEverId } from "./sign-in";

const fetchMock = vi.fn<(url: string, init?: RequestInit) => Promise<Response>>();

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
}

beforeEach(() => {
  jar.clear();
  writes.length = 0;
  fetchMock.mockReset();
  vi.stubGlobal("fetch", fetchMock);
  forgetSignInDoors();
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("signInDoors", () => {
  it("lists the API's doors in its order", async () => {
    fetchMock.mockResolvedValue(
      json(200, {
        providers: [
          { id: "ever_id", label: "Ever ID", kind: "oidc" },
          { id: "email", label: "E-mail link", kind: "magic_link" },
        ],
      }),
    );
    expect((await signInDoors()).map((door) => door.id)).toEqual(["ever_id", "email"]);
    expect(fetchMock.mock.calls[0]?.[0]).toMatch(/\/v1\/auth\/providers$/);
    expect(fetchMock.mock.calls[0]?.[1]?.signal).toBeInstanceOf(AbortSignal);
    // Remembered: the next page view asks nobody.
    expect((await signInDoors()).map((door) => door.id)).toEqual(["ever_id", "email"]);
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("falls back to today's door when the API is down, refuses, or answers nonsense", async () => {
    for (const answer of [
      () => Promise.reject(new Error("ECONNREFUSED")),
      () => Promise.resolve(json(503, {})),
      () => Promise.resolve(json(200, { providers: [{ id: "rauthy", label: "Rauthy" }] })),
      () => Promise.resolve(new Response("<html>", { status: 200 })),
      () => Promise.reject(new DOMException("The operation timed out.", "TimeoutError")),
    ]) {
      fetchMock.mockImplementationOnce(answer);
      expect((await signInDoors()).map((door) => door.id)).toEqual(["email"]);
    }
    // A fallback is not remembered: the next view asks again.
    expect(fetchMock).toHaveBeenCalledTimes(5);
  });
});

describe("startEverId", () => {
  it("keeps the binding in an HttpOnly, path-scoped, ten-minute cookie and returns the issuer URL", async () => {
    fetchMock.mockResolvedValue(
      json(200, {
        authorize_url: "https://auth-stage.ever.co/oauth/v2/authorize?client_id=1&state=s",
        binding: "b".repeat(64),
      }),
    );
    const url = await startEverId("/dashboard/listings");
    expect(url).toBe("https://auth-stage.ever.co/oauth/v2/authorize?client_id=1&state=s");
    const [, init] = fetchMock.mock.calls[0] ?? [];
    expect(fetchMock.mock.calls[0]?.[0]).toMatch(/\/v1\/auth\/oidc\/ever-id\/start$/);
    expect(init?.method).toBe("POST");

    const binding = writes.find((write) => write.name === "ever_now_ever_id");
    expect(binding?.value).toBe("b".repeat(64));
    expect(binding?.options).toMatchObject({
      path: "/login/ever-id",
      httpOnly: true,
      sameSite: "lax",
      maxAge: 600,
    });
    // The destination rides the same cookie the magic link uses.
    expect(writes.find((write) => write.name === "ever_now_next")?.value).toBe(
      "/dashboard/listings",
    );
  });

  it("sends nobody off-site to a URL that is not https, and sets nothing when the door is closed", async () => {
    for (const answer of [
      json(200, { authorize_url: "javascript:alert(1)", binding: "b" }),
      json(200, { authorize_url: "http://evil.example/authorize", binding: "b" }),
      json(200, { authorize_url: "https://auth.ever.co/authorize" }),
      json(404, { error: "not found" }),
      json(502, {}),
      new Response("<html>proxy</html>", { status: 200 }),
    ]) {
      fetchMock.mockResolvedValueOnce(answer);
      expect(await startEverId(null)).toBeNull();
    }
    expect(writes.filter((write) => write.name === "ever_now_ever_id")).toEqual([]);
  });
});

describe("finishEverId", () => {
  const callback = { state: "s".repeat(64), code: "issuer-code", error: "" };

  it("posts the URL's state and code with the cookie's binding, then sets the session cookie last", async () => {
    jar.set("ever_now_ever_id", "b".repeat(64));
    jar.set("ever_now_next", "/dashboard/listings");
    fetchMock.mockResolvedValue(json(200, { session_token: "t".repeat(64), account: { id: "a" } }));

    const outcome = await finishEverId(callback);
    expect(outcome).toEqual({ ok: true, destination: "/dashboard/listings" });

    const [url, init] = fetchMock.mock.calls[0] ?? [];
    expect(url).toMatch(/\/v1\/auth\/oidc\/ever-id\/finish$/);
    expect(JSON.parse(String(init?.body))).toEqual({
      state: callback.state,
      code: "issuer-code",
      binding: "b".repeat(64),
    });
    // The binding and the destination are cleared, and the session is the LAST write.
    expect(writes.map((write) => [write.name, write.options.maxAge])).toEqual([
      ["ever_now_ever_id", 0],
      ["ever_now_next", 0],
      ["ever_now_session", 2_592_000],
    ]);
    expect(writes.at(-1)?.value).toBe("t".repeat(64));
    expect(writes[0]?.options.path).toBe("/login/ever-id");
  });

  it("answers locally, without the API, when this browser did not start the attempt or the issuer said no", async () => {
    expect(await finishEverId(callback)).toEqual({
      ok: false,
      failure: "expired",
      destination: "/dashboard",
    });
    jar.set("ever_now_ever_id", "b".repeat(64));
    jar.set("ever_now_next", "/dashboard/listings");
    expect(await finishEverId({ ...callback, error: "access_denied" })).toEqual({
      ok: false,
      failure: "denied",
      destination: "/dashboard/listings",
    });
    expect(fetchMock).not.toHaveBeenCalled();
    expect(writes.some((write) => write.name === "ever_now_session")).toBe(false);
  });

  it("tells each refusal apart and never sets a session for one", async () => {
    for (const [status, failure] of [
      [401, "expired"],
      [404, "expired"],
      [403, "unverified"],
      [409, "in_use"],
      [502, "unavailable"],
      [503, "unavailable"],
    ] as const) {
      jar.set("ever_now_ever_id", "b".repeat(64));
      fetchMock.mockResolvedValueOnce(json(status, "refused"));
      expect(await finishEverId(callback)).toMatchObject({ ok: false, failure });
    }
    fetchMock.mockRejectedValueOnce(new Error("ECONNRESET"));
    jar.set("ever_now_ever_id", "b".repeat(64));
    expect(await finishEverId(callback)).toMatchObject({ ok: false, failure: "unavailable" });
    // A 2xx that is not the API's JSON (a proxy's page) is no session, not a crash.
    jar.set("ever_now_ever_id", "b".repeat(64));
    fetchMock.mockResolvedValueOnce(new Response("<html>proxy</html>", { status: 200 }));
    expect(await finishEverId(callback)).toMatchObject({ ok: false, failure: "unavailable" });
    expect(writes.some((write) => write.name === "ever_now_session")).toBe(false);
  });
});
