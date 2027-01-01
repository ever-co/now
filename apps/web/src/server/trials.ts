// SPDX-License-Identifier: Apache-2.0
/**
 * Trial applications over the API (spec 040): a seller's terms, the applications a person sent, the
 * ones a seller or a workspace received, and the writes on both sides.
 *
 * Every refusal comes back in the API's own words. A list that could not be read is `null`, which a
 * page says; an empty list is a different sentence.
 */

import type { TrialApplication, TrialTerms } from "~/trials/application";
import { answersFrom, TRIAL_FIELDS } from "~/trials/application";

import { call, type Outcome } from "./workspace";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** Whose list a seller's side reads: their own handle, or a workspace they help run. */
export type TrialDesk =
  | { readonly kind: "seller"; readonly id: string }
  | { readonly kind: "workspace"; readonly id: string };

/** One page of the applications a seller received, newest first. */
export type TrialPage = {
  readonly applications: readonly TrialApplication[];
  /** The cursor of the next page, or `null` on the last one. */
  readonly next_before: string | null;
};

/** The trial a seller offers, or `null` when they offer none. */
export async function trialTerms(seller: string): Promise<TrialTerms | null> {
  const response = await fetch(`${API}/v1/sellers/${encodeURIComponent(seller)}/trial`, {
    headers: { accept: "application/json" },
  });
  if (response.status === 404) return null;
  if (!response.ok) throw new Error(`trial: upstream returned ${response.status}`);
  return (await response.json()) as TrialTerms;
}

/** Every trial the signed-in person applied for, newest first; `null` when it cannot be read. */
export async function sentTrials(): Promise<readonly TrialApplication[] | null> {
  const answer = await call<{ applications: readonly TrialApplication[] }>(
    "/v1/my/trial-applications",
  ).catch(() => null);
  return answer?.ok ? answer.value.applications : null;
}

function deskPath(desk: TrialDesk): string {
  return desk.kind === "workspace"
    ? "/v1/seller-workspace/trial-applications"
    : `/v1/sellers/${encodeURIComponent(desk.id)}/trial-applications`;
}

function inWorkspace(desk: TrialDesk): { workspace?: string } {
  return desk.kind === "workspace" ? { workspace: desk.id } : {};
}

/** One page of the applications a desk received; `null` when it cannot be read. */
export async function receivedTrials(desk: TrialDesk, before?: string): Promise<TrialPage | null> {
  const query = before ? `?before=${encodeURIComponent(before)}` : "";
  const answer = await call<TrialPage>(`${deskPath(desk)}${query}`, inWorkspace(desk)).catch(
    () => null,
  );
  return answer?.ok ? answer.value : null;
}

/** Sends the request form. */
export async function applyForTrial(form: FormData): Promise<Outcome<TrialApplication>> {
  const seller = String(form.get(TRIAL_FIELDS.seller) ?? "");
  return call(`/v1/sellers/${encodeURIComponent(seller)}/trial-applications`, {
    method: "POST",
    body: answersFrom(form),
  });
}

/** Approves or declines one application. */
export async function decideTrial(
  desk: TrialDesk,
  id: string,
  body: Readonly<Record<string, unknown>>,
): Promise<Outcome<TrialApplication>> {
  return call(`${deskPath(desk)}/${encodeURIComponent(id)}/decision`, {
    method: "POST",
    body,
    ...inWorkspace(desk),
  });
}

/** Calls a paid trial off before it starts. */
export async function cancelTrial(desk: TrialDesk, id: string): Promise<Outcome<TrialApplication>> {
  return call(`${deskPath(desk)}/${encodeURIComponent(id)}/cancel`, {
    method: "POST",
    ...inWorkspace(desk),
  });
}
