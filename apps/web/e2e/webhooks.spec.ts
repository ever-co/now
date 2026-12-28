// SPDX-License-Identifier: Apache-2.0
/**
 * A real delivery, to a real receiver, verified by a library that is not ours (spec 020 US3).
 *
 * # Why this test is the one the whole feature exists for
 *
 * Every other assertion about webhooks is our code agreeing with our code. `sign.rs` checks itself
 * against the specification's published worked example, which is a good deal stronger than a
 * round-trip — but it still proves only that one function computes the documented bytes. It cannot
 * prove that the WORKER sends those bytes, under those header names, over a real socket, with a
 * timestamp a receiver will accept.
 *
 * That is what an integrator actually depends on, and the only instrument that can measure it is
 * somebody else's verifier. So this spec runs `standardwebhooks` — the specification's own
 * reference implementation for JavaScript — over the exact bytes our worker put on the wire. If
 * our signer and our sender ever disagree with the standard, this goes red and nothing else does.
 *
 * # The control, because "it verified" is only half an assertion
 *
 * A verifier that accepted everything would pass the happy path perfectly. So the same delivery is
 * re-verified with one byte of the payload changed and must be REFUSED — proving the green above
 * is the signature being checked rather than a library being polite.
 *
 * # And the boundary, in the same file
 *
 * A second account registers a second receiver at the same moment. It must hear nothing about this
 * seller's market: the fan-out addresses an endpoint only events on topics its own account owns.
 * Addressing every live endpoint with every committed event is a defect invisible to any test
 * with one account in it, which is why the second one is here.
 */

import { createServer, type IncomingHttpHeaders, type Server } from "node:http";
import type { AddressInfo } from "node:net";

import { expect, test } from "@playwright/test";
import { Webhook } from "standardwebhooks";

import {
  API,
  gotoDashboard,
  putListing,
  sellerSession,
  sessionBid,
  sessionFor,
  signInBrowser,
  uniqueHandle,
} from "./helpers";

/** One delivery as it arrived: the raw bytes, and the headers that authenticate them. */
type Delivery = {
  readonly headers: IncomingHttpHeaders;
  /** The RAW body, never a re-serialised object — the signature is over these exact bytes. */
  readonly body: string;
};

/**
 * A receiver, on a port the operating system picks.
 *
 * Port 0 rather than a number chosen here: this suite runs four workers in parallel and a literal
 * port makes two specs fight over one socket, which surfaces as a delivery that "never arrived"
 * for whichever lost. Loopback, because the API deliberately refuses an `http` endpoint anywhere
 * else — a signature proves who sent a payload and does not hide it — and loopback is the one
 * place the rule does not apply because nothing crosses a network.
 *
 * It answers 204, so the worker records a delivery rather than an attempt. The failure ladder has
 * its own tests; what this one needs is the successful path actually completing.
 */
