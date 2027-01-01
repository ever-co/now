// SPDX-License-Identifier: Apache-2.0
/** Origin-wide anti-framing and the web-to-API badge relay. */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { putListing, uniqueHandle } from "./helpers";

function expectDenied(response: Response, path: string): void {
  expect(response.headers.get("x-frame-options"), `${path}: legacy denial`).toBe("DENY");
  expect(response.headers.get("content-security-policy"), `${path}: modern denial`).toContain(
    "frame-ancestors 'none'",
  );
}

test("every web-origin lane denies framing, including proxy and fallback responses", async () => {
  for (const path of [
    "/",
    "/login",
    "/robots.txt",
    "/v1/stats",
    `/badge/${uniqueHandle("frame-no")}.svg`,
    "/nothing/here/at/all",
    // The payment pages set a WIDER policy than the origin-wide one — they have to let Stripe's
    // iframes and script through. This list is what proves the widening did not also relax the
    // framing denial: whatever else those pages allow, they are still un-frameable.
    "/claim",
    "/activate",
    "/pay/return",
    "/pay/trial",
  ]) {
    const response = await fetch(`${E2E_WEB}${path}`, { redirect: "manual" });
    expectDenied(response, path);
  }
});

/**
 * The payment pages' own policy, asserted where it is actually served rather than where it is
 * written: a header a unit test agrees with and a server does not send is not a policy.
 *
 * The claim is narrow on purpose. What matters for PCI 6.4.3 is that inline script is refused
 * (`script-src` with no `'unsafe-inline'`) and that only Stripe's two origins may be framed. The
 * rest of the policy is deliberately additive, so this does not assert an exhaustive string that
 * every future directive would have to be added to by hand.
 */
test("the payment pages allow Stripe, and nothing else, to put a script or a frame on them", async () => {
  for (const path of ["/claim", "/activate", "/pay/return", "/pay/trial"]) {
    const response = await fetch(`${E2E_WEB}${path}`, { redirect: "manual" });
    const policy = response.headers.get("content-security-policy") ?? "";

    expect(policy, `${path}: Stripe's script host`).toContain("https://js.stripe.com");
    expect(policy, `${path}: the card iframes`).toContain(
      "frame-src https://js.stripe.com https://hooks.stripe.com",
    );
    // 🔴 The directive that carries the weight. An injected inline script on a card page is the
    // attack this header exists to refuse, and `'unsafe-inline'` would make it decorative.
    expect(policy, `${path}: no blanket inline script`).not.toContain("'unsafe-inline'");
    expect(policy, `${path}: a per-request nonce instead`).toMatch(/script-src[^;]*'nonce-/);
  }

  // The control: a page that is NOT a payment page carries only the origin-wide denial, so the
  // assertions above are reading a policy this server chose for these pages rather than one it
  // sends everywhere.
  const ordinary = await fetch(`${E2E_WEB}/about`, { redirect: "manual" });
  const ordinaryPolicy = ordinary.headers.get("content-security-policy") ?? "";
  expect(ordinaryPolicy).toBe("frame-ancestors 'none'");
});

/**
 * The nonce is per-request, and a page that reused one would be a page whose policy an attacker
 * could learn from a cached copy and then satisfy.
 */
test("each payment page render gets its own nonce", async () => {
  const nonceOf = async () => {
    const response = await fetch(`${E2E_WEB}/claim`, { redirect: "manual" });
    return /'nonce-([^']+)'/.exec(response.headers.get("content-security-policy") ?? "")?.[1];
  };
  const first = await nonceOf();
  const second = await nonceOf();
  expect(first).toBeTruthy();
  expect(second).not.toBe(first);
});

test("the public badge path is relayed through the web origin without changing its truth", async () => {
  const handle = uniqueHandle("frame-badge");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7300, currency: "USD" });

  const response = await fetch(`${E2E_WEB}/badge/${handle}.svg`);
  const body = await response.text();

  expect(response.status).toBe(200);
  expect(response.headers.get("content-type")).toContain("image/svg+xml");
  expect(response.headers.get("cache-control")).toBe("public, max-age=300");
  expect(body.trimStart().startsWith("<svg")).toBe(true);
  expect(body).toContain("$73.00");
  expectDenied(response, "/badge/{handle}.svg");
});
