// SPDX-License-Identifier: Apache-2.0
import { afterEach, describe, expect, it } from "vitest";

import {
  DEFAULT_ORIGIN,
  normaliseOrigin,
  ORIGIN_VAR,
  resolveHome,
  resolveOrigin,
  siteOrigin,
  siteUrl,
} from "./site-origin";

/**
 * The origin contract.
 *
 * These tests are the reason no public origin is ever typed in as a literal: they pin
 * what `EVER_NOW_WEB_URL` is allowed to be, what happens when it is absent, what happens when it is
 * wrong, and that every absolute URL on the site is built from the answer rather than from a
 * string somebody typed.
 *
 * Each refusal carries its **control** — the same value made valid — because a refusal test that
 * cannot pass is indistinguishable from a validator that refuses everything, and a validator that
 * refuses everything takes the whole site down at boot.
 */

const CONFIGURED = process.env[ORIGIN_VAR];

afterEach(() => {
  if (CONFIGURED === undefined) delete process.env[ORIGIN_VAR];
  else process.env[ORIGIN_VAR] = CONFIGURED;
});

describe("normaliseOrigin", () => {
  it("accepts the three real environments verbatim", () => {
    // The hosted service's three environments.
    for (const host of [
      "https://now.ever.co",
      "https://now-stage.ever.co",
      "https://now-dev.ever.co",
    ]) {
      expect(normaliseOrigin(host)).toEqual({ origin: host });
    }
  });

  it("normalises a trailing slash away, like the Rust half's trim_end_matches", () => {
    expect(normaliseOrigin("https://now.ever.co/")).toEqual({ origin: "https://now.ever.co" });
    expect(normaliseOrigin("  https://now.ever.co  ")).toEqual({ origin: "https://now.ever.co" });
  });

  it("keeps a port, because every local and e2e stack has one", () => {
    expect(normaliseOrigin("http://127.0.0.1:8991")).toEqual({ origin: "http://127.0.0.1:8991" });
  });

  it("refuses a value with no scheme — and accepts the same host with one", () => {
    expect(normaliseOrigin("now.ever.co")).toEqual({
      error: `${ORIGIN_VAR}=now.ever.co is not an absolute URL`,
    });
    expect(normaliseOrigin("https://now.ever.co")).toEqual({ origin: "https://now.ever.co" });
  });

  it("refuses a non-http(s) scheme — and accepts the same authority over https", () => {
    expect(normaliseOrigin("ftp://now.ever.co")).toEqual({
      error: `${ORIGIN_VAR}=ftp://now.ever.co is not http(s)`,
    });
    expect(normaliseOrigin("https://now.ever.co")).toEqual({ origin: "https://now.ever.co" });
  });

  it("refuses embedded credentials — and accepts the same host without them", () => {
    expect(normaliseOrigin("https://user:pass@now.ever.co")).toEqual({
      error: `${ORIGIN_VAR}=https://user:pass@now.ever.co carries credentials`,
    });
    expect(normaliseOrigin("https://now.ever.co")).toEqual({ origin: "https://now.ever.co" });
  });

  it("refuses a path, a query and a fragment — each against the bare host as its control", () => {
    expect(normaliseOrigin("https://now.ever.co/market")).toEqual({
      error: `${ORIGIN_VAR}=https://now.ever.co/market carries a path`,
    });
    expect(normaliseOrigin("https://now.ever.co/?a=1")).toEqual({
      error: `${ORIGIN_VAR}=https://now.ever.co/?a=1 carries a query`,
    });
    expect(normaliseOrigin("https://now.ever.co/#x")).toEqual({
      error: `${ORIGIN_VAR}=https://now.ever.co/#x carries a fragment`,
    });
    expect(normaliseOrigin("https://now.ever.co")).toEqual({ origin: "https://now.ever.co" });
  });

  it("refuses an empty value rather than treating it as absent", () => {
    // `EVER_NOW_WEB_URL=` in a ConfigMap is a configured value, and a configured empty string is a
    // mistake — silently falling back to the loopback default would ship the mistake to a crawler.
    expect(normaliseOrigin("")).toEqual({ error: `${ORIGIN_VAR} is empty` });
    expect(normaliseOrigin("   ")).toEqual({ error: `${ORIGIN_VAR} is empty` });
  });
});

