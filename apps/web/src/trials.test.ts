// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for `src/trials` — what a trial application says to the two people who read it, and what its
 * forms send (spec 040 FR-008, FR-019, FR-020).
 *
 * The same application reads differently before and after a deadline, and to the applicant and the
 * seller. Each case is read at both ends, so a sentence that never changes cannot pass.
 */
import { describe, expect, it } from "vitest";

import {
  answersFrom,
  applicantName,
  applicantWords,
  canCancel,
  canDecide,
  canPay,
  hoursText,
  lengthText,
  payHref,
  requestHref,
  sellerWords,
  standing,
  TRIAL_FIELDS,
  TRIAL_OFFER_FIELDS,
  type TrialApplication,
  type TrialStatus,
  trialOfferFrom,
} from "./trials/application";
import { decisionFrom } from "./trials/decision";

const application = (parts: Partial<TrialApplication> = {}): TrialApplication => ({
  id: "01JTR1A1",
  seller: "northwind",
  status: "applied",
  work_email: "ana@acme.example",
  company_key: "acme.example",
  free_mail: false,
  company: "Acme",
  website: "https://acme.example",
  repo_urls: [],
  tools: [],
  what_they_want_to_do: "Review our deploy scripts.",
  requested_members: null,
  hours: 4,
  proposed_start: "2026-11-03T09:00:00Z",
  scheduled_start: null,
  start_basis: "queue",
  fee: null,
  decide_by: "2026-11-02T12:00:00Z",
  pay_by: null,
  decline_reason: null,
  created_at: "2026-10-26T12:00:00Z",
  ...parts,
});
const approved = (parts: Partial<TrialApplication> = {}) =>
  application({
    status: "approved",
    fee: { amount_minor: 900, currency: "USD" },
    pay_by: "2026-11-01T12:00:00Z",
    scheduled_start: "2026-11-03T09:00:00Z",
    ...parts,
  });
const at = (iso: string) => new Date(iso);
const BEFORE = at("2026-10-30T12:00:00Z");

function form(entries: [string, string][]): FormData {
  const data = new FormData();
  for (const [name, value] of entries) data.append(name, value);
  return data;
}

