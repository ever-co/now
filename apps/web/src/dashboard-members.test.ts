// SPDX-License-Identifier: Apache-2.0
/**
 * The team-members editor's pure half (`~/dashboard/members`, spec 030 FR-020): how many rows it
 * draws, and what a submitted form says the list is.
 *
 * Each rule is pinned with the input that must break it — a row that is removed against the same
 * row kept, a reordered list against an untouched one, an agent's "run by" against a person's —
 * because the list is sent wholesale and a parser that dropped, duplicated or reordered a member
 * would rewrite a team's page on the next save.
 */
import { describe, expect, it } from "vitest";
import {
  MEMBER_FIELDS,
  memberRowCount,
  membersFromForm,
  OPERATED_CHOICES,
} from "./dashboard/members";
import { MAX_MEMBERS } from "./profile/members";

/** A submitted form as the action reads it: field name → value, `null` when not sent. */
function form(fields: Record<string, string>) {
  return (name: string): string | null => fields[name] ?? null;
}

/** One row's fields, with the name always set and the rest only when given. */
function row(index: number, values: Partial<Record<keyof typeof MEMBER_FIELDS, string>>) {
  const fields: Record<string, string> = {};
  for (const [key, value] of Object.entries(values)) {
    const name = MEMBER_FIELDS[key as keyof typeof MEMBER_FIELDS];
    if (typeof name === "function" && value !== undefined) fields[name(index)] = value;
  }
  return fields;
}

describe("how many rows the editor draws", () => {
  it("is every saved member plus two, at least three, at most the cap", () => {
    expect(memberRowCount(0)).toBe(3);
    expect(memberRowCount(1)).toBe(3);
    expect(memberRowCount(4)).toBe(6);
    expect(memberRowCount(MAX_MEMBERS - 1)).toBe(MAX_MEMBERS);
    expect(memberRowCount(MAX_MEMBERS)).toBe(MAX_MEMBERS);
    expect(MAX_MEMBERS).toBe(25);
  });
});

