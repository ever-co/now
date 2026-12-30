// SPDX-License-Identifier: Apache-2.0
/**
 * The second-factor panel with BOTH of its forms answered — which only a live page has.
 *
 * `workspace-takeover.ssr.test.tsx` renders the real route, and a server render carries at most
 * one answered form (the flash). The state that matters here is the one after it: the seed was
 * shown, the confirmation then succeeded, and both answers are alive in the same page. So the
 * router's two hooks are stood in for and the panel is given the answers directly.
 *
 * Held: once the confirmation succeeds, the setup key, the recovery codes and the confirm form
 * are off the screen. "Shown once" would be a claim the page itself broke.
 */

import { renderToStringAsync } from "solid-js/web";
import { afterEach, describe, expect, it, vi } from "vitest";

type Submission = { pending: boolean; result: unknown; clear: () => void };

const answers = vi.hoisted(() => new Map<string, unknown>());

vi.mock("@solidjs/router", () => ({
  // An action is known to the panel by the name it was registered under.
  action: (_run: unknown, name: string) => ({ url: name }),
  useSubmission: (registered: { url: string }): Submission => ({
    pending: false,
    result: answers.get(registered.url),
    clear: () => {},
  }),
}));

import { FactorPanel } from "./factor-panel";

const SEED = "JBSWY3DPEHPK3PXPFACTORPANEL";
const CODES = Array.from({ length: 10 }, (_, index) => `rc-${index}-7m2qk`);
const ENROLLED = {
  ok: true,
  value: {
    provisioning_uri: `otpauth://totp/Ever%20Now:owner?secret=${SEED}&issuer=Ever%20Now`,
    recovery_codes: CODES,
  },
};

const render = (enrolled: boolean) =>
  renderToStringAsync(() => <FactorPanel state={{ available: true, enrolled }} />);

afterEach(() => {
  answers.clear();
});

describe("the second-factor panel, after the confirmation", () => {
  it("shows the key, the codes and the confirm form while the enrolment is unconfirmed", async () => {
    answers.set("second-factor-enrol", ENROLLED);
    const html = await render(false);
    expect(html).toContain(SEED);
    for (const code of CODES) expect(html).toContain(code);
    expect(html).toContain("data-factor-confirm");
    expect(html).toContain("workspace-factor-qr");
    expect(html).not.toContain("Your second factor is set up.");
  });

  it("takes the key, the codes and the confirm form off the screen once it is confirmed", async () => {
    answers.set("second-factor-enrol", ENROLLED);
    answers.set("second-factor-confirm", { ok: true, value: { enrolled: true } });
    // The overview has caught up too: this person now has a factor.
    const html = await render(true);
    expect(html).toContain("Your second factor is set up.");
    expect(html).not.toContain(SEED);
    for (const code of CODES) expect(html).not.toContain(code);
    expect(html).not.toContain("data-factor-confirm");
    expect(html).not.toContain("workspace-factor-qr");
    // What is left is the panel of somebody who has a factor.
    expect(html).toContain("Replace your second factor");
  });

  it("keeps them while a confirmation was refused, so the person can type the code again", async () => {
    answers.set("second-factor-enrol", ENROLLED);
    answers.set("second-factor-confirm", { ok: false, error: "the code is not valid" });
    const html = await render(false);
    expect(html).toContain("the code is not valid");
    expect(html).toContain(SEED);
    expect(html).toContain("data-factor-confirm");
    // The key is still on this page, so there is nothing to start again.
    expect(html).not.toContain("data-factor-restart");
  });
});