describe("an application in words", () => {
  it("is open until its deadline, and over at that instant", () => {
    const waiting = application();
    expect(canDecide(waiting, at("2026-11-02T11:59:59Z"))).toBe(true);
    expect(canDecide(waiting, at("2026-11-02T12:00:00Z"))).toBe(false);
    expect(sellerWords(waiting, at("2026-11-02T12:00:00Z")).key).toBe("expired");

    expect(canPay(approved(), at("2026-11-01T11:59:59Z"))).toBe(true);
    expect(canPay(approved(), at("2026-11-01T12:00:00Z"))).toBe(false);
    expect(applicantWords(approved(), at("2026-11-01T12:00:00Z")).detail).toBe(
      "It was not paid in time. Nothing was charged.",
    );
  });

  it("names the fee and the deadline to the applicant once it is approved", () => {
    const words = applicantWords(approved(), BEFORE);
    expect(words.label).toBe("Approved");
    expect(words.detail).toContain("Pay the $9.00 fee by 2026-11-01 12:00 UTC");
  });

  it("promises a start only where the approval holds one", () => {
    expect(applicantWords(approved(), BEFORE).detail).toContain("It would start");
    expect(applicantWords(approved({ start_basis: "operator_slot" }), BEFORE).detail).toContain(
      "It starts 2026-11-03 09:00 UTC.",
    );
    expect(applicantWords(approved({ status: "paid" }), BEFORE).detail).toContain(
      "It starts 2026-11-03 09:00 UTC.",
    );
  });

  it("quotes a reason as the other person's words, and needs none", () => {
    const reason = "We are full this month";
    const declined = application({ status: "declined", decline_reason: reason });
    expect(applicantWords(declined, BEFORE).detail).toBe(
      `northwind wrote: "${reason}" Nothing was charged.`,
    );
    expect(sellerWords(declined, BEFORE).detail).toBe(`You wrote: "${reason}"`);
    expect(applicantWords(application({ status: "declined" }), BEFORE).detail).toBe(
      "Nothing was charged.",
    );
  });

  it("says until when the hours can be used, where they are no single block", () => {
    const block = approved({ status: "paid" });
    const hours = approved({ status: "paid", valid_days: 30 });
    expect(applicantWords(hours, BEFORE).detail).toBe(
      "It starts 2026-11-03 09:00 UTC. Your 4 hours can be used for 30 days from then. Your $9.00 fee is paid.",
    );
    expect(sellerWords(hours, BEFORE).detail).toContain("Its 4 hours can be used for 30 days");
    expect(applicantWords(block, BEFORE).detail).not.toContain("can be used");

    const running = { ...hours, status: "started" } as const;
    expect(sellerWords(running, BEFORE).detail).toBe(
      "It started 2026-11-03 09:00 UTC. Its 4 hours can be used until 2026-12-03 09:00 UTC. Hours not used by then expire.",
    );
    expect(sellerWords({ ...block, status: "started" }, BEFORE).detail).toBe(
      "It started 2026-11-03 09:00 UTC and lasts 4 hours.",
    );
    expect(lengthText({ hours: 4, valid_days: 30 })).toBe(
      "4 hours, to use within 30 days of the start. Hours not used by then expire.",
    );
    expect(lengthText({ hours: 4, valid_days: null })).toBe("4 hours");
  });

  const pool = {
    trial: true,
    slot_id: "01JSLOT",
    status: "active",
    minutes_total: 240,
    used_minutes: 90,
    refunded_minutes: 0,
    remaining_minutes: 150,
    currency: "USD",
    price_minor: 0,
    buyer_fee_minor: 0,
    starts_at: "2026-11-03T09:00:00Z",
    expires_at: "2026-12-03T09:00:00Z",
    closed_at: null,
    refunded_minor: 0,
  } as const;

  it("tells both how much of the hours is left, and the applicant how much they used", () => {
    const running = approved({ status: "started", valid_days: 30, pool });
    expect(applicantWords(running, BEFORE).detail).toBe(
      "2 h 30 min of 4 h left, to use until 2026-12-03 09:00 UTC. Hours not used by then expire.",
    );
    expect(sellerWords(running, BEFORE)).toEqual(applicantWords(running, BEFORE));
    const over = { ...pool, status: "expired" } as const;
    const ended = { ...running, status: "ended", pool: over } as const;
    expect(applicantWords(ended, BEFORE).detail).toContain("You used 1 h 30 min of 4 h");
    expect(sellerWords(ended, BEFORE).detail).toBe("Its 4 hours were used or have expired.");
    // All were used, and then the seller corrected a day down.
    const reopened = { ...running, status: "ended" } as const;
    expect(applicantWords(reopened, BEFORE)).toEqual(applicantWords(running, BEFORE));
    expect(standing(reopened, at("2026-12-03T09:00:00Z"))).toBe("ended");
  });

  it("lets the seller cancel a paid one until it starts, and nothing else", () => {
    const paid = approved({ status: "paid" });
    expect(canCancel(paid, at("2026-11-03T08:59:59Z"))).toBe(true);
    expect(canCancel(paid, at("2026-11-03T09:00:00Z"))).toBe(false);
    const untouched = { ...pool, used_minutes: 0, remaining_minutes: 240 } as const;
    expect(canCancel({ ...paid, pool: untouched }, BEFORE)).toBe(true);
    expect(canCancel({ ...paid, pool }, BEFORE)).toBe(false);
    const others: TrialStatus[] = ["applied", "approved", "started", "ended", "cancelled"];
    for (const status of others) {
      expect(canCancel(approved({ status }), BEFORE), status).toBe(false);
    }
  });

  it("has a label and a sentence for every state, for both readers", () => {
    const all: TrialStatus[] = [
      "applied",
      "approved",
      "declined",
      "paid",
      "started",
      "ended",
      "cancelled",
      "expired",
    ];
    for (const status of all) {
      for (const words of [applicantWords, sellerWords]) {
        const { label, detail } = words(approved({ status }), BEFORE);
        expect(label, status).not.toBe("");
        expect(detail, status).toMatch(/[."]$/);
        expect(detail, status).not.toMatch(/undefined|null|Invalid/);
      }
    }
  });

  it("names the applicant by the company, and by the address's domain without one", () => {
    expect(applicantName(application())).toBe("Acme");
    expect(applicantName(application({ company: null }))).toBe("acme.example");
  });

  it("counts hours in words and links with encoded names", () => {
    expect([hoursText(1), hoursText(4)]).toEqual(["1 hour", "4 hours"]);
    expect(requestHref("north&wind")).toBe("/dashboard/trial?seller=north%26wind");
    expect(payHref("a b")).toBe("/pay/trial?application=a%20b");
  });
});

describe("the request form", () => {
  it("sends every box, and leaves the empty ones out", () => {
    const answers = answersFrom(
      form([
        [TRIAL_FIELDS.company, " Acme "],
        [TRIAL_FIELDS.website, "acme.example"],
        [TRIAL_FIELDS.repos, "https://git.example/a\ngit.example/b"],
        [TRIAL_FIELDS.tools, "Postgres, Kubernetes\n"],
        [TRIAL_FIELDS.wants, "Review our deploy scripts."],
        [TRIAL_FIELDS.member, "wren"],
        [TRIAL_FIELDS.member, "maya"],
      ]),
    );
    expect(answers).toEqual({
      company: "Acme",
      website: "https://acme.example",
      repo_urls: ["https://git.example/a", "https://git.example/b"],
      tools: ["Postgres", "Kubernetes"],
      what_they_want_to_do: "Review our deploy scripts.",
      requested_members: ["wren", "maya"],
    });
    expect(answersFrom(form([[TRIAL_FIELDS.wants, "Help."]]))).toEqual({
      repo_urls: [],
      tools: [],
      what_they_want_to_do: "Help.",
    });
  });
});

describe("the seller's answer", () => {
  it("approves with the start read as UTC, and only says what was ticked", () => {
    expect(decisionFrom(form([["decision", "approve"]]))).toEqual({
      ok: true,
      body: { decision: "approve" },
    });
    expect(
      decisionFrom(
        form([
          ["decision", "approve"],
          ["start", "2026-11-04T10:00"],
          ["free_mail", "on"],
        ]),
      ),
    ).toEqual({
      ok: true,
      body: {
        decision: "approve",
        scheduled_start: "2026-11-04T10:00:00Z",
        override_free_mail: true,
      },
    });
  });

  it("refuses a start it cannot read instead of sending a guess", () => {
    const answer = decisionFrom(
      form([
        ["decision", "approve"],
        ["start", "tomorrow"],
      ]),
    );
    expect(answer.ok).toBe(false);
  });

  it("declines with or without a reason", () => {
    const declined = (reason: string) =>
      decisionFrom(
        form([
          ["decision", "decline"],
          ["reason", reason],
        ]),
      );
    expect(declined(" Full ")).toEqual({ ok: true, body: { decision: "decline", reason: "Full" } });
    expect(declined("")).toEqual({ ok: true, body: { decision: "decline" } });
  });
});

describe("the trial half of a listing", () => {
  const editor: [string, string] = [TRIAL_OFFER_FIELDS.editor, "1"];

  it("says nothing when the form did not draw it, so a saved trial stays", () => {
    expect(trialOfferFrom(form([[TRIAL_OFFER_FIELDS.hours, "4"]]))).toEqual({});
  });

  it("turns it on with its hours, and off without the tick", () => {
    expect(
      trialOfferFrom(
        form([editor, [TRIAL_OFFER_FIELDS.offered, "on"], [TRIAL_OFFER_FIELDS.hours, "2"]]),
      ),
    ).toEqual({ trial_offered: true, trial_hours: 2 });
    expect(trialOfferFrom(form([editor, [TRIAL_OFFER_FIELDS.hours, "2"]]))).toEqual({
      trial_offered: false,
    });
  });
});
