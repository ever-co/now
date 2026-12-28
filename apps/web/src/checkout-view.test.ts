// SPDX-License-Identifier: Apache-2.0
/**
 * The checkout markup (`checkout/view.ts`), asserted as the string it ships as.
 *
 * These are the structural guarantees — the ones that must hold before any script runs, because
 * they are what a visitor with a slow connection, a blocked script or a screen reader gets. Three
 * of them are absences, and each carries the control that proves the assertion can fail:
 *
 *  - a signed-in buyer is shown **no** email field (control: a signed-out one is),
 *  - the seller market's sheet is **hidden** until asked for (control: `/claim`'s is not),
 *  - the payment block carries **no** amount until the server sends one (control: the nodes that
 *    will hold it exist, so "no amount" is a rendered blank rather than a missing element).
 */
import { describe, expect, it } from "vitest";

import {
  type CheckoutPanel,
  claimDoneUrl,
  claimPrefill,
  renderActivationCheckout,
  renderCheckout,
  renderClaimCheckout,
  renderNoCheckout,
  renderReturn,
} from "./checkout/view";

const PANEL: CheckoutPanel = {
  kind: "bid",
  tos: "2026-09-01",
  privacy: "2026-09-01",
  signedIn: false,
  hidden: false,
};

describe("the payment block", () => {
  it("asks a signed-out buyer for the address their account will be created under", () => {
    const html = renderCheckout(PANEL);
    expect(html).toContain("data-checkout-email");
    // The consequence stated before the field is filled, not after: this address IS the account.
    expect(html).toContain("Paying creates your Ever Now account");

    // The control: signed in, the field is gone entirely — the session's address wins, and a box
    // suggesting otherwise would be offering a choice that does not exist.
    expect(renderCheckout({ ...PANEL, signedIn: true })).not.toContain("data-checkout-email");
  });

  it("carries the legal versions it is displaying, for the API to check", () => {
    const html = renderCheckout(PANEL);
    expect(html).toContain('data-checkout-tos="2026-09-01"');
    expect(html).toContain('data-checkout-privacy="2026-09-01"');
  });

  it("puts the acceptance beside real links to the two documents", () => {
    const html = renderCheckout(PANEL);
    expect(html).toContain('href="/tos"');
    expect(html).toContain('href="/privacy"');
    expect(html).toContain("data-checkout-accept");
  });

  /**
   * Document order is the guarantee: what it costs, then what you are agreeing to, then the card,
   * then the acceptance, then the button. A buyer must not be able to reach the pay control
   * without having passed the disclosures — and on a page with no CSS, order is all there is.
   */
  it("puts the figures and the disclosures before the card and the button", () => {
    const html = renderCheckout(PANEL);
    const at = (needle: string) => html.indexOf(needle);
    expect(at("data-checkout-charged")).toBeLessThan(at("data-checkout-disclosures"));
    expect(at("data-checkout-disclosures")).toBeLessThan(at("data-payment-element"));
    expect(at("data-payment-element")).toBeLessThan(at("data-checkout-accept"));
    // `data-checkout-pay` is a PREFIX of `data-checkout-payment`, and searching for the short
    // form found the wrapper instead of the button — the assertion failed for the right reason
    // and told the wrong story. The button is named by an attribute only it carries.
    expect(at("data-checkout-accept")).toBeLessThan(at("data-checkout-pay disabled"));
  });

  it("ships the pay button disabled and the payment block hidden", () => {
    const html = renderCheckout(PANEL);
    // Both are the script's to open. A pressable pay button before a payment exists is a control
    // whose failure mode is silence.
    expect(html).toContain("data-checkout-payment hidden");
    expect(html).toContain("data-checkout-pay disabled");
    expect(html).toContain("data-checkout-hosted hidden");
  });

  it("states no figure and no disclosure of its own", () => {
    const html = renderCheckout(PANEL);
    // Every number and every legal sentence is the API's (D79, D86, D89, D93 copy lives in
    // crates/checkout/src/disclosures.rs). A currency symbol in this file would be a second
    // source of truth for money.
    expect(html).not.toMatch(/\$\d/);
    expect(html).not.toContain("refund");
    // The control: the empty nodes those strings land in DO exist, so the absence above is copy
    // that has not arrived rather than a block that was never rendered.
    expect(html).toContain("data-checkout-disclosures");
    expect(html).toContain("data-checkout-amount");
    expect(html).toContain("data-checkout-fee");
  });

  it("explains the missing card box to a visitor with no JavaScript", () => {
    expect(renderCheckout(PANEL)).toContain("<noscript>");
    expect(renderCheckout(PANEL)).toContain("never reaches Ever Now");
  });

  it("hides the sheet when its owner will open it, and not otherwise", () => {
    // The seller market: most visitors came to read a profile, so no card box is open.
    expect(renderCheckout({ ...PANEL, hidden: true })).toContain("hidden\n    aria-labelledby");
    // The control: `/claim` exists only to take a payment, so its block is open on arrival.
    expect(renderCheckout(PANEL)).not.toContain("hidden\n    aria-labelledby");
  });
});