async function receiver(): Promise<{
  readonly url: string;
  readonly received: Delivery[];
  close: () => Promise<void>;
}> {
  const received: Delivery[] = [];
  const server: Server = createServer((request, response) => {
    let body = "";
    request.setEncoding("utf8");
    request.on("data", (chunk: string) => {
      body += chunk;
    });
    request.on("end", () => {
      received.push({ headers: request.headers, body });
      response.writeHead(204).end();
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  const { port } = server.address() as AddressInfo;
  return {
    url: `http://127.0.0.1:${port}/hook`,
    received,
    close: () =>
      new Promise<void>((resolve) => {
        server.close(() => resolve());
      }),
  };
}

/** Registers `url` for this session and returns the endpoint and the one sight of its secret. */
async function register(
  token: string,
  url: string,
): Promise<{ readonly id: string; readonly secret: string }> {
  const response = await fetch(`${API}/v1/my/webhooks`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ url }),
  });
  if (!response.ok) {
    throw new Error(`register(${url}) answered ${response.status}: ${await response.text()}`);
  }
  const made = (await response.json()) as { id: string; secret: string };
  // Asserted here rather than in the test body: every test below depends on the secret existing,
  // and a helper that returned `undefined` would fail them all with `verify` complaining about an
  // empty key — a message about the library rather than about the route that did not mint one.
  expect(made.secret, "the registration response carried no signing secret").toMatch(/^whsec_/);
  return made;
}

test.describe("outbound webhooks", () => {
  test("a real delivery verifies with the standard's own library, and a tampered one does not", async () => {
    const hook = await receiver();
    try {
      const handle = uniqueHandle("e2e-hook");
      const seller = await sellerSession(handle);
      await putListing(handle, {}, seller);

      // Registered BEFORE the bid, and that order is the test as much as the setup: an endpoint's
      // watermark is stamped at registration, so a subscription means "what happens from now on".
      // Registering afterwards would prove nothing about delivery and would fail as a silence.
      const endpoint = await register(seller, hook.url);

      const bidder = await sessionFor(`hook-bidder-${handle}`);
      await sessionBid(bidder, handle, {
        amountMinor: 7000,
        idempotencyKey: `hook-${handle}`,
      });

      // The worker fans out and posts on its own clock (500 ms idle). `toPass` polls rather than
      // sleeping, so a fast machine finishes immediately and a slow one still passes.
      await expect
        .poll(() => hook.received.length, {
          message: "the worker never posted a delivery to the registered endpoint",
          timeout: 20_000,
        })
        .toBeGreaterThan(0);

      const delivery = hook.received[0];
      expect(delivery, "a delivery was counted but not captured").toBeDefined();
      if (!delivery) return;

      // THE ASSERTION THE WHOLE FEATURE IS FOR. Not our signer — the specification's reference
      // implementation, handed the raw bytes and the three headers exactly as they arrived.
      const verifier = new Webhook(endpoint.secret);
      const payload = verifier.verify(delivery.body, {
        "webhook-id": String(delivery.headers["webhook-id"]),
        "webhook-timestamp": String(delivery.headers["webhook-timestamp"]),
        "webhook-signature": String(delivery.headers["webhook-signature"]),
      }) as {
        id?: string;
        type: string;
        data: {
          seller?: string;
          buyer?: string;
          sale?: string;
          schema_version?: number;
          slot_id?: string;
        };
      };

      // It is this seller's event, and it says what it is. A verified envelope carrying somebody
      // else's fact would still have passed the line above.
      //
      // `time.slot_won` and not a bid event, because a bid at or above the floor on a listing with
      // no lead time is not an auction — it is a completed sale, on the spot (the buy-now lane in
      // `engine.rs`). Pinned rather than loosened to "some event about me": which fact the wire
      // carries is exactly what an integrator writes their handler against, and a test that
      // accepted any of them would keep passing through the change that broke their code.
      expect(payload.type).toBe("time.slot_won");
      expect(payload.data.seller).toBe(handle);
      // The sale identity a receiver dedupes on. A webhook transport is at-least-once by design,
      // so an event that could not be deduplicated would make a correct receiver double-count.
      expect(payload.data.sale, "the sale carries no stable identity to dedupe on").toBeTruthy();
      expect(payload.data.buyer, "the sale does not say who bought").toBeTruthy();

      // The body names its EVENT (spec 033): a ULID that is not the delivery's id, the version of
      // the shape, and the slot. The replay must name the same event by the same id, or a receiver
      // that walks it after an outage acts on one fact twice.
      expect(payload.id, "the body carries no event id").toMatch(/^[0-9A-HJKMNP-TV-Z]{26}$/);
      expect(payload.id).not.toBe(String(delivery.headers["webhook-id"]));
      expect(payload.data.schema_version).toBe(2);
      expect(payload.data.slot_id, "a version 2 sale names its slot").toBeTruthy();
      const replay = await fetch(`${API}/v1/events`, { headers: { "x-ever-now-session": seller } });
      const replayed = (await replay.json()) as { events: Array<{ id: string; type: string }> };
      expect(
        replayed.events.map((event) => event.id),
        "the replay does not name the delivered event by its id",
      ).toContain(payload.id);

      // THE CONTROL: one byte different and the same library must refuse. Without this, a verifier
      // that accepted anything — or a header we never actually sent — reads as a pass.
      expect(
        () =>
          verifier.verify(`${delivery.body} `, {
            "webhook-id": String(delivery.headers["webhook-id"]),
            "webhook-timestamp": String(delivery.headers["webhook-timestamp"]),
            "webhook-signature": String(delivery.headers["webhook-signature"]),
          }),
        "a tampered payload verified — the signature is not being checked",
      ).toThrow();

      // And the delivery is on the operator's own ledger, with the endpoint it went to. "We tried
      // and your host refused" versus "we sent you nothing" is the whole of integration support,
      // which is why an attempt is a row rather than a queue entry.
      const listed = await fetch(`${API}/v1/my/webhooks`, {
        headers: { "x-ever-now-session": seller },
      });
      const body = await listed.text();
      expect(listed.ok, body).toBe(true);
      expect(body).toContain(endpoint.id);
      // The secret was shown once. It must not be on the list, in any shape.
      expect(body, "a signing secret came back on the endpoint list").not.toContain(
        endpoint.secret,
      );
      expect(body, "something secret-shaped came back on the endpoint list").not.toContain(
        "whsec_",
      );
    } finally {
      await hook.close();
    }
  });

  test("an endpoint hears its own account's events and not another seller's", async () => {
    const mine = await receiver();
    const theirs = await receiver();
    try {
      const handle = uniqueHandle("e2e-hk-own");
      const seller = await sellerSession(handle);
      await putListing(handle, {}, seller);
      await register(seller, mine.url);

      // A second account, registered in the same breath and subscribed to everything. It holds a
      // handle of its own, so it is a fully-fledged operator rather than an account the product
      // could plausibly have nothing to say to.
      const neighbourHandle = uniqueHandle("e2e-hk-nb");
      const neighbour = await sellerSession(neighbourHandle);
      await register(neighbour, theirs.url);

      const bidder = await sessionFor(`hook-bidder-${handle}`);
      await sessionBid(bidder, handle, {
        amountMinor: 7000,
        idempotencyKey: `hook-own-${handle}`,
      });

      // THE CONTROL FIRST: the event was delivered at all. Every absence below is meaningless
      // without it — a fan-out that posted nothing anywhere would satisfy them perfectly, and that
      // is precisely what the other direction of a scoping bug looks like.
      await expect
        .poll(() => mine.received.length, {
          message: "this seller's own endpoint was never posted their own event",
          timeout: 20_000,
        })
        .toBeGreaterThan(0);

      // The neighbour's receiver has had every one of those seconds to hear something, over the
      // same worker passes, so this is a waited absence rather than a race won by being asked
      // early.
      expect(
        theirs.received.map((delivery) => delivery.body),
        "another account's endpoint was sent this seller's market event",
      ).toEqual([]);
    } finally {
      await mine.close();
      await theirs.close();
    }
  });

  test("the replay answers the same account's events and refuses an anonymous caller", async () => {
    const handle = uniqueHandle("e2e-hk-rep");
    const seller = await sellerSession(handle);
    await putListing(handle, {}, seller);

    const bidder = await sessionFor(`hook-bidder-${handle}`);
    await sessionBid(bidder, handle, {
      amountMinor: 7000,
      idempotencyKey: `hook-replay-${handle}`,
    });

    // The pull side of the same boundary: a receiver that was down longer than the ladder waits
    // recovers here, and it must be able to see exactly what it would have been sent.
    const response = await fetch(`${API}/v1/events?limit=200`, {
      headers: { "x-ever-now-session": seller },
    });
    const body = await response.text();
    expect(response.ok, body).toBe(true);
    const replay = JSON.parse(body) as {
      events: { id: string; type: string; data: { seller?: string } }[];
    };
    expect(
      replay.events.some((event) => event.type === "time.slot_won" && event.data.seller === handle),
      "the replay did not carry this account's own sale",
    ).toBe(true);
    // Only this account's. The route is scoped in its statement, so nothing here belongs to
    // anybody else — including the corpus the suite seeds, which is hundreds of other sellers.
    expect(
      replay.events.every(
        (event) => event.data.seller === undefined || event.data.seller === handle,
      ),
      "the replay carried an event belonging to another seller",
    ).toBe(true);

    // THE CONTROL on the credential: the same URL with no session is refused, so the success
    // above is about being signed in rather than about the route being open to the world.
    const anonymous = await fetch(`${API}/v1/events?limit=200`);
    expect(anonymous.status, await anonymous.text()).toBe(401);
  });
  test("the console registers an endpoint, shows the secret once, and never again", async ({
    page,
    context,
  }) => {
    const hook = await receiver();
    try {
      // Through the PAGE, not the API. Row 71 is only finished when a person can do this: a
      // feature reachable solely by `curl` is a feature the product does not have, and the two
      // halves fail independently — the route can be right while the panel that calls it is not
      // wired to anything.
      const handle = uniqueHandle("e2e-hk-ui");
      await sellerSession(handle);
      await signInBrowser(context, handle);
      await gotoDashboard(page, "developers");

      const desk = page.locator("[data-dash-webhooks]");
      await expect(desk).toBeVisible();
      await expect(
        desk.locator("[data-webhooks-empty]"),
        "a desk with no endpoints did not say so",
      ).toBeVisible();

      await desk.locator("#webhook-url").fill(hook.url);
      await desk.getByRole("button", { name: "Register endpoint" }).click();

      // The one sight of the secret. If this is absent the operator has an endpoint they can
      // never verify a delivery from, and the only remedy is to disable it and start again.
      const minted = page.locator("[data-webhook-minted]");
      await expect(minted).toBeVisible();
      const secret = (await minted.locator("[data-webhook-secret]").innerText()).trim();
      expect(secret, "the console did not show a signing secret").toMatch(/^whsec_/);
      await expect(
        minted,
        "the page did not warn that this is the only time the secret is shown",
      ).toContainText(/only time/i);

      // The endpoint is listed, and the secret is gone for good. Reloaded rather than asserted
      // in place: the claim is that nothing can show it AGAIN, and a page that still held it in
      // memory would satisfy an in-place check while failing the operator's next visit.
      await gotoDashboard(page, "developers");
      await expect(page.locator("[data-webhook-row]").first()).toContainText(hook.url);
      expect(
        await page.content(),
        "the signing secret came back on a later page load",
      ).not.toContain(secret);

      // And it can be turned off from here, because an operator who cannot stop a delivery has
      // not been given a control — they have been given a commitment.
      await page
        .locator("[data-webhook-row]")
        .first()
        .getByRole("button", { name: "Disable" })
        .click();
      await expect(page.locator('[data-webhook-row][data-webhook-disabled="yes"]')).toBeVisible();
      // THE CONTROL: it is still listed. A disabled endpoint that vanished would leave "why did
      // my integration stop" unanswerable, which is the question the row exists for.
      await expect(page.locator("[data-webhook-row]").first()).toContainText(hook.url);
    } finally {
      await hook.close();
    }
  });
});
