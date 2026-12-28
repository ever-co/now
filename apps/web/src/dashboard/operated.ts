// SPDX-License-Identifier: Apache-2.0
/**
 * The dashboard's editor for how an agent or a team is run and what it has done, as pure
 * functions: which rows to draw, what the Operated toggle may do, when to warn, and what a
 * submitted form says the nine facts now are (spec 031 FR-005, FR-008, FR-017, OP-031-3).
 *
 * The editor is plain form fields, like the members editor beside it, so it works with no script:
 * text boxes, two selects, checkboxes, a textarea with one skill per line, and a row per past
 * engagement with a position number and a remove box. Offered to agents and teams and hidden for a
 * person — presentation only: the API accepts every field on every kind (D50 §1), and refuses
 * nothing here by kind.
 *
 * **A field is sent only when its editor was on the form.** Each of the three fieldsets carries a
 * hidden marker, and the parser reads a fieldset only when its marker came back, so a save from a
 * form that never showed the editor — a person's, or one from before this feature — leaves every
 * stored fact alone (the API's absent-keeps rule). An editor that was shown sends what it shows,
 * empty included, because empty is how a seller clears a field.
 *
 * Every rule about what a value may be is the API's, and its sentence is what the seller reads.
 * The checks here are the ones only the form can make: a half-filled Ever Ops link, an engagement
 * row with words in it and no project, a submission longer than the cap.
 */

/** The store's caps (`crates/plugins/profiles/src/operated.rs`), held against it by a test. */
export const MAX_TRACK_RECORD = 20;
export const MAX_SKILLS = 20;
export const MAX_SKILL = 40;
export const MAX_MODEL_INFO = 120;
export const MAX_EXPERIENCE = 500;
export const MAX_INSTANCE_URL = 200;
export const MAX_REF = 64;

/**
 * Why the Operated toggle is disabled without a link — the API's refusal, in the API's words,
 * so a seller who reaches the refusal some other way reads the same sentence the toggle shows.
 */
export const OPS_NEEDS_LINK =
  "the Operated badge needs the Ever Ops link that operates this profile";

/** The form-field names in one place, for the editor and the parser. */
export const OPERATED_FIELDS = {
  /** Hidden: the "How it is run" fieldset was on the form. */
  runEditor: "operated-editor",
  /** Hidden, and only beside an ENABLED Operated toggle: a disabled box submits nothing either way. */
  opsToggle: "managed-by-shown",
  managedBy: "managed_by",
  /** An agent's "who runs it": "", "operated" or "automated". */
  automated: "automated",
  /** Hidden: which switch-offs the form drew, comma-separated (`ops`, `automated`). */
  switches: "badge-switches",
  show: (badge: "ops" | "automated") => `show-badge-${badge}`,
  linkInstance: "ever-ops-instance-url",
  linkKind: "ever-ops-kind",
  linkRef: "ever-ops-ref",
  linkProviderRef: "ever-ops-provider-ref",
  /** Hidden: the "What it can do" fieldset was on the form. */
  experienceEditor: "experience-editor",
  modelInfo: "model_info",
  autonomy: "autonomy",
  skills: "skills",
  experienceSummary: "experience_summary",
  /** Hidden: how many engagement rows the form drew. Its presence says the editor was there. */
  trackRows: "track-rows",
  project: (row: number) => `track-project-${row}`,
  role: (row: number) => `track-role-${row}`,
  operator: (row: number) => `track-operator-${row}`,
  outcome: (row: number) => `track-outcome-${row}`,
  from: (row: number) => `track-from-${row}`,
  to: (row: number) => `track-to-${row}`,
  order: (row: number) => `track-order-${row}`,
  remove: (row: number) => `track-remove-${row}`,
} as const;

/** What an agent's "who runs it" select offers, and the fact each choice saves. */
export const RUN_CHOICES = [
  { value: "", label: "Not stated" },
  { value: "operated", label: "A person operates it" },
  { value: "automated", label: "Nobody: it is automated" },
] as const;