describe("the claim entry", () => {
  it("asks for a handle only when the buyer has none", () => {
    const withHandle = renderClaimCheckout(
      { tag: "rust", amount: "25", market: "human" },
      { ...PANEL, kind: "claim", signedIn: true },
      false,
    );
    expect(withHandle).not.toContain("data-checkout-handle");

    // The control, and the case that is easy to miss: signed in but never claimed a handle. Rank
    // belongs to a seller, so that claim is refused at the quote — a page with no field to fix it
    // would be a page that cannot succeed.
    const withoutHandle = renderClaimCheckout(
      { tag: "rust", amount: "25", market: "human" },
      { ...PANEL, kind: "claim", signedIn: true },
      true,
    );
    expect(withoutHandle).toContain("data-checkout-handle");
  });

  it("prefills only values the form would accept", () => {
    expect(claimPrefill({ tag: "Rust", amount: "25.50", market: "agent" })).toEqual({
      tag: "rust",
      amount: "25.50",
      market: "agent",
    });
    // A mangled shared link costs a keystroke, never an error page — and never a value the button
    // is about to be refused for.
    expect(claimPrefill({ tag: "not a tag!", amount: "twenty", market: "martian" })).toEqual({
      tag: "",
      amount: "",
      market: "human",
    });
    expect(claimPrefill({})).toEqual({ tag: "", amount: "", market: "human" });
  });

  /**
   * Spec 032: a paid claim lands on the board it was bought on. A team's Teams claim must not land
   * on the bare tag URL — the Humans board, the one board of that tag the team is not on. The
   * Humans claim is the control: the bare URL it always was.
   */
  it("lands a paid claim on the board it bought rank on", () => {
    const landing = (market: string) =>
      claimDoneUrl(claimPrefill({ tag: "rust", amount: "5", market }));
    expect(landing("team")).toBe("/tag/rust?market=teams");
    expect(landing("agent")).toBe("/tag/rust?market=agents");
    expect(landing("human")).toBe("/tag/rust");
    // A board the form does not offer is the Humans one, as the prefill reads it.
    expect(landing("martian")).toBe("/tag/rust");
    // The prefill reads the Teams board's own word, so the form opens on it too.
    expect(claimPrefill({ tag: "rust", market: "team" }).market).toBe("team");
  });

  it("escapes what arrived in the query string", () => {
    const html = renderClaimCheckout(
      { tag: "rust", amount: '"><script>alert(1)</script>', market: "human" },
      { ...PANEL, kind: "claim", signedIn: true },
      false,
    );
    // The amount prefill is refused by `claimPrefill` in practice; this asserts the renderer does
    // not depend on that — two independent defences, because one of them is a regex.
    expect(html).not.toContain("<script>alert(1)</script>");
  });

  it("emits a handle pattern the browser can actually compile", () => {
    // The browser compiles a `pattern` attribute with the `v` (unicodeSets) flag, and there a
    // trailing `-` before `]` is a syntax error — which made `/claim` throw at load and left the
    // field unvalidated. This asserts the emitted pattern compiles under the SAME flag the browser
    // uses, not merely as a bare regex.
    const html = renderClaimCheckout(
      { tag: "rust", amount: "25", market: "human" },
      { ...PANEL, kind: "claim", signedIn: true },
      true,
    );
    const pattern = html.match(/pattern="([^"]*)"/)?.[1] ?? "";
    expect(pattern, "the handle field must carry a pattern").not.toBe("");
    expect(
      () => new RegExp(pattern, "v"),
      `pattern ${pattern} must compile under the v flag`,
    ).not.toThrow();
    // It still validates the right shape: a real handle passes, a bad one is rejected.
    const compiled = new RegExp(`^(?:${pattern})$`, "v");
    expect(compiled.test("maria")).toBe(true);
    expect(compiled.test("Maria")).toBe(false);

    // The control: the old trailing-hyphen form DOES throw under the same flag — so "it compiles"
    // is a fact about this pattern, not about `new RegExp` never throwing. The pattern is held in a
    // variable so it is compiled at runtime (a `/…/v` literal would be a parse-time syntax error
    // that breaks the whole file, which is the very trap this test exists to catch).
    const trailingHyphen = "[a-z][a-z0-9-]{2,29}";
    expect(() => new RegExp(trailingHyphen, "v")).toThrow();
  });

  it("uses a text field with a decimal keyboard, never a number spinner", () => {
    const html = renderClaimCheckout(
      { tag: "", amount: "", market: "human" },
      { ...PANEL, kind: "claim", signedIn: true },
      false,
    );
    // A spinner rounds, localises the separator and discards what it cannot parse — three ways to
    // lose a digit of somebody's money.
    expect(html).toContain('inputmode="decimal"');
    expect(html).not.toContain('type="number"');
  });
});

describe("the activation entry", () => {
  it("offers no amount field, because the price is not the browser's to choose", () => {
    const html = renderActivationCheckout({ ...PANEL, kind: "activation", signedIn: true });
    expect(html).not.toContain("data-checkout-amount-input");
    // The control: it IS an entry form with a button — the absence above is a deliberate omission
    // rather than a form that failed to render.
    expect(html).toContain("data-checkout-form");
    expect(html).toContain("data-checkout-continue");
  });
});

describe("the return page", () => {
  it("renders a state it has not yet asked about, and nothing else", () => {
    const html = renderReturn();
    expect(html).toContain("data-checkout-return");
    expect(html).toContain("Checking your payment…");
    // No card, no figures, no form: the browser's return is not authority (D83 §3), so this page
    // has nothing to say until the server tells it something.
    expect(html).not.toContain("data-payment-element");
    expect(html).not.toContain("data-checkout-pay");
  });
});

describe("direct mode", () => {
  it("renders one purchase control, and it is the one that works", () => {
    const html = renderNoCheckout({
      href: "/dashboard?claim_tag=rust",
      label: "Claim from your dashboard",
    });
    expect(html).toContain('data-checkout="direct"');
    expect(html).toContain('href="/dashboard?claim_tag=rust"');
    // Never beside a card box: a page with two purchase controls has one that silently fails.
    expect(html).not.toContain("data-payment-element");
    expect(html).not.toContain("data-checkout-accept");
  });
});
