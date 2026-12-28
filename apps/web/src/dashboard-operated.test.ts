// SPDX-License-Identifier: Apache-2.0
/**
 * The run-and-experience editor's pure half (`~/dashboard/operated`, spec 031): the Operated
 * badge toggle's state, the provider warning, how many engagement rows to draw, and what a
 * submitted form says the nine facts now are.
 *
 * The rule the whole module exists for is "send a field only when its editor was on the form",
 * so every fieldset is pinned twice: with its marker (the fields are sent, empty ones as clears)
 * and without it (nothing is sent, so a save from a form that never drew it keeps what is stored).
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import {
  OPERATED_FIELDS as F,
  MAX_EXPERIENCE,
  MAX_INSTANCE_URL,
  MAX_MODEL_INFO,
  MAX_REF,
  MAX_SKILL,
  MAX_SKILLS,
  MAX_TRACK_RECORD,
  OPS_NEEDS_LINK,
  operatedFromForm,
  opsToggle,
  providerWarning,
  skillsFromText,
  summaryFromText,
  trackRowCount,
  wearsOps,
} from "./dashboard/operated";

/** A submitted form as the action reads it: field name → value, `null` when not sent. */
function form(fields: Record<string, string>) {
  return (name: string): string | null => fields[name] ?? null;
}

const LINK = {
  instance_url: "https://ops-app.ever.co",
  kind: "agent",
  ref: "0192f0c1-agent",
  provider_ref: "0192f0c1-provider",
} as const;

/** The "How it is run" fieldset as a stored, linked agent's form submits it untouched. */
const RUN: Record<string, string> = {
  [F.runEditor]: "1",
  [F.linkInstance]: LINK.instance_url,
  [F.linkKind]: LINK.kind,
  [F.linkRef]: LINK.ref,
  [F.linkProviderRef]: LINK.provider_ref,
  [F.opsToggle]: "1",
  [F.managedBy]: "ever-ops",
  [F.automated]: "operated",
  [F.switches]: "ops,automated",
  [F.show("ops")]: "on",
  [F.show("automated")]: "on",
};

describe("the Operated badge toggle", () => {
  it("is disabled with the store's sentence until a link is saved", () => {
    expect(opsToggle({})).toEqual({ enabled: false, checked: false, reason: OPS_NEEDS_LINK });
    expect(OPS_NEEDS_LINK).toBe(
      "the Operated badge needs the Ever Ops link that operates this profile",
    );
    // A mark with no link is not shown as on, even if a stale payload said so.
    expect(opsToggle({ managed_by: "ever-ops", ever_ops_link: null }).checked).toBe(false);
  });

  it("control: with the link it is enabled, and checked while the mark is on", () => {
    expect(opsToggle({ ever_ops_link: LINK })).toEqual({
      enabled: true,
      checked: false,
      reason: null,
    });
    expect(opsToggle({ ever_ops_link: LINK, managed_by: "ever-ops" }).checked).toBe(true);
  });
});

