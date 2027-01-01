// SPDX-License-Identifier: Apache-2.0
/**
 * The route classification (spec 001, FR-2).
 *
 * These are unit tests over the predicate. They are necessary but **not sufficient** — a correct
 * predicate that the shell never calls would pass every one of them. The claim that the runtime is
 * actually absent from the served HTML is asserted against a real response by
 * `tools/check-runtime-free.mjs`, which is where that guarantee lives.
 */
import { describe, expect, it } from "vitest";

import { isRuntimeFree, runtimeFreeRoutes } from "./routes-runtime";

describe("route classification", () => {
  it("treats the tag board as runtime-free", () => {
    expect(isRuntimeFree("/tag/marketing")).toBe(true);
    expect(isRuntimeFree("/tag/rust/")).toBe(true);
  });

  /**
   * The seller market is runtime-free even though it has a form: the form is driven by the plain
   * market script, not by hydration. Sub-paths are NOT classified — they do not exist today, and
   * an unbuilt route must land on the hydrating side by default.
   */
  it("treats the seller market at the ROOT as runtime-free, reserved names vetoed", () => {
    // Profiles live at now.ever.co/@{handle} (the ruled IA); /t/{handle} is now only a 301 and
    // hydrates-by-default like any unlisted route — a redirect has no page to classify.
    expect(isRuntimeFree("/maya-chen-4821")).toBe(true);
    expect(isRuntimeFree("/maya-chen-4821/")).toBe(true);
    // The page's address since 2026-12-12 is `/@{handle}`; the bare form above still renders it.
    expect(isRuntimeFree("/@maya-chen-4821")).toBe(true);
    expect(isRuntimeFree("/@maya-chen-4821/")).toBe(true);
    expect(isRuntimeFree("/@dashboard")).toBe(false);
    expect(isRuntimeFree("/@@maya-chen-4821")).toBe(false);
    expect(isRuntimeFree("/t/maria")).toBe(false);
    expect(isRuntimeFree("/maria/history")).toBe(false);
    // Reserved names share the handle shape and must NOT ride the handle classification.
    // /dashboard has no entry of its own → hydrates; /tags is reserved AND has its own
    // runtime-free entry → stays runtime-free through that entry, not through the handle one.
    expect(isRuntimeFree("/dashboard")).toBe(false);
    expect(isRuntimeFree("/login")).toBe(false);
    // The Get Started page carries the same sign-in form, built for the no-JS submit: no runtime.
    expect(isRuntimeFree("/start")).toBe(true);
    expect(isRuntimeFree("/tags")).toBe(true);
  });

  it("uses the same single decoding step as the seller page", () => {
    expect(isRuntimeFree("/%40maya-chen-4821")).toBe(true);
    expect(isRuntimeFree("/%40wr%65n/")).toBe(true);
    for (const path of [
      "/%40dashboard",
      "/%2540wren",
      "/@%40wren",
      "/%40wr%2Fen",
      "/%40bad%",
      "/%40wren/nested",
    ]) {
      expect(isRuntimeFree(path), path).toBe(false);
    }
  });

  /**
   * 🔴 The safety property. Anything not on the list keeps the runtime, because a route that
   * silently lost its interactivity is far worse than one shipping bytes it did not need.
   */
  it("hydrates every route that is not explicitly listed", () => {
    // NOTE the root-handle consequence: a single handle-shaped segment IS a profile page now,
    // so "unlisted" can only mean multi-segment paths, reserved names, or non-handle shapes.
    // A future top-level route MUST enter the reserved table before it ships (the
    // reservation regime) — that entry is what moves it back to hydrate-by-default.
    for (const path of [
      "/dashboard",
      "/tag",
      "/settings/billing",
      "/tag/marketing/claim",
      "/daily/2026-08-29/extra",
      "/Some-Route-Invented-Next-Year",
      "/a-segment-far-too-long-to-ever-be-a-handle-so-it-hydrates",
    ]) {
      expect(isRuntimeFree(path), `${path} must hydrate`).toBe(false);
    }
  });

  /**
   * The launch pages are runtime-free by the same construction as the tag board: rows and prose in
   * the initial HTML, navigation as real links, live patching from the plain patcher file.
   */
  it("treats the M1 static surface as runtime-free", () => {
    for (const path of [
      "/",
      "/today",
      "/tags",
      "/daily",
      "/daily/2026-08-29",
      "/about",
      "/stats",
      "/tos",
      "/privacy",
    ]) {
      expect(isRuntimeFree(path), `${path} is server-complete`).toBe(true);
    }
  });

  /**
   * The docs pages are prose and links with nothing to operate. Their children are enumerated in
   * the classification rather than wildcarded, so a docs page written later hydrates until
   * somebody classifies it deliberately — the same asymmetry the rest of this file guards.
   */
  it("treats the docs pages as runtime-free, and only the ones that exist", () => {
    for (const path of ["/docs", "/docs/", "/docs/how-it-works", "/docs/api", "/docs/mcp"]) {
      expect(isRuntimeFree(path), `${path} is server-complete`).toBe(true);
    }
    expect(isRuntimeFree("/docs/webhooks"), "an unwritten docs page must hydrate").toBe(false);
  });

  /**
   * 🔴 The payment pages, where the classification is a SECURITY property rather than a
   * performance one: their Content-Security-Policy is written without `'unsafe-inline'` and
   * without a nonce for framework code, which only holds while they emit no framework bootstrap
   * script. A change that moved one of these to the hydrating side would weaken that header
   * silently, so it must break this test first.
   */
  it("treats the payment pages as runtime-free", () => {
    for (const path of [
      "/claim",
      "/claim/",
      "/activate",
      "/activate/",
      "/pay/return",
      "/pay/return/",
      "/pay/trial",
      "/pay/trial/",
    ]) {
      expect(isRuntimeFree(path), `${path} is a payment page and must ship no framework`).toBe(
        true,
      );
    }
    // Neighbours that are NOT payment pages stay on the hydrating side — the pattern is anchored,
    // so it cannot accidentally cover a route somebody adds under these prefixes later.
    expect(isRuntimeFree("/pay")).toBe(false);
    expect(isRuntimeFree("/pay/return/receipt")).toBe(false);
    expect(isRuntimeFree("/pay/trial/receipt")).toBe(false);
    expect(isRuntimeFree("/claim/rust")).toBe(false);
    // And the page that must NEVER host card entry keeps its runtime, as it always has.
    expect(isRuntimeFree("/dashboard")).toBe(false);
  });

  /**
   * An unknown context yields `""`, and the empty path must land on the safe side. This pins the
   * fallback in `entry-server.tsx`: guessing "no runtime" would break interactivity silently.
   */
  it("hydrates when the path is unknown", () => {
    expect(isRuntimeFree("")).toBe(false);
  });

  /**
   * `?market=agent` does not change whether the page has anything to operate, so it must not
   * change the classification. The predicate takes a pathname precisely so a query string cannot
   * reach it — this test is what stops someone "helpfully" passing a full URL later.
   */
  it("classifies on the path alone, never the query string", () => {
    expect(isRuntimeFree("/tag/design")).toBe(true);
    // A full URL is not a pathname, and must not accidentally match.
    expect(isRuntimeFree("https://now.ever.co/tag/design")).toBe(false);
  });

  /** Every entry carries its reason: "it seemed static" is how a broken page ships. */
  it("requires a stated reason for each runtime-free route", () => {
    expect(runtimeFreeRoutes.length).toBeGreaterThan(0);
    for (const route of runtimeFreeRoutes) {
      expect(route.why.length, `${route.pattern} needs a reason`).toBeGreaterThan(10);
    }
  });
});