/** What the autonomy select offers; `""` clears it. */
export const AUTONOMY_CHOICES = [
  { value: "", label: "Not stated" },
  { value: "supervised", label: "Supervised: a person checks its work as it goes" },
  { value: "autonomous", label: "Autonomous: it works on its own" },
] as const;

/** What an Ever Ops link can point at on its instance. */
export const LINK_KIND_CHOICES = [
  { value: "agent", label: "An agent" },
  { value: "team", label: "A team" },
  { value: "human", label: "A person" },
] as const;

/** The private link as the API takes it and gives it back to the owner. */
export type EverOpsLink = {
  readonly instance_url: string;
  readonly kind: string;
  readonly ref: string;
  readonly provider_ref: string;
};

/** One engagement as `PUT /v1/my/profile` takes it. */
export type TrackEntryBody = {
  readonly project: string;
  readonly role?: string;
  readonly operator?: string;
  readonly outcome?: string;
  readonly from: string;
  readonly to?: string;
};

/** The part of a profile save this editor writes. Absent keys keep what is stored. */
export type OperatedBody = {
  readonly managed_by?: string | null;
  readonly ever_ops_link?: EverOpsLink | null;
  readonly automated?: boolean | null;
  readonly badges_hidden?: readonly string[];
  readonly model_info?: string;
  readonly autonomy?: string;
  readonly skills?: readonly string[];
  readonly experience_summary?: string;
  readonly track_record?: readonly TrackEntryBody[];
};

/** What the editor reads back from the owner's card (`/v1/my/overview`). */
export type OperatedState = {
  readonly kind?: string;
  readonly managed_by?: string | null;
  readonly automated?: boolean | null;
  readonly ever_ops_link?: EverOpsLink | null;
  readonly badges_hidden?: readonly string[];
  /** A team's whole list as its owner reads it, held members included and marked. */
  readonly members?: readonly {
    readonly kind: string;
    readonly operated: boolean | null;
    readonly held?: boolean;
  }[];
  /**
   * What the public page says under "Operated by" (`null`: it names nobody). The API builds it
   * from PUBLISHED links only, so a provider link still waiting on review names nobody yet.
   */
  readonly operated_by?: { readonly name: string } | null;
  /** The badge set as the API derived it, on a read that carries one (the owner's does not yet). */
  readonly badges?: readonly string[] | null;
  /** Every link the owner saved, held ones included — read only by an API older than `operated_by`. */
  readonly links?: readonly { readonly kind: string }[];
};

/** What the parser reads a form through: `FormData.get`, as a string or nothing. */
export type FieldReader = (name: string) => string | null;

/** The outcome of reading the form: the fields to send, or the sentence to show instead. */
export type OperatedFromForm =
  | { readonly ok: true; readonly body: OperatedBody }
  | { readonly ok: false; readonly error: string };

/** How many engagement rows the editor draws: every saved one and two spare, at least three. */
export function trackRowCount(saved: number): number {
  return Math.min(Math.max(saved + 2, 3), MAX_TRACK_RECORD);
}

/**
 * The Operated toggle's state. Enabled only while an Ever Ops link is stored, because the mark is a
 * statement about the link: without one it is drawn disabled, with {@link OPS_NEEDS_LINK}
 * beside it, and the seller saves the link first. Read from what is STORED, because a form with no
 * script cannot enable a box when a field above it is filled in.
 */
export function opsToggle(state: OperatedState): {
  readonly enabled: boolean;
  readonly checked: boolean;
  readonly reason: string | null;
} {
  const enabled = state.ever_ops_link != null;
  return {
    enabled,
    checked: enabled && state.managed_by === "ever-ops",
    reason: enabled ? null : OPS_NEEDS_LINK,
  };
}

/**
 * Whether the public page wears the Operated badge right now — the badge rule (`badges::derive` in
 * the profiles plugin), read off the owner's card for the one thing the editor needs it for, the
 * warning below. It decides nothing a reader sees: every page draws the set the API derived.
 *
 * The API's own set when the read carries one; otherwise the rule, restated: the Ever Ops link AND
 * the mark AND not switched off, and then an agent that says a person operates it
 * (`automated: false` — unsaid is not operated), or a team with an operated agent among its
 * PUBLISHED members. Never a person.
 */
