// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import {
  ago,
  instant,
  isOverdue,
  money,
  screenHealth,
  surfaceLabel,
  tierLabel,
  verdictLabel,
} from "./format";

const NOW = new Date("2026-09-03T12:00:00Z");

describe("money", () => {
  it("renders minor units without ever touching a float", () => {
    expect(money(4_100, "USD")).toBe("$41.00");
    expect(money(5, "USD")).toBe("$0.05");
    expect(money(1_234_567, "USD")).toBe("$12,345.67");
  });

  it("marks a credit with a real minus sign, not a hyphen", () => {
    // The ledger's postings are signed, and half of every entry is negative. A hyphen renders
    // shorter than the digits beside it and is easy to lose when a column is scanned.
    expect(money(-9_000, "USD")).toBe("−$90.00");
  });

  it("names a currency it has no symbol for rather than guessing one", () => {
    expect(money(4_100, "EUR")).toBe("EUR 41.00");
  });
});

describe("ago", () => {
  it("reads coarsely, the way a queue is scanned", () => {
    expect(ago("2026-09-03T11:59:30Z", NOW)).toBe("just now");
    expect(ago("2026-09-03T11:30:00Z", NOW)).toBe("30 min ago");
    expect(ago("2026-09-03T06:00:00Z", NOW)).toBe("6 h ago");
    expect(ago("2026-08-30T12:00:00Z", NOW)).toBe("4 d ago");
  });

  it("reads a future timestamp as 'just now' rather than as a negative age", () => {
    // Clock skew between the API and this process is the only way to get here, and "in −3 minutes"
    // tells the reader nothing except that something is broken in a place they cannot fix.
    expect(ago("2026-09-03T12:05:00Z", NOW)).toBe("just now");
  });

  it("says so when the timestamp is unreadable", () => {
    expect(ago("yesterday", NOW)).toBe("unknown");
  });
});

describe("instant", () => {
  it("renders UTC, to the minute", () => {
    expect(instant("2026-09-03T12:34:56Z")).toBe("2026-09-03 12:34 UTC");
  });

  it("renders absence as an em dash and garbage as 'unknown' — never as NaN", () => {
    expect(instant(null)).toBe("—");
    expect(instant(undefined)).toBe("—");
    expect(instant("")).toBe("—");
    expect(instant("soon")).toBe("unknown");
  });
});

describe("surfaceLabel", () => {
  it("names every surface the API can send", () => {
    // The six of AUP §8.1, as `Surface::as_str` spells them.
    expect(surfaceLabel("profile.display_name")).toBe("display name");
    expect(surfaceLabel("profile.bio")).toBe("bio");
    expect(surfaceLabel("handle")).toBe("handle");
    expect(surfaceLabel("tag.name")).toBe("tag name");
    expect(surfaceLabel("profile.link")).toBe("external link");
    expect(surfaceLabel("feedback.text")).toBe("feedback");
    expect(surfaceLabel("profile.model_info")).toBe("model line");
    expect(surfaceLabel("profile.skills")).toBe("skills");
    expect(surfaceLabel("profile.experience_summary")).toBe("experience summary");
    expect(surfaceLabel("profile.track_record")).toBe("track record");
  });

  it("shows an unknown surface verbatim, because somebody still has to decide on it", () => {
    expect(surfaceLabel("listing.title")).toBe("listing.title");
  });
});

describe("verdictLabel", () => {
  it("passes a category verdict through", () => {
    expect(verdictLabel("fail", null)).toBe("fail");
    expect(verdictLabel("unsure", null)).toBe("unsure");
  });

  it("carries the failure class, because a timeout and a missing key need different people", () => {
    expect(verdictLabel("unavailable", "timeout")).toBe("screen unavailable (timeout)");
    expect(verdictLabel("unavailable", null)).toBe("screen unavailable (unclassified)");
  });
});

describe("tierLabel and isOverdue", () => {
  it("publishes the 24 h promise only for priority 0", () => {
    expect(tierLabel(0)).toBe("24 h — published promise");
    expect(tierLabel(1)).toBe("as soon as we can");
  });

  it("agrees with the clock in both directions", () => {
    expect(isOverdue("2026-09-03T11:59:00Z", NOW)).toBe(true);
    expect(isOverdue("2026-09-03T12:01:00Z", NOW)).toBe(false);
    expect(isOverdue("whenever", NOW)).toBe(false);
  });
});

describe("screenHealth", () => {
  it("is calm when the screen answered recently", () => {
    const health = screenHealth("2026-09-03T11:55:00Z", true, NOW);
    expect(health.level).toBe("ok");
    expect(health.line).toContain("5 min ago");
  });

  it("warns when the screen has gone quiet, so an empty queue is not read as a quiet day", () => {
    // D85 §3: "a silent hold-everything is indistinguishable from a quiet day". This is the line
    // that makes them distinguishable.
    const health = screenHealth("2026-09-03T06:00:00Z", true, NOW);
    expect(health.level).toBe("warn");
    expect(health.line).toContain("6 h ago");
  });

  it("says plainly that nothing is publishing when no screen is configured", () => {
    const health = screenHealth(null, false, NOW);
    expect(health.level).toBe("dead");
    expect(health.line).toContain("EVERY submission is being held");
  });

  it("distinguishes 'never answered' from 'answered a while ago'", () => {
    const health = screenHealth(null, true, NOW);
    expect(health.level).toBe("warn");
    expect(health.line).toContain("never answered");
  });

  it("does not present an unreadable timestamp as healthy", () => {
    expect(screenHealth("not-a-date", true, NOW).level).toBe("warn");
  });
});