describe("the provider warning (OP-031-3)", () => {
  /** An operated agent's card as its owner reads it: linked, marked, a person runs it. */
  const OPERATED = {
    kind: "agent",
    ever_ops_link: LINK,
    managed_by: "ever-ops",
    automated: false,
    badges_hidden: [],
    links: [{ kind: "website" }],
    operated_by: null,
  } as const;
  const BY_NORTHWIND = { name: "Northwind Studio" } as const;

  it("warns when the page wears the Operated badge and names no provider, and never refuses", () => {
    expect(wearsOps(OPERATED)).toBe(true);
    expect(providerWarning(OPERATED)).toMatch(/names no provider for this agent/);
    // Control: the page names one, so there is nothing to warn about.
    expect(providerWarning({ ...OPERATED, operated_by: BY_NORTHWIND })).toBeNull();
  });

  it("names the link by the type the editor offers, and never calls it the Operator", () => {
    const sentence = providerWarning(OPERATED) ?? "";
    expect(sentence).toContain("provider link");
    expect(sentence).toContain("(the Operating org link type)");
    // On this form "operator" is the person who drives the agent through Ever Ops (the glossary),
    // so the sentence about who answers for it may not use the word at all.
    expect(sentence).not.toMatch(/\boperator\b/i);
  });

  it("is still on when the only provider link is held for review — the page names nobody", () => {
    // The owner's read lists the held link (it is theirs to edit) while `operated_by`, built
    // from published links only, is null. The links rule must not read the held link as a name.
    const held = { ...OPERATED, links: [{ kind: "operating_org" }], operated_by: null };
    expect(providerWarning(held)).not.toBeNull();
    // Control: once it is published the API names it, and the warning goes.
    expect(providerWarning({ ...held, operated_by: BY_NORTHWIND })).toBeNull();
  });

  it("says nothing where the Operated badge renders nowhere: automated, unsaid, a person, switched off", () => {
    expect(providerWarning({ ...OPERATED, automated: true })).toBeNull();
    expect(providerWarning({ ...OPERATED, automated: null })).toBeNull();
    expect(providerWarning({ ...OPERATED, kind: "human" })).toBeNull();
    expect(providerWarning({ ...OPERATED, badges_hidden: ["ops"] })).toBeNull();
    expect(providerWarning({ ...OPERATED, managed_by: null })).toBeNull();
    expect(providerWarning({ ...OPERATED, ever_ops_link: null })).toBeNull();
    // Control: each of those, put back, warns again — the same card, one fact apart.
    expect(providerWarning({ ...OPERATED, automated: false })).not.toBeNull();
  });

  it("follows a team's published operated members, as the team's Ops does", () => {
    const team = (members: { kind: string; operated: boolean | null; held?: boolean }[]) => ({
      ...OPERATED,
      kind: "team",
      automated: null,
      members,
    });
    const reviewer = { kind: "agent", operated: true, held: false };
    expect(wearsOps(team([reviewer]))).toBe(true);
    expect(providerWarning(team([reviewer]))).toMatch(/names no provider for this team/);
    // A team whose agents are all automated, or whose operated one is held, wears no Operated
    // badge.
    expect(providerWarning(team([{ ...reviewer, operated: false }]))).toBeNull();
    expect(providerWarning(team([{ ...reviewer, held: true }]))).toBeNull();
    expect(providerWarning(team([{ kind: "human", operated: true }]))).toBeNull();
    expect(providerWarning(team([]))).toBeNull();
  });

  it("takes the API's badge set when a read carries one, over its own reading", () => {
    expect(providerWarning({ ...OPERATED, badges: ["agent"] })).toBeNull();
    expect(
      providerWarning({ ...OPERATED, automated: true, badges: ["agent", "ops"] }),
    ).not.toBeNull();
  });

  it("reads the links only from an API older than operated_by", () => {
    const { operated_by: _dropped, ...older } = OPERATED;
    expect(providerWarning(older)).not.toBeNull();
    expect(providerWarning({ ...older, links: [{ kind: "operating_org" }] })).toBeNull();
  });
});

describe("how many engagement rows the editor draws", () => {
  it("is every saved one plus two, at least three, at most the cap", () => {
    expect(trackRowCount(0)).toBe(3);
    expect(trackRowCount(4)).toBe(6);
    expect(trackRowCount(MAX_TRACK_RECORD)).toBe(MAX_TRACK_RECORD);
  });
});

