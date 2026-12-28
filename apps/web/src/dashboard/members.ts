// SPDX-License-Identifier: Apache-2.0
/**
 * The dashboard's team-members editor, as pure functions: how many rows to draw, and what a
 * submitted form says the list now is (spec 030 FR-020).
 *
 * The editor is a plain form, like the link rows above it, so it works with no script: a row per
 * member plus a few empty ones, each with a name, a kind, a role, an optional handle and — for an
 * agent — whether a person runs it. Reordering is a position number per row, removing is a
 * checkbox, and the lead is one radio across the rows. Submit buttons per row would have been the
 * other way to move and remove, and they are not used on purpose: pressing Enter in any text box
 * submits a form through its FIRST submit button, which would have made "Move member 1 up" the
 * thing Enter does.
 *
 * The list is sent wholesale (the API replaces the stored one), so this module's job is to turn the
 * rows back into exactly the list the seller sees, in the order they asked for. Every rule about
 * what a member may be — the lead is a person, a handle is well formed and not repeated, at most
 * {@link MAX_MEMBERS} — is the API's, and its sentence is what the seller reads. The two checks
 * here are the ones only the form can make: a row with words in it and no name, and a submission
 * longer than the cap, which this form can only produce if somebody edited it.
 */

import { MAX_MEMBERS } from "../profile/members";

/** One member as `PUT /v1/my/profile` takes it (`members[]`, spec 030). */
export type MemberBody = {
  readonly display_name: string;
  readonly kind: "human" | "agent";
  readonly role?: string;
  readonly handle?: string;
  readonly operated?: boolean;
  readonly is_lead: boolean;
};

/** The form-field names, per row, in one place for the editor and the parser. */
export const MEMBER_FIELDS = {
  /** Hidden: how many rows the form drew, so the parser reads exactly those. Its presence is
   * also what says "this form edits members" — absent, the save leaves the stored list alone. */
  rows: "members-rows",
  /** One radio across every row; its value is the row index. */
  lead: "member-lead",
  name: (row: number) => `member-name-${row}`,
  kind: (row: number) => `member-kind-${row}`,
  role: (row: number) => `member-role-${row}`,
  handle: (row: number) => `member-handle-${row}`,
  operated: (row: number) => `member-operated-${row}`,
  order: (row: number) => `member-order-${row}`,
  remove: (row: number) => `member-remove-${row}`,
} as const;

/** What an agent row's "run by" select submits. */
export const OPERATED_CHOICES = [
  { value: "", label: "Not stated" },
  { value: "operated", label: "Run by a person" },
  { value: "automated", label: "Automated" },
] as const;

/**
 * How many rows the editor draws: every saved member and two empty ones, at least three, and
 * never more than the cap — the link editor's rule, with the team's own ceiling.
 */
export function memberRowCount(saved: number): number {
  return Math.min(Math.max(saved + 2, 3), MAX_MEMBERS);
}

/** What the parser reads a form through: `FormData.get`, as a string or nothing. */
export type FieldReader = (name: string) => string | null;

/** The outcome of reading the rows: the list to send, or the sentence to show instead. */
export type MembersFromForm =
  | { readonly ok: true; readonly members: readonly MemberBody[] }
  | { readonly ok: false; readonly error: string };

/**
 * The member list a submitted form describes, in the order the seller set.
 *
 * - A row whose name, role and handle are all empty is an empty row, not an error — the form
 *   always draws spare ones.
 * - A row marked "remove" is dropped whatever it holds.
 * - A row with a role or a handle and no name is refused here, naming the row, because the API's
 *   "each member needs a name" cannot say which of 25 rows it means.
 * - Order is each row's position number; a row with none (or one that is not a number) keeps its
 *   place, and ties keep the rows' own order, so leaving every number alone changes nothing.
 * - `operated` rides only on an agent, and the role and handle only when they hold something:
 *   the API refuses `operated` on a person, and reads an empty optional field as "none".
 */
export function membersFromForm(read: FieldReader): MembersFromForm {
  const declared = Number.parseInt(read(MEMBER_FIELDS.rows) ?? "", 10);
  const rows = Number.isFinite(declared) && declared > 0 ? declared : 0;
  const lead = read(MEMBER_FIELDS.lead);
  const text = (name: string) => (read(name) ?? "").trim();
  const kept: { member: MemberBody; order: number; row: number }[] = [];
  for (let row = 0; row < rows; row += 1) {
    if (read(MEMBER_FIELDS.remove(row)) === "on") continue;
    const name = text(MEMBER_FIELDS.name(row));
    const role = text(MEMBER_FIELDS.role(row));
    const handle = text(MEMBER_FIELDS.handle(row));
    if (name === "") {
      if (role === "" && handle === "") continue;
      return { ok: false, error: `member ${row + 1} needs a name` };
    }
    const kind = read(MEMBER_FIELDS.kind(row)) === "agent" ? "agent" : "human";
    const operated = read(MEMBER_FIELDS.operated(row));
    const order = Number.parseInt(text(MEMBER_FIELDS.order(row)), 10);
    kept.push({
      member: {
        display_name: name,
        kind,
        ...(role === "" ? {} : { role }),
        ...(handle === "" ? {} : { handle: handle.toLowerCase() }),
        ...(kind === "agent" && operated === "operated" ? { operated: true } : {}),
        ...(kind === "agent" && operated === "automated" ? { operated: false } : {}),
        is_lead: lead === String(row),
      },
      order: Number.isFinite(order) ? order : row + 1,
      row,
    });
  }
  if (kept.length > MAX_MEMBERS) {
    return { ok: false, error: `a team lists at most ${MAX_MEMBERS} members` };
  }
  kept.sort((a, b) => a.order - b.order || a.row - b.row);
  return { ok: true, members: kept.map((entry) => entry.member) };
}
