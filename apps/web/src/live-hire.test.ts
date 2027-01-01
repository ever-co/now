// SPDX-License-Identifier: Apache-2.0
/**
 * `live/hire.js` against the page's own markup (spec 050 FR-007): a seller changes, its row says so,
 * nothing else moves, and a page that cannot keep up says since when.
 *
 * The file under test is the one that ships, evaluated as a browser would run it, over markup from
 * the page's own renderer. The stream and the read are fakes; the timers are vitest's.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { hireTopics, renderHire, type SellerList } from "./hire/view";
import { type ProviderSeller, renderProvider, renderSellerBuy } from "./provider/view";

const SCRIPT = readFileSync(join(import.meta.dirname, "live", "hire.js"), "utf8");

class FakeEventSource extends EventTarget {
  static opened: FakeEventSource[] = [];
  constructor(readonly url: string) {
    super();
    FakeEventSource.opened.push(this);
  }
  emit(name: string, data?: unknown): void {
    const message = new Event(name) as Event & { data?: string };
    if (data !== undefined) message.data = JSON.stringify(data);
    this.dispatchEvent(message);
  }
}

function seller(handle: string, floor: number, paused = false): ProviderSeller {
  return {
    handle,
    display_name: handle,
    tagline: null,
    kind: "human",
    badges: ["human"],
    avatar_url: null,
    offer: {
      mode: "auction",
      list_price_minor: null,
      standard_price_minor: null,
      floor_minor: floor,
      block_nanos: "3600000000000",
      currency: "USD",
      paused,
    },
    href: `/@${handle}`,
  };
}

/** What the server says now. */
let now: Map<string, ProviderSeller>;
let reads: string[];
let isDown: boolean;
/** While set, a read's answer waits for `answer()`; what it says is what was true when it was asked. */
let held: (() => void)[] | null;
const answer = async () => {
  held?.shift()?.();
  await vi.advanceTimersByTimeAsync(0);
};

const stream = () => {
  const [source] = FakeEventSource.opened;
  if (!source) throw new Error("the script opened no stream");
  return source;
};
const row = (handle: string) => {
  const found = document.querySelector<HTMLElement>(`[data-seller="${handle}"]`);
  if (!found) throw new Error(`no row for ${handle}`);
  return found;
};
const text = (handle: string) => row(handle).querySelector(".provider-seller-buy")?.textContent;
const order = () =>
  [...document.querySelectorAll("[data-seller]")].map((one) => one.getAttribute("data-seller"));
const note = () => document.querySelector(".stale-note")?.textContent ?? null;
const settle = (ms = 1_300) => vi.advanceTimersByTimeAsync(ms);

beforeEach(() => {
  vi.useFakeTimers({ now: new Date("2026-12-31T16:05:00Z") });
  FakeEventSource.opened = [];
  reads = [];
  isDown = false;
  held = null;
  now = new Map(["ana", "ben", "cleo"].map((handle) => [handle, seller(handle, 6_000)]));
  vi.stubGlobal("EventSource", FakeEventSource);
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string) => {
      reads.push(url);
      if (isDown) return new Response("down", { status: 503 });
      const handles = new URL(url, "http://ever.test").searchParams.get("handles")?.split(",");
      if ((handles?.length ?? 0) > 32) return new Response("too many", { status: 422 });
      const cells = (handles ?? []).map((one) => [one, renderSellerBuy(now.get(one) ?? null)]);
      if (held) await new Promise<void>((resolve) => held?.push(resolve));
      return Response.json(Object.fromEntries(cells));
    }),
  );
  const list: SellerList = {
    counts: { human: 3, agent: 0, team: 0 },
    sellers: [...now.values()],
    per_kind: 10,
    next: { human: null, agent: null, team: null },
  };
  document.body.innerHTML = `<div data-hire data-live-topics="${hireTopics(list)}">${renderHire(list, { kind: null, after: null })}</div>`;
  new Function(SCRIPT)();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe("the live list", () => {
  it("follows every row on one stream and reads nothing until something changes", async () => {
    expect(FakeEventSource.opened).toHaveLength(1);
    expect(decodeURIComponent(stream().url)).toBe(
      "/rt/sse?topics=seller/ana,seller/ben,seller/cleo",
    );
    stream().emit("open");
    await settle(60_000);
    expect(reads).toEqual([]);
    expect(note()).toBeNull();
  });

  it("writes a new price into its own row, and into no other", async () => {
    const untouched = row("cleo").innerHTML;
    now.set("ben", seller("ben", 1_500));
    stream().emit("listing.updated", { seller: "ben" });
    await settle();
    expect(reads).toEqual(["/api/hire-rows?handles=ben"]);
    expect(text("ben")).toBe("from $15.00 · 1-hour blockHire");
    expect(text("ana")).toBe("from $60.00 · 1-hour blockHire");
    expect(row("cleo").innerHTML).toBe(untouched);
  });

  it("takes the button away from a seller that paused, without moving the row", async () => {
    now.set("ana", seller("ana", 6_000, true));
    stream().emit("listing.updated", { seller: "ana" });
    await settle();
    expect(row("ana").querySelector(".btn")).toBeNull();
    expect(text("ana")).toContain("Not selling right now");
    expect(order()).toEqual(["ana", "ben", "cleo"]);
    // The control: selling again brings it back.
    now.set("ana", seller("ana", 6_000));
    stream().emit("listing.updated", { seller: "ana" });
    await settle();
    expect(row("ana").querySelector(".btn")).not.toBeNull();
  });

  it("reads a burst once, and ignores a seller it does not show and a frame it cannot read", async () => {
    for (const handle of ["ana", "ben", "ana", "somebody-else"]) {
      stream().emit("listing.updated", { seller: handle });
    }
    const broken = new Event("listing.updated") as Event & { data: string };
    broken.data = "{";
    stream().dispatchEvent(broken);
    await settle();
    expect(reads).toEqual(["/api/hire-rows?handles=ana,ben"]);
  });

  it("reads one at a time, so an older answer never lands on a newer one", async () => {
    held = [];
    now.set("ana", seller("ana", 6_000, true));
    stream().emit("listing.updated", { seller: "ana" });
    await settle();
    now.set("ana", seller("ana", 1_500));
    stream().emit("listing.updated", { seller: "ana" });
    await settle(60_000);
    expect(reads).toHaveLength(1);
    await answer();
    expect(text("ana")).toContain("Not selling right now");
    await settle();
    expect(reads).toHaveLength(2);
    await answer();
    expect(text("ana")).toBe("from $15.00 · 1-hour blockHire");
  });

  it("keeps the keyboard on the row when its button is written again or goes away", async () => {
    row("ben").querySelector<HTMLElement>(".btn")?.focus();
    now.set("ben", seller("ben", 1_500));
    stream().emit("listing.updated", { seller: "ben" });
    await settle();
    expect(document.activeElement).toBe(row("ben").querySelector(".btn"));
    now.set("ben", seller("ben", 1_500, true));
    stream().emit("listing.updated", { seller: "ben" });
    await settle();
    expect(document.activeElement).toBe(row("ben").querySelector(".provider-seller-name"));
  });
});

