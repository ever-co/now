// SPDX-License-Identifier: Apache-2.0
/** Reads the two decision forms of a trial request into the API's body (spec 040 FR-008). */

export type Decision =
  | { readonly ok: true; readonly body: Readonly<Record<string, unknown>> }
  | { readonly ok: false; readonly error: string };

/**
 * `start` is a `datetime-local` box, which carries no zone: the label says UTC, and UTC is what is
 * sent.
 */
export function decisionFrom(form: Pick<FormData, "get">): Decision {
  const text = (name: string) => String(form.get(name) ?? "").trim();
  if (text("decision") === "decline") {
    const reason = text("reason");
    return { ok: true, body: { decision: "decline", ...(reason ? { reason } : {}) } };
  }
  const start = text("start");
  if (start !== "" && !/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?$/.test(start)) {
    return { ok: false, error: "write the start as a date and a time in UTC" };
  }
  const seconds = start.length === 16 ? ":00" : "";
  return {
    ok: true,
    body: {
      decision: "approve",
      ...(start ? { scheduled_start: `${start}${seconds}Z` } : {}),
      ...(form.get("free_mail") === "on" ? { override_free_mail: true } : {}),
    },
  };
}