export function wearsOps(state: OperatedState): boolean {
  if (Array.isArray(state.badges)) return state.badges.includes("ops");
  if (state.ever_ops_link == null || state.managed_by !== "ever-ops") return false;
  if ((state.badges_hidden ?? []).includes("ops")) return false;
  if (state.kind === "agent") return state.automated === false;
  if (state.kind === "team") {
    return (state.members ?? []).some(
      (member) => member.kind === "agent" && member.operated === true && member.held !== true,
    );
  }
  return false;
}

/**
 * OP-031-3: a warning, never a refusal, when the page wears the Operated badge and names no
 * provider — an operated agent or team whose page cannot say who stands behind it.
 *
 * Both halves are what the public page shows, not what the form holds: the Operated badge is {@link
 * wearsOps}, so a mark that renders nowhere (an automated agent, a team with no operated member, a
 * hidden Ops label) needs no provider beside it; and "named" is the card's `operated_by`, so a provider
 * link held for review — saved, and on no page — does not quiet the warning. Only a payload from an
 * API older than `operated_by` is read from its links.
 *
 * The provider link is the link type the editor calls "Operating org". It is never called the
 * "Operator" here: on this form an operator is the person who drives the agent through Ever Ops.
 */
export function providerWarning(state: OperatedState): string | null {
  const named =
    state.operated_by !== undefined
      ? state.operated_by !== null
      : (state.links ?? []).some((link) => link.kind === "operating_org");
  if (!wearsOps(state) || named) return null;
  const noun = state.kind === "team" ? "team" : "agent";
  return (
    `Your page shows the Operated badge, and names no provider for this ${noun}. Add a provider link below ` +
    `(the Operating org link type) naming who answers for it, so buyers can see who stands behind it.`
  );
}

/** A form value, trimmed, or `""` when the field was not sent. */
function text(read: FieldReader, name: string): string {
  return (read(name) ?? "").trim();
}

/**
 * The Ever Ops link the three boxes describe: `null` when all three are empty (that removes the
 * link, and the mark with it), the link when all three are filled, and a sentence naming what is
 * missing when only some are — a half link is not something the seller meant to save.
 */
function linkFromForm(
  read: FieldReader,
): { ok: true; link: EverOpsLink | null } | { ok: false; error: string } {
  const instance = text(read, OPERATED_FIELDS.linkInstance);
  const ref = text(read, OPERATED_FIELDS.linkRef);
  const provider = text(read, OPERATED_FIELDS.linkProviderRef);
  if (instance === "" && ref === "" && provider === "") return { ok: true, link: null };
  const missing = [
    ...(instance === "" ? ["the instance address"] : []),
    ...(ref === "" ? ["the id of what it operates"] : []),
    ...(provider === "" ? ["your provider id"] : []),
  ];
  if (missing.length > 0) {
    return {
      ok: false,
      error: `the Ever Ops link needs ${missing.join(" and ")}: fill in all three, or clear them to remove the link`,
    };
  }
  const kind = text(read, OPERATED_FIELDS.linkKind);
  return {
    ok: true,
    link: {
      instance_url: instance,
      kind: kind === "" ? "agent" : kind,
      ref,
      provider_ref: provider,
    },
  };
}

/** The skills box: one per line, trimmed, blank lines dropped. Order is the seller's. */
export function skillsFromText(value: string): string[] {
  return value
    .split(/\r?\n/)
    .map((skill) => skill.trim())
    .filter((skill) => skill !== "");
}

/**
 * The experience summary, as one block: a pasted paragraph break becomes a space, because the
 * store keeps the summary as one unbroken block and would otherwise refuse the paste outright.
 */
export function summaryFromText(value: string): string {
  return value.replace(/\s*[\r\n]+\s*/g, " ").trim();
}

/**
 * The engagement rows, in the order the seller set — the members editor's rules, for this list:
 * an empty row is a spare, a removed row is dropped whatever it holds, a position number reorders
 * and ties keep the rows' own order.
 */