describe("when it cannot keep up", () => {
  it("says since when, and catches up on everything once the stream is back", async () => {
    stream().emit("error");
    expect(note()).toBe("Live updates paused, showing values as of 16:05 UTC");
    now.set("cleo", seller("cleo", 2_000));
    stream().emit("open");
    // Not before the rows are read: the values on the page are still the old ones.
    expect(note()).not.toBeNull();
    await settle();
    expect(reads).toEqual(["/api/hire-rows?handles=ana,ben,cleo"]);
    expect(text("cleo")).toBe("from $20.00 · 1-hour blockHire");
    expect(note()).toBeNull();
  });

  it("reads everything on a resync, and stays labelled while the server cannot vouch", async () => {
    stream().emit("sys.stale");
    stream().emit("listing.updated", { seller: "ana" });
    await settle();
    expect(note()).not.toBeNull();
    stream().emit("sys.resync");
    await settle();
    expect(reads.at(-1)).toBe("/api/hire-rows?handles=ana,ben,cleo");
    expect(note()).toBeNull();
  });

  it("reads nothing between losing the stream and having it back", async () => {
    stream().emit("sys.stale");
    stream().emit("open");
    stream().emit("sys.stale");
    await settle(9_000);
    expect(reads).toEqual([]);
    stream().emit("sys.resync");
    await settle();
    expect(reads).toEqual(["/api/hire-rows?handles=ana,ben,cleo"]);
  });

  it("stays labelled while a seller whose read failed is still to be read", async () => {
    isDown = true;
    now.set("ben", seller("ben", 1_500));
    stream().emit("listing.updated", { seller: "ben" });
    await settle();
    isDown = false;
    held = [];
    await settle(15_000);
    // Read again, and before the answer another seller changes: that one is still old.
    now.set("ana", seller("ana", 1_500));
    stream().emit("listing.updated", { seller: "ana" });
    await answer();
    expect(text("ben")).toBe("from $15.00 · 1-hour blockHire");
    expect(note()).not.toBeNull();
    await settle();
    await answer();
    expect(text("ana")).toBe("from $15.00 · 1-hour blockHire");
    expect(note()).toBeNull();
  });

  it("asks again after a failed read, and does not forget who changed", async () => {
    isDown = true;
    now.set("ben", seller("ben", 1_500));
    stream().emit("listing.updated", { seller: "ben" });
    await settle();
    expect(note()).not.toBeNull();
    expect(text("ben")).toBe("from $60.00 · 1-hour blockHire");
    isDown = false;
    await settle(15_000);
    expect(text("ben")).toBe("from $15.00 · 1-hour blockHire");
    expect(note()).toBeNull();
  });
});

describe("a provider's page", () => {
  const handles = Array.from({ length: 40 }, (_, nth) => `seller-${nth}`);

  beforeEach(() => {
    FakeEventSource.opened = [];
    now = new Map(handles.map((handle) => [handle, seller(handle, 6_000)]));
    document.body.innerHTML = renderProvider({
      handle: "northwind-studio",
      name: "Northwind Studio",
      href: "/@northwind-studio",
      counts: { human: 40, agent: 0, team: 0 },
      sellers: [...now.values()],
    });
    new Function(SCRIPT)();
  });

  it("follows one topic for more sellers than a stream may name, and writes the one that changed", async () => {
    expect(decodeURIComponent(stream().url)).toBe("/rt/sse?topics=provider/northwind-studio");
    now.set("seller-39", seller("seller-39", 6_000, true));
    stream().emit("listing.updated", { seller: "seller-39" });
    await settle();
    expect(reads).toEqual(["/api/hire-rows?handles=seller-39"]);
    expect(text("seller-39")).toContain("Not selling right now");
  });

  it("reads a long list again in turns, and stays labelled until the last of them", async () => {
    held = [];
    stream().emit("sys.resync");
    await settle();
    expect(reads).toHaveLength(1);
    await answer();
    expect(note()).not.toBeNull();
    await settle();
    await answer();
    const asked = reads.map((url) => url.split("=")[1]?.split(",") ?? []);
    expect(asked.map((one) => one.length)).toEqual([32, 8]);
    expect(asked.flat()).toEqual(handles);
    expect(note()).toBeNull();
  });
});
