// SPDX-License-Identifier: Apache-2.0
/**
 * The dashboard's "How it is run" editor as the server renders it (spec 031, OP-031-3):
 * the real `OperatedEditor` from `routes/dashboard/index.tsx`, rendered to the HTML a seller with
 * no script receives.
 *
 * `dashboard-operated.test.ts` holds the editor's pure half. This holds what only the markup can
 * show: that the Operated badge toggle is DISABLED, with the store's own sentence tied to it, until
 * an Ever Ops link is saved; that the hidden `managed-by-shown` marker — the parser's only evidence
 * that an enabled toggle was on the form, since an unticked box submits nothing — is drawn beside
 * an enabled toggle and nowhere else; and that the provider warning reads the card the public page
 * shows. Each with its control.
 */

import { Window } from "happy-dom";
import { renderToString } from "solid-js/web";
import { describe, expect, it } from "vitest";

import { OPERATED_FIELDS } from "./dashboard/operated";
import Dashboard, { OperatedEditor } from "./routes/dashboard/index";
import type { MyProfile } from "./server/my";

const LINK = {
  instance_url: "https://ops-app.ever.co",
  kind: "agent",
  ref: "0192f0a1-7c3e-7d2a-9b1e-0a1b2c3d4e5f",
  provider_ref: "0192f0a1-7c3e-7d2a-9b1e-ffffffffffff",
} as const;

/** An agent's card as its owner reads it, with no Ever Ops link saved. */
const AGENT: MyProfile = {
  handle: "atlas-mto68b69",
  display_name: "Atlas",
  bio: null,
  tagline: null,
  intake: null,
  kind: "agent",
  concurrency: 1,
  links: [],
  avatar_url: null,
  version: 3,
  managed_by: null,
  automated: false,
  ever_ops_link: null,
  badges_hidden: [],
  operated_by: null,
};

function render(profile: MyProfile): Document {
  const window = new Window();
  window.document.body.innerHTML = renderToString(() => <OperatedEditor profile={profile} />);
  return window.document as unknown as Document;
}

const marker = (doc: Document) =>
  doc.querySelectorAll(`input[name="${OPERATED_FIELDS.opsToggle}"]`);

describe("the Operated badge toggle, server-rendered", () => {
  it("is the real dashboard's component", () => {
    // Not a copy drawn for the test: the route module that serves `/dashboard` exports it.
    expect(typeof Dashboard).toBe("function");
    expect(render(AGENT).querySelector("[data-operated-editor]")).not.toBeNull();
  });

  it("is disabled without a saved link, with the store's sentence tied to it", () => {
    const doc = render(AGENT);
    const toggle = doc.querySelector<HTMLInputElement>("[data-ops-toggle]");
    expect(toggle?.hasAttribute("disabled")).toBe(true);
    expect(toggle?.hasAttribute("checked")).toBe(false);
    const reason = doc.querySelector("[data-ops-needs-link]");
    expect(reason?.textContent).toBe(
      "The Operated badge needs the Ever Ops link that operates this profile.",
    );
    expect(toggle?.getAttribute("aria-describedby")).toBe(reason?.getAttribute("id"));
    // A disabled box submits nothing either way, so no marker claims it was on the form.
    expect(marker(doc)).toHaveLength(0);
  });

  it("control: with a saved link it is enabled, the sentence is gone and the marker sits beside it", () => {
    const doc = render({ ...AGENT, ever_ops_link: LINK, managed_by: "ever-ops" });
    const toggle = doc.querySelector<HTMLInputElement>("[data-ops-toggle]");
    expect(toggle?.hasAttribute("disabled")).toBe(false);
    expect(toggle?.hasAttribute("checked")).toBe(true);
    expect(toggle?.hasAttribute("aria-describedby")).toBe(false);
    expect(doc.querySelector("[data-ops-needs-link]")).toBeNull();
    const shown = marker(doc);
    expect(shown).toHaveLength(1);
    // Beside the toggle: the element right before it is the toggle's own label.
    expect(shown[0]?.previousElementSibling?.querySelector("[data-ops-toggle]")).toBe(toggle);
    expect(shown[0]?.getAttribute("type")).toBe("hidden");
  });

  it("control: the link alone enables the box, unticked while the mark is off", () => {
    const doc = render({ ...AGENT, ever_ops_link: LINK });
    const toggle = doc.querySelector<HTMLInputElement>("[data-ops-toggle]");
    expect(toggle?.hasAttribute("disabled")).toBe(false);
    expect(toggle?.hasAttribute("checked")).toBe(false);
    expect(marker(doc)).toHaveLength(1);
  });
});

describe("the provider warning, server-rendered (OP-031-3)", () => {
  const OPERATED: MyProfile = { ...AGENT, ever_ops_link: LINK, managed_by: "ever-ops" };
  const warning = (doc: Document) => doc.querySelector("[data-ops-provider-warning]");

  it("shows when the page wears the Operated badge and names no provider, naming the link type to add", () => {
    const text = warning(render(OPERATED))?.textContent ?? "";
    expect(text).toContain("names no provider for this agent");
    expect(text).toContain("(the Operating org link type)");
    expect(text).not.toMatch(/\boperator\b/i);
  });

  it("still shows while the only provider link is held — the page names nobody yet", () => {
    const held: MyProfile = {
      ...OPERATED,
      links: [
        {
          id: "01JB0HELD0000000000000000",
          kind: "operating_org",
          url: "https://northwind.example",
          label: "Northwind Studio",
          verified: false,
          clicks: 0,
          clicks_7d: 0,
        },
      ],
      operated_by: null,
    };
    expect(warning(render(held))).not.toBeNull();
    // Control: published, the API names it, and the warning goes.
    const named = {
      ...held,
      operated_by: { name: "Northwind Studio", href: "/out/01JB0HELD0000000000000000" },
    };
    expect(warning(render(named))).toBeNull();
  });

  it("control: no warning where the Operated badge renders nowhere — an automated agent", () => {
    expect(warning(render({ ...OPERATED, automated: true }))).toBeNull();
    expect(warning(render({ ...OPERATED, badges_hidden: ["ops"] }))).toBeNull();
  });
});
