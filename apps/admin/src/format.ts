// SPDX-License-Identifier: Apache-2.0
/**
 * The desk's presentation rules, as pure functions.
 *
 * They live here rather than inline in JSX for one reason: each of them is a claim a reader will
 * act on. "Overdue", "held", "$41.00", "3 hours ago" — a reviewer decides what to do next from
 * those words, so each one is asserted rather than eyeballed.
 */

/** Minor units to a displayable amount. Never a float: the input is an integer of cents. */
export function money(minor: number, currency: string): string {
  const negative = minor < 0;
  const absolute = Math.abs(minor);
  const whole = Math.trunc(absolute / 100);
  const cents = String(absolute % 100).padStart(2, "0");
  const symbol = currency === "USD" ? "$" : `${currency} `;
  return `${negative ? "−" : ""}${symbol}${whole.toLocaleString("en-US")}.${cents}`;
}

/**
 * A coarse "how long ago", for a queue that is scanned rather than read.
 *
 * Deliberately coarse and deliberately not live: a relative time that ticks would be a layout
 * shift on every row, and the exact instant is on the row anyway as a `title`. Future timestamps
 * — a clock skew between the API and this process — read as "just now" rather than as a negative
 * age, because "in −3 minutes" tells the reader nothing except that something is broken here.
 */
export function ago(iso: string, now: Date): string {
  const at = Date.parse(iso);
  if (Number.isNaN(at)) return "unknown";
  const seconds = Math.max(0, Math.floor((now.getTime() - at) / 1000));
  if (seconds < 60) return "just now";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return `${hours} h ago`;
  return `${Math.floor(hours / 24)} d ago`;
}

/** An instant, rendered for a person, in UTC. Unreadable input reads as such rather than "NaN". */
export function instant(iso: string | null | undefined): string {
  if (typeof iso !== "string" || iso.length === 0) return "—";
  const at = Date.parse(iso);
  if (Number.isNaN(at)) return "unknown";
  return `${new Date(at).toISOString().replace("T", " ").slice(0, 16)} UTC`;
}

/**
 * The screened surfaces, in the words a reviewer uses. The keys are the API's `surface` values
 * (`ever_now_moderation_api::Surface::as_str`).
 */
const SURFACES: Record<string, string> = {
  "profile.display_name": "display name",
  "profile.bio": "bio",
  handle: "handle",
  "tag.name": "tag name",
  "profile.link": "external link",
  "feedback.text": "feedback",
  "profile.team_member": "team member",
  "profile.model_info": "model line",
  "profile.skills": "skills",
  "profile.experience_summary": "experience summary",
  "profile.track_record": "track record",
};

/**
 * A surface, in words — falling back to the raw value rather than to "unknown".
 *
 * The fallback matters: a surface this build has not heard of is a queue row somebody still has to
 * decide on, and showing the raw key lets them. Hiding it behind "unknown" would make a new
 * screened surface look like corruption.
 */
export function surfaceLabel(surface: string): string {
  return SURFACES[surface] ?? surface;
}

/** A verdict, in the words D85 uses. */
export function verdictLabel(verdict: string, failureClass: string | null | undefined): string {
  if (verdict === "unavailable") {
    // The class is the actionable half — a timeout and an unconfigured gateway need different
    // people. "The screen could not answer" alone would send everyone to the same place.
    return `screen unavailable (${failureClass ?? "unclassified"})`;
  }
  return verdict;
}

/**
 * The tier line for a queue row: what was promised, and whether it has been missed.
 *
 * Priority 0 is AUP §8.4's published 24-hour promise for manifestly illegal content; everything
 * else is deliberately NOT a published number (D85 §c softened it), so it reads as words.
 */
export function tierLabel(priority: number): string {
  return priority === 0 ? "24 h — published promise" : "as soon as we can";
}

/** Whether a deadline has passed. Separated so the row's styling and its text cannot disagree. */
export function isOverdue(dueAt: string, now: Date): boolean {
  const due = Date.parse(dueAt);
  return !Number.isNaN(due) && due < now.getTime();
}

/**
 * What the desk says about the screen's own health beside the queue (D85 §3).
 *
 * The rule this encodes: **an empty queue and a dead screen must never look alike.** A screen that
 * has not answered in hours while the queue is empty is not a quiet day — it is a hold-everything
 * nobody has noticed, and every submission in that window is sitting unpublished.
 *
 * The 30-minute threshold is a display choice, not a ruling. It is long enough that an idle
 * marketplace does not cry wolf and short enough that a real outage surfaces within one working
 * pause. Nothing depends on the number being right: the timestamp itself is always shown.
 */
export function screenHealth(
  lastAnsweredAt: string | null,
  screening: boolean,
  now: Date,
): { level: "ok" | "warn" | "dead"; line: string } {
  if (!screening) {
    // The exact state `AppState::screen == None` produces. Fail-closed is correct, and this is
    // what it looks like from the desk — said plainly, because "no rows" would read as calm.
    return {
      level: "dead",
      line: "No screen is configured, so EVERY submission is being held. Nothing is publishing.",
    };
  }
  if (lastAnsweredAt === null) {
    return {
      level: "warn",
      line: "The screen has never answered in this deployment. Anything held is held by an outage, not by a category.",
    };
  }
  const at = Date.parse(lastAnsweredAt);
  if (Number.isNaN(at)) {
    return { level: "warn", line: "The screen's last answer has an unreadable timestamp." };
  }
  const minutes = Math.floor((now.getTime() - at) / 60_000);
  if (minutes > 30) {
    return {
      level: "warn",
      line: `The screen last answered ${ago(lastAnsweredAt, now)}. If that is longer than this marketplace is quiet, it is holding everything.`,
    };
  }
  return { level: "ok", line: `The screen last answered ${ago(lastAnsweredAt, now)}.` };
}