describe("what a submitted form sends", () => {
  it("sends nothing at all from a form that drew none of the editors — a person's", () => {
    const result = operatedFromForm(form({ display_name: "Maya", [F.managedBy]: "ever-ops" }));
    expect(result).toEqual({ ok: true, body: {} });
  });

  it("sends the link, the mark, who runs it and the switch-offs from a linked agent's form", () => {
    expect(operatedFromForm(form(RUN))).toEqual({
      ok: true,
      body: { ever_ops_link: LINK, managed_by: "ever-ops", automated: false, badges_hidden: [] },
    });
  });

  it("turns the mark off with null when its enabled toggle comes back unticked", () => {
    const { [F.managedBy]: _ticked, ...unticked } = RUN;
    const result = operatedFromForm(form(unticked));
    expect(result.ok && result.body.managed_by).toBeNull();
  });

  it("control: sends no mark at all when the toggle was drawn disabled", () => {
    // A disabled box submits nothing whether or not it looked ticked, so its absence says nothing.
    const { [F.opsToggle]: _shown, [F.managedBy]: _ticked, ...disabled } = RUN;
    const result = operatedFromForm(form(disabled));
    expect(result.ok && "managed_by" in result.body).toBe(false);
  });

  it("removes the link with null and leaves the mark to the API, which clears it in the same save", () => {
    const cleared = { ...RUN, [F.linkInstance]: "", [F.linkRef]: "", [F.linkProviderRef]: "" };
    const result = operatedFromForm(form(cleared));
    expect(result.ok && result.body.ever_ops_link).toBeNull();
    // Asking for the mark beside a removal is the contradiction the API refuses: not sent.
    expect(result.ok && "managed_by" in result.body).toBe(false);
  });

  it("refuses a half-filled link, naming what is missing", () => {
    const half = { ...RUN, [F.linkRef]: "", [F.linkProviderRef]: "" };
    const result = operatedFromForm(form(half));
    expect(result).toEqual({
      ok: false,
      error:
        "the Ever Ops link needs the id of what it operates and your provider id: fill in all three, or clear them to remove the link",
    });
  });

  it("reads who runs it: operated, automated, or not stated as a clear", () => {
    const read = (value: string) => {
      const result = operatedFromForm(form({ ...RUN, [F.automated]: value }));
      return result.ok ? result.body.automated : "refused";
    };
    expect(read("operated")).toBe(false);
    expect(read("automated")).toBe(true);
    expect(read("")).toBeNull();
    // A team's form draws no "who runs it", and then nothing is sent for it.
    const { [F.automated]: _run, ...team } = RUN;
    const result = operatedFromForm(form({ ...team, [F.switches]: "ops" }));
    expect(result.ok && "automated" in result.body).toBe(false);
  });

  it("switches off exactly the badges whose box came back unticked", () => {
    const { [F.show("ops")]: _m, ...mOff } = RUN;
    const result = operatedFromForm(form(mOff));
    expect(result.ok && result.body.badges_hidden).toEqual(["ops"]);
    // Only the switches the form drew: a team's form has no Automated switch to read as off.
    const { [F.show("automated")]: _a, ...teamForm } = RUN;
    const team = operatedFromForm(form({ ...teamForm, [F.switches]: "ops" }));
    expect(team.ok && team.body.badges_hidden).toEqual([]);
    // A tampered marker naming the kind badge is not passed on.
    const tampered = operatedFromForm(form({ ...RUN, [F.switches]: "agent,ops" }));
    expect(tampered.ok && tampered.body.badges_hidden).toEqual([]);
  });

  it("sends the Experience fields, empty ones as clears, only with their marker", () => {
    const fields = {
      [F.experienceEditor]: "1",
      [F.modelInfo]: "  Claude Opus 4.1 ",
      [F.autonomy]: "supervised",
      [F.skills]: "TypeScript\r\n\n  Code review \n",
      [F.experienceSummary]: "Reviews pull requests.\r\n\r\nFor fintech teams.",
    };
    expect(operatedFromForm(form(fields))).toEqual({
      ok: true,
      body: {
        model_info: "Claude Opus 4.1",
        autonomy: "supervised",
        skills: ["TypeScript", "Code review"],
        experience_summary: "Reviews pull requests. For fintech teams.",
      },
    });
    const emptied = operatedFromForm(form({ [F.experienceEditor]: "1" }));
    expect(emptied).toEqual({
      ok: true,
      body: { model_info: "", autonomy: "", skills: [], experience_summary: "" },
    });
    // Control: the same values with no marker send nothing.
    const { [F.experienceEditor]: _marker, ...unmarked } = fields;
    expect(operatedFromForm(form(unmarked))).toEqual({ ok: true, body: {} });
  });

  it("reads the engagement rows in the seller's order, skipping spares and removals", () => {
    const fields = {
      [F.trackRows]: "4",
      [F.project(0)]: "Billing rewrite",
      [F.role(0)]: "Lead reviewer",
      [F.operator(0)]: "Maya Chen",
      [F.from(0)]: "2026-03",
      [F.to(0)]: "2026-06",
      [F.order(0)]: "2",
      [F.project(1)]: "Ledger audit",
      [F.outcome(1)]: "Found three issues",
      [F.from(1)]: "2026-08",
      [F.order(1)]: "1",
      [F.project(2)]: "Dropped",
      [F.from(2)]: "2026-01",
      [F.remove(2)]: "on",
      [F.order(3)]: "4",
    };
    expect(operatedFromForm(form(fields))).toEqual({
      ok: true,
      body: {
        track_record: [
          { project: "Ledger audit", outcome: "Found three issues", from: "2026-08" },
          {
            project: "Billing rewrite",
            role: "Lead reviewer",
            operator: "Maya Chen",
            from: "2026-03",
            to: "2026-06",
          },
        ],
      },
    });
    // The editor drawn and every row cleared is a seller removing the whole record.
    expect(operatedFromForm(form({ [F.trackRows]: "3" }))).toEqual({
      ok: true,
      body: { track_record: [] },
    });
  });

  it("refuses a row with words and no project, or a project with no start month, by its number", () => {
    expect(operatedFromForm(form({ [F.trackRows]: "3", [F.role(1)]: "Reviewer" }))).toEqual({
      ok: false,
      error: "engagement 2 needs a project",
    });
    expect(
      operatedFromForm(form({ [F.trackRows]: "3", [F.project(0)]: "Billing rewrite" })),
    ).toEqual({ ok: false, error: "engagement 1 needs the month it started" });
  });

  it("refuses more rows than the cap, which only an edited form can submit", () => {
    const fields: Record<string, string> = { [F.trackRows]: String(MAX_TRACK_RECORD + 1) };
    for (let row = 0; row <= MAX_TRACK_RECORD; row += 1) {
      fields[F.project(row)] = `Project ${row}`;
      fields[F.from(row)] = "2026-01";
    }
    expect(operatedFromForm(form(fields))).toEqual({
      ok: false,
      error: `a track record lists at most ${MAX_TRACK_RECORD} engagements`,
    });
  });
});

describe("the two text helpers", () => {
  it("reads one skill per line and one block of summary", () => {
    expect(skillsFromText("a\n\n b \r\nc")).toEqual(["a", "b", "c"]);
    expect(skillsFromText("   ")).toEqual([]);
    expect(summaryFromText(" one \n two\r\n\r\nthree ")).toBe("one two three");
  });
});

describe("the editor's caps are the store's", () => {
  it("matches every constant in crates/plugins/profiles/src/operated.rs", () => {
    const source = readFileSync(
      join(import.meta.dirname, "../../../crates/plugins/profiles/src/operated.rs"),
      "utf8",
    );
    const caps: Record<string, number> = {
      MAX_TRACK_RECORD,
      MAX_SKILLS,
      MAX_SKILL,
      MAX_MODEL_INFO,
      MAX_EXPERIENCE,
      MAX_INSTANCE_URL,
      MAX_REF,
    };
    for (const [name, value] of Object.entries(caps)) {
      const declared = new RegExp(`pub const ${name}: usize = (\\d+);`).exec(source)?.[1];
      // The control: the pattern found the constant, so a mismatch is a mismatch.
      expect(declared, name).toBeDefined();
      expect(value, name).toBe(Number(declared));
    }
  });
});