describe("reading the rows back", () => {
  it("keeps the rows in order, skipping empty ones, with only the fields that hold something", () => {
    const result = membersFromForm(
      form({
        [MEMBER_FIELDS.rows]: "4",
        [MEMBER_FIELDS.lead]: "0",
        ...row(0, {
          name: " Maya Chen ",
          kind: "human",
          role: "Accountable lead",
          handle: "Maya-Chen",
        }),
        ...row(1, { name: "", kind: "human" }),
        ...row(2, { name: "Atlas", kind: "agent", operated: "operated" }),
        ...row(3, { name: "Wren", kind: "agent", operated: "automated", role: "Tests" }),
      }),
    );
    expect(result).toEqual({
      ok: true,
      members: [
        {
          display_name: "Maya Chen",
          kind: "human",
          role: "Accountable lead",
          handle: "maya-chen",
          is_lead: true,
        },
        { display_name: "Atlas", kind: "agent", operated: true, is_lead: false },
        { display_name: "Wren", kind: "agent", role: "Tests", operated: false, is_lead: false },
      ],
    });
  });

  it("reorders by the position numbers, keeping ties in row order", () => {
    const fields = {
      [MEMBER_FIELDS.rows]: "3",
      ...row(0, { name: "A", order: "3" }),
      ...row(1, { name: "B", order: "1" }),
      ...row(2, { name: "C", order: "1" }),
    };
    const result = membersFromForm(form(fields));
    expect(result.ok && result.members.map((m) => m.display_name)).toEqual(["B", "C", "A"]);
    // Control: the numbers the form draws by default (1, 2, 3) change nothing.
    const untouched = membersFromForm(
      form({
        [MEMBER_FIELDS.rows]: "3",
        ...row(0, { name: "A", order: "1" }),
        ...row(1, { name: "B", order: "2" }),
        ...row(2, { name: "C", order: "3" }),
      }),
    );
    expect(untouched.ok && untouched.members.map((m) => m.display_name)).toEqual(["A", "B", "C"]);
    // A cleared or garbled position keeps the row's own place.
    const garbled = membersFromForm(
      form({
        [MEMBER_FIELDS.rows]: "2",
        ...row(0, { name: "A", order: "" }),
        ...row(1, { name: "B", order: "x" }),
      }),
    );
    expect(garbled.ok && garbled.members.map((m) => m.display_name)).toEqual(["A", "B"]);
  });

  it("drops a row marked remove, whatever it holds", () => {
    const fields: Record<string, string> = {
      [MEMBER_FIELDS.rows]: "2",
      ...row(0, { name: "A" }),
      ...row(1, { name: "B", remove: "on" }),
    };
    const result = membersFromForm(form(fields));
    expect(result.ok && result.members.map((m) => m.display_name)).toEqual(["A"]);
    // Control: the same row without the mark is kept.
    const { [MEMBER_FIELDS.remove(1)]: _mark, ...kept } = fields;
    const control = membersFromForm(form(kept));
    expect(control.ok && control.members.map((m) => m.display_name)).toEqual(["A", "B"]);
  });

  it("removing everyone is an empty list, which is a real answer", () => {
    const result = membersFromForm(
      form({ [MEMBER_FIELDS.rows]: "1", ...row(0, { name: "A", remove: "on" }) }),
    );
    expect(result).toEqual({ ok: true, members: [] });
  });

  it("marks exactly the lead row, and nobody when 'Nobody marked lead' is chosen", () => {
    const fields = {
      [MEMBER_FIELDS.rows]: "2",
      ...row(0, { name: "A" }),
      ...row(1, { name: "B" }),
    };
    const led = membersFromForm(form({ ...fields, [MEMBER_FIELDS.lead]: "1" }));
    expect(led.ok && led.members.map((m) => m.is_lead)).toEqual([false, true]);
    const unled = membersFromForm(form({ ...fields, [MEMBER_FIELDS.lead]: "" }));
    expect(unled.ok && unled.members.map((m) => m.is_lead)).toEqual([false, false]);
  });

  it("follows the lead mark through a reorder", () => {
    const result = membersFromForm(
      form({
        [MEMBER_FIELDS.rows]: "2",
        [MEMBER_FIELDS.lead]: "1",
        ...row(0, { name: "A", order: "2" }),
        ...row(1, { name: "B", order: "1" }),
      }),
    );
    expect(result.ok && result.members).toEqual([
      { display_name: "B", kind: "human", is_lead: true },
      { display_name: "A", kind: "human", is_lead: false },
    ]);
  });

  it("sends 'run by' for an agent only", () => {
    const result = membersFromForm(
      form({
        [MEMBER_FIELDS.rows]: "3",
        ...row(0, { name: "Person", kind: "human", operated: "operated" }),
        ...row(1, { name: "Agent", kind: "agent", operated: "" }),
        ...row(2, { name: "Bot", kind: "agent", operated: "automated" }),
      }),
    );
    expect(result.ok && result.members.map((m) => m.operated)).toEqual([
      undefined,
      undefined,
      false,
    ]);
    expect(OPERATED_CHOICES.map((choice) => choice.value)).toEqual(["", "operated", "automated"]);
  });

  it("refuses a row with a role or handle and no name, naming the row", () => {
    const result = membersFromForm(
      form({
        [MEMBER_FIELDS.rows]: "2",
        ...row(0, { name: "A" }),
        ...row(1, { name: "", role: "Designer" }),
      }),
    );
    expect(result).toEqual({ ok: false, error: "member 2 needs a name" });
  });

  it("refuses more members than the cap, which only an edited form can send", () => {
    const fields: Record<string, string> = { [MEMBER_FIELDS.rows]: String(MAX_MEMBERS + 1) };
    for (let index = 0; index <= MAX_MEMBERS; index += 1) {
      Object.assign(fields, row(index, { name: `M${index}` }));
    }
    expect(membersFromForm(form(fields))).toEqual({
      ok: false,
      error: `a team lists at most ${MAX_MEMBERS} members`,
    });
    // Control: at the cap the list goes through.
    fields[MEMBER_FIELDS.rows] = String(MAX_MEMBERS);
    const atCap = membersFromForm(form(fields));
    expect(atCap.ok && atCap.members).toHaveLength(MAX_MEMBERS);
  });

  it("reads only the rows the form says it drew", () => {
    const result = membersFromForm(
      form({ [MEMBER_FIELDS.rows]: "1", ...row(0, { name: "A" }), ...row(1, { name: "B" }) }),
    );
    expect(result.ok && result.members.map((m) => m.display_name)).toEqual(["A"]);
    expect(membersFromForm(form({}))).toEqual({ ok: true, members: [] });
  });
});