function trackFromForm(
  read: FieldReader,
): { ok: true; entries: TrackEntryBody[] } | { ok: false; error: string } {
  const declared = Number.parseInt(read(OPERATED_FIELDS.trackRows) ?? "", 10);
  const rows = Number.isFinite(declared) && declared > 0 ? declared : 0;
  const kept: { entry: TrackEntryBody; order: number; row: number }[] = [];
  for (let row = 0; row < rows; row += 1) {
    if (read(OPERATED_FIELDS.remove(row)) === "on") continue;
    const project = text(read, OPERATED_FIELDS.project(row));
    const role = text(read, OPERATED_FIELDS.role(row));
    const operator = text(read, OPERATED_FIELDS.operator(row));
    const outcome = text(read, OPERATED_FIELDS.outcome(row));
    const from = text(read, OPERATED_FIELDS.from(row));
    const to = text(read, OPERATED_FIELDS.to(row));
    if (project === "") {
      if (role === "" && operator === "" && outcome === "" && from === "" && to === "") continue;
      return { ok: false, error: `engagement ${row + 1} needs a project` };
    }
    if (from === "") {
      return { ok: false, error: `engagement ${row + 1} needs the month it started` };
    }
    const order = Number.parseInt(text(read, OPERATED_FIELDS.order(row)), 10);
    kept.push({
      entry: {
        project,
        ...(role === "" ? {} : { role }),
        ...(operator === "" ? {} : { operator }),
        ...(outcome === "" ? {} : { outcome }),
        from,
        ...(to === "" ? {} : { to }),
      },
      order: Number.isFinite(order) ? order : row + 1,
      row,
    });
  }
  if (kept.length > MAX_TRACK_RECORD) {
    return { ok: false, error: `a track record lists at most ${MAX_TRACK_RECORD} engagements` };
  }
  kept.sort((a, b) => a.order - b.order || a.row - b.row);
  return { ok: true, entries: kept.map((item) => item.entry) };
}

/**
 * What a submitted form says the nine facts now are — only the ones whose editor was on it.
 *
 * - **How it is run**: the Ever Ops link (all three boxes, or none to remove it); the mark, only
 *   when its toggle was enabled — and never beside a removal, because removing the link removes the
 *   mark in the same save (FR-008) and asking for both is a contradiction the API would refuse;
 *   an agent's "who runs it"; and the switch-offs the form drew, as the list of badges unticked.
 * - **What it can do**: the model line, the autonomy, the skills (one per line), the summary.
 * - **Past engagements**: the rows, in the seller's order.
 */
export function operatedFromForm(read: FieldReader): OperatedFromForm {
  const body: Record<string, unknown> = {};
  if (read(OPERATED_FIELDS.runEditor) !== null) {
    const link = linkFromForm(read);
    if (!link.ok) return link;
    body.ever_ops_link = link.link;
    if (link.link !== null && read(OPERATED_FIELDS.opsToggle) !== null) {
      body.managed_by = read(OPERATED_FIELDS.managedBy) === "ever-ops" ? "ever-ops" : null;
    }
    const run = read(OPERATED_FIELDS.automated);
    if (run !== null) {
      body.automated = run === "automated" ? true : run === "operated" ? false : null;
    }
    const drawn = (read(OPERATED_FIELDS.switches) ?? "")
      .split(",")
      .filter((badge): badge is "ops" | "automated" => badge === "ops" || badge === "automated");
    if (drawn.length > 0) {
      body.badges_hidden = drawn.filter((badge) => read(OPERATED_FIELDS.show(badge)) !== "on");
    }
  }
  if (read(OPERATED_FIELDS.experienceEditor) !== null) {
    body.model_info = text(read, OPERATED_FIELDS.modelInfo);
    body.autonomy = text(read, OPERATED_FIELDS.autonomy);
    body.skills = skillsFromText(read(OPERATED_FIELDS.skills) ?? "");
    body.experience_summary = summaryFromText(read(OPERATED_FIELDS.experienceSummary) ?? "");
  }
  if (read(OPERATED_FIELDS.trackRows) !== null) {
    const track = trackFromForm(read);
    if (!track.ok) return track;
    body.track_record = track.entries;
  }
  return { ok: true, body: body as OperatedBody };
}