describe("siteOrigin", () => {
  it("is the configured origin", () => {
    process.env[ORIGIN_VAR] = "https://now-stage.ever.co";
    expect(siteOrigin()).toBe("https://now-stage.ever.co");
  });

  it("changes with the environment — prod, stage and dev are one image", () => {
    const seen = new Set<string>();
    for (const host of [
      "https://now.ever.co",
      "https://now-stage.ever.co",
      "https://now-dev.ever.co",
    ]) {
      process.env[ORIGIN_VAR] = host;
      seen.add(siteOrigin());
    }
    expect([...seen].sort()).toEqual([
      "https://now-dev.ever.co",
      "https://now-stage.ever.co",
      "https://now.ever.co",
    ]);
  });

  it("falls back to the loopback default when nothing is configured", () => {
    delete process.env[ORIGIN_VAR];
    expect(siteOrigin()).toBe(DEFAULT_ORIGIN);
  });

  it("throws on a malformed configured value instead of serving a wrong host", () => {
    process.env[ORIGIN_VAR] = "now.ever.co";
    expect(() => siteOrigin()).toThrow(/is not an absolute URL/);
    // The control: the same host, correctly configured, resolves.
    process.env[ORIGIN_VAR] = "https://now.ever.co";
    expect(siteOrigin()).toBe("https://now.ever.co");
  });

  it("reads the real environment, not a copy taken at import", () => {
    // The whole point of one image across three environments: the value is read when a URL is
    // built, so a process started with a different configuration says a different thing.
    process.env[ORIGIN_VAR] = "https://now-dev.ever.co";
    expect(siteOrigin()).toBe("https://now-dev.ever.co");
    expect(siteOrigin()).not.toBe("https://now.ever.co");
  });
});

describe("resolveOrigin — the browser half", () => {
  it("uses the document's own origin when there is no environment at all", () => {
    // The hydrating half: `process` does not exist in the client bundle, so the origin that
    // served the document is the answer. Handed in rather than stubbed over the global, because
    // vitest runs on Node and removing `process` takes the runner down before an assertion runs.
    expect(resolveOrigin(undefined, "https://now.ever.co")).toBe("https://now.ever.co");
    expect(resolveOrigin(undefined, "http://127.0.0.1:8891")).toBe("http://127.0.0.1:8891");
  });

  it("does not fall through to the old literal for an opaque or absent document origin", () => {
    for (const value of [undefined, "", "null"]) {
      expect(resolveOrigin(undefined, value)).toBe(DEFAULT_ORIGIN);
    }
  });

  it("prefers the environment over the document when both exist", () => {
    // SSR under happy-dom, and the server-rendered HTML is what a crawler reads: the configured
    // origin wins, so the served canonical is never the test runner's own address.
    expect(resolveOrigin({ [ORIGIN_VAR]: "https://now.ever.co" }, "http://localhost:3000")).toBe(
      "https://now.ever.co",
    );
  });
});

describe("siteUrl", () => {
  it("builds an absolute URL on the configured origin", () => {
    process.env[ORIGIN_VAR] = "https://now.ever.co";
    expect(siteUrl("/docs/mcp")).toBe("https://now.ever.co/docs/mcp");
    expect(siteUrl("/")).toBe("https://now.ever.co/");
  });

  it("refuses anything that is not root-relative", () => {
    // The failure mode it exists to stop: an absolute URL passed in would build a link on
    // somebody else's host and look exactly like a correct call at the site.
    expect(() => siteUrl("https://example.com/docs")).toThrow(/not a root-relative path/);
    expect(() => siteUrl("docs")).toThrow(/not a root-relative path/);
    // The control: the same target, root-relative, is fine.
    process.env[ORIGIN_VAR] = "https://now.ever.co";
    expect(siteUrl("/docs")).toBe("https://now.ever.co/docs");
  });
});

describe("resolveHome", () => {
  // A resolveHome that checked a property normaliseOrigin does not return would always fall
  // through to the default and never use the configured value — in production, silently, with
  // every other test green.
  it("returns the CONFIGURED origin, not the fallback", () => {
    expect(resolveHome({ EVER_NOW_HOME_URL: "https://example.test" })).toBe("https://example.test");
    expect(resolveHome({ EVER_NOW_HOME_URL: "https://example.test" })).not.toBe(DEFAULT_ORIGIN);
  });

  it("falls back when unset or unusable", () => {
    expect(resolveHome({})).toBe(DEFAULT_ORIGIN);
    expect(resolveHome({ EVER_NOW_HOME_URL: "" })).toBe(DEFAULT_ORIGIN);
    expect(resolveHome({ EVER_NOW_HOME_URL: "not-a-url" })).toBe(DEFAULT_ORIGIN);
    expect(resolveHome({ EVER_NOW_HOME_URL: "ftp://example.test" })).toBe(DEFAULT_ORIGIN);
  });
});
