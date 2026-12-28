// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import { thrownIsRedirect } from "./error-surface";

/**
 * The root boundary's one fallible decision: is this thrown thing a navigation or a failure?
 *
 * Getting it wrong in one direction turns every redirect into a 500 — the error surface producing
 * the errors it exists to display. Getting it wrong in the other lets a real failure escape the
 * boundary to the framework's own page, which in a development build renders the exception text to
 * whoever triggered it.
 *
 * The cases below are the values that actually reach a boundary in this app: framework errors, our
 * own thrown `Error`s from the server modules, and — the one that must NOT be treated as a
 * failure — a `Response`. `null` and `undefined` are here because a bare `throw` and a rejected
 * promise with no reason both produce them, and `instanceof` on either must not explode.
 */
describe("thrownIsRedirect", () => {
  it("treats a thrown Response as a navigation, because redirect() throws one", () => {
    expect(thrownIsRedirect(new Response(null, { status: 302 }))).toBe(true);
    // The status is deliberately not inspected. Anything the router chose to throw as a Response
    // is the router's to handle, and a boundary second-guessing which codes count would be a
    // second, worse copy of the router's rules.
    expect(thrownIsRedirect(new Response("body", { status: 200 }))).toBe(true);
  });

  it("treats a real failure as a failure", () => {
    expect(thrownIsRedirect(new Error("profiles: upstream returned 500"))).toBe(false);
    expect(thrownIsRedirect(new TypeError("undefined is not a function"))).toBe(false);
  });

  it("does not mistake an object that merely looks like a Response", () => {
    // A duck-typed stand-in — a mock, a serialized payload crossing the SSR boundary, a plain
    // object from a library. Treating one as a redirect would re-throw a genuine failure past the
    // boundary and show the framework's error page instead of ours.
    expect(thrownIsRedirect({ status: 302, headers: {}, ok: false })).toBe(false);
  });

  it("survives the values a bare throw produces", () => {
    expect(thrownIsRedirect(null)).toBe(false);
    expect(thrownIsRedirect(undefined)).toBe(false);
    expect(thrownIsRedirect("something went wrong")).toBe(false);
  });
});
