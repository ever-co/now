// SPDX-License-Identifier: Apache-2.0
/**
 * A stranger cannot answer somebody else's release gate.
 *
 * If `answering_buyer` ended `None => Ok(claimed)`, then with no credential and `require_auth`
 * false the `buyer` field in the request body would be the identity. The engine's own check
 * ("only the slot's buyer holds this gate") would not save it, because **`GET /v1/slots/{id}` takes
 * no credential and names the buyer**. So the attack is two requests: read the name off the slot,
 * post it back.
 *
 * Three of four adversarial reviewers found this independently, and one placed it correctly as
 * pre-existing rather than introduced. Today it freezes a stranger's slot — a denial of service
 * against a seller's money. Under the ruled escrow policy the same call refunds, irreversibly.
 *
 * # The oracle is asserted here too, not assumed
 *
 * The first test proves the unauthenticated read really does hand out the buyer. Without that, a
 * later change could close the read and leave this file testing an attack that no longer has a
 * first step — passing for a reason that has nothing to do with the fix.
 *
 * # Why "401" alone would be a weak assertion
 *
 * The spec agent's Feature 007 contract is that every credential-free shape returns 401 **with zero
 * slot-freeze, domain, ledger or outbox mutation**. A handler that refused after freezing the slot
 * would satisfy a status assertion perfectly. So each refusal is followed by a re-read proving the
 * gate state is exactly what it was.
 */

import { expect, test } from "@playwright/test";

import { API, apiSession, sellerSession, uniqueHandle } from "./helpers";

/** A listing that sells through the escrow gate — `putListing` predates the flag and omits it. */
async function putEscrowListing(handle: string, token: string): Promise<void> {
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/listing`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      block_minutes: 60,
      floor_minor: 7000,
      currency: "USD",
      lead_minutes: 0,
      escrow: true,
    }),
  });
  if (response.status !== 204) {
    throw new Error(`escrow listing answered ${response.status}: ${await response.text()}`);
  }
}

type SlotState = { release_state?: string; buyer?: string };

async function readSlot(id: string): Promise<{ status: number; body: SlotState }> {
  const response = await fetch(`${API}/v1/slots/${encodeURIComponent(id)}`);
  return { status: response.status, body: (await response.json()) as SlotState };
}

/** Buys the seller's next slot as `buyerToken`, and returns the slot id. */
async function buyEscrowSlot(handle: string, buyerToken: string): Promise<string> {
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(handle)}/bids`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": buyerToken },
    body: JSON.stringify({
      bidder: "ignored-the-session-decides",
      amount_minor: 7000,
      currency: "USD",
      idempotency_key: `gate-identity:${handle}:${Date.now().toString(36)}`,
    }),
  });
  if (!response.ok) {
    throw new Error(`buy answered ${response.status}: ${await response.text()}`);
  }
  const placed = (await response.json()) as { slot_id?: string; slot?: { id?: string } };
  const id = placed.slot_id ?? placed.slot?.id;
  if (!id) throw new Error(`buy returned no slot id: ${JSON.stringify(placed)}`);
  return id;
}

async function gate(
  id: string,
  action: "confirm" | "dispute",
  headers: Record<string, string>,
  buyer: string,
) {
  const response = await fetch(`${API}/v1/slots/${encodeURIComponent(id)}/${action}`, {
    method: "POST",
    headers: { "content-type": "application/json", ...headers },
    body: JSON.stringify({ buyer }),
  });
  return { status: response.status, text: await response.text() };
}

test("the slot read hands out the buyer without a credential — the attack's first step", async () => {
  const handle = uniqueHandle("gate-oracle");
  await putEscrowListing(handle, await sellerSession(handle));
  const id = await buyEscrowSlot(handle, await apiSession(`gate-oracle-buyer-${handle}@e2e.test`));

  const seen = await readSlot(id);
  expect(seen.status).toBe(200);
  // If this ever stops naming the buyer, the tests below are still correct but are no longer
  // testing the attack that motivated them — and this assertion is what will say so.
  expect(typeof seen.body.buyer).toBe("string");
  expect(seen.body.buyer?.length).toBeGreaterThan(0);
});

for (const action of ["confirm", "dispute"] as const) {
  test(`a credential-free caller cannot ${action} a slot, even naming its real buyer`, async () => {
    const handle = uniqueHandle(`gate-${action.slice(0, 3)}`);
    await putEscrowListing(handle, await sellerSession(handle));
    const id = await buyEscrowSlot(handle, await apiSession(`gate-${action}-${handle}@e2e.test`));

    const before = await readSlot(id);
    // The attacker's whole trick: the buyer is not a secret.
    const stolen = before.body.buyer ?? "";
    expect(stolen).not.toBe("");

    const refused = await gate(id, action, {}, stolen);
    expect(refused.status).toBe(401);

    // The assertion that matters. A handler that refused AFTER acting would pass on status alone.
    const after = await readSlot(id);
    expect(after.body.release_state).toBe(before.body.release_state);
  });
}

/**
 * THE CONTROL, and this file is worthless without it: every assertion above is a refusal, and all
 * of them would pass on an endpoint that refused its own buyer too. That failure has a name here —
 * a gate nobody can answer strands the money in `pending` for ever, which is strictly worse than
 * the hole being closed.
 */
test("CONTROL: the real buyer, signed in, still holds the gate", async () => {
  const handle = uniqueHandle("gate-ctl");
  await putEscrowListing(handle, await sellerSession(handle));
  const buyerToken = await apiSession(`gate-ctl-buyer-${handle}@e2e.test`);
  const id = await buyEscrowSlot(handle, buyerToken);

  const answered = await gate(id, "dispute", { "x-ever-now-session": buyerToken }, "ignored");
  // Not 401: whatever the gate's own rules say about timing, the IDENTITY was accepted. A 409 here
  // would be the window refusing, which is a different endpoint's business and not this test's.
  expect(answered.status).not.toBe(401);
  expect(answered.status).not.toBe(403);
});
