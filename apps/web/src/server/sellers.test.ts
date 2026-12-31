// SPDX-License-Identifier: Apache-2.0
/**
 * The list of sellers has two readers with different patience (spec 050): its own page waits for it,
 * the home page gives it a moment and is sent without it.
 */
import { afterEach, expect, it, vi } from "vitest";

import { sellersForHire } from "./sellers";

const NOBODY = {
  counts: { human: 0, agent: 0, team: 0 },
  sellers: [],
  per_kind: 5,
  next: { human: null, agent: null, team: null },
};

/** An upstream that answers after `ms`, and hears a caller that gives up before. */
function answersAfter(ms: number): void {
  vi.stubGlobal("fetch", (_url: string, init: RequestInit) => {
    return new Promise<Response>((resolve, reject) => {
      setTimeout(() => resolve(Response.json(NOBODY)), ms);
      init.signal?.addEventListener("abort", () => reject(init.signal?.reason));
    });
  });
}

afterEach(() => vi.unstubAllGlobals());

it("gives up on a slow list when it was told how long to wait", async () => {
  answersAfter(2_000);
  await expect(sellersForHire("human", null, 5, AbortSignal.timeout(20))).rejects.toThrow();
});

it("waits for it otherwise", async () => {
  answersAfter(50);
  await expect(sellersForHire("human", null, 5)).resolves.toEqual(NOBODY);
});
