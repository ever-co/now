// SPDX-License-Identifier: Apache-2.0
/**
 * The header search's two scripts (`src/live/search-boot.js` and `src/live/search.js`), driven
 * through a real DOM the way `live.test.ts` drives the patcher: the real source evaluated over the
 * header's real markup, and only the TRANSPORT substituted — `fetch`, answering in the shape
 * `GET /v1/search` returns, and the palette's one way out to another page (`__everNowSearch.go`).
 *
 * What is held here:
 *  - the palette is NOT on the page-load path: evaluating the boot asks for nothing, and the first
 *    focus asks for `search.js` exactly once (the front page's Lighthouse gate depends on it);
 *  - the combobox contract (role, aria-expanded, aria-controls, aria-activedescendant) and the
 *    keys (↑ ↓ Enter Esc, "/" and Ctrl+K);
 *  - the commands, including the market switch keeping a board's span and order;
 *  - the suggestions read `/v1/search` defensively, render a seller's name as TEXT, and never let a
 *    stale answer paint over a newer query.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const BOOT = readFileSync(join(import.meta.dirname, "live", "search-boot.js"), "utf8");
const PALETTE = readFileSync(join(import.meta.dirname, "live", "search.js"), "utf8");

/** An opener in the frame, and the field over the page (`~/shell/search-box`), as the scripts read them. */
const HEADER = `
  <header class="site-head">
    <a class="nav-icon" href="/search" aria-label="Search" data-search-open></a>
    <a class="pill pill-line session-in" href="/login?next=%2Fpricing">Sign in</a>
  </header>
  <main><textarea id="elsewhere"></textarea></main>
  <search class="site-search" id="site-search" aria-label="Search Ever Now">
    <form class="site-search-form" action="/search" method="get">
      <label class="sr-only" for="site-q">Search sellers and tags, or type / for commands</label>
      <input id="site-q" class="site-q" name="q" type="search" autocomplete="off" />
      <button type="button" class="site-search-close" data-search-close aria-label="Close search"></button>
    </form>
  </search>`;

function opener(): HTMLAnchorElement {
  return document.querySelector("[data-search-open]") as HTMLAnchorElement;
}

type Api = { go: (href: string) => void };

function input(): HTMLInputElement {
  return document.getElementById("site-q") as HTMLInputElement;
}

function options(): HTMLElement[] {
  return [...document.querySelectorAll<HTMLElement>("#site-q-list [role=option]")];
}

function texts(): string[] {
  return options().map((li) => li.querySelector(".sp-text")?.textContent ?? "");
}

function key(target: EventTarget, name: string, init: KeyboardEventInit = {}): KeyboardEvent {
  const event = new KeyboardEvent("keydown", {
    key: name,
    bubbles: true,
    cancelable: true,
    ...init,
  });
  target.dispatchEvent(event);
  return event;
}

function type(value: string): void {
  input().value = value;
  input().dispatchEvent(new Event("input", { bubbles: true }));
}

/** Evaluates the palette over the current document and hands back its one exit, watched. */
function palette(): { go: ReturnType<typeof vi.fn> } {
  new Function(PALETTE)();
  const api = (window as unknown as { __everNowSearch?: Api }).__everNowSearch;
  if (!api) throw new Error("the palette bound to nothing on this page");
  const go = vi.fn();
  api.go = go;
  return { go };
}

beforeEach(() => {
  document.body.innerHTML = HEADER;
  document.documentElement.removeAttribute("data-search");
  for (const style of document.head.querySelectorAll("style")) style.remove();
  delete (window as unknown as { __everNowSearch?: Api }).__everNowSearch;
  history.replaceState(null, "", "/pricing");
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("the boot (every page)", () => {
  it("asks for nothing on page load, and for the palette once, on the first sign of interest", () => {
    const append = vi.spyOn(document.head, "append").mockImplementation(() => {});
    new Function(BOOT)();
    // THE PERFORMANCE PROPERTY: evaluating the boot (which is all a page load does) fetches nothing.
    expect(append).not.toHaveBeenCalled();

    opener().dispatchEvent(new Event("pointerover", { bubbles: true }));
    expect(append).toHaveBeenCalledTimes(1);
    // Reaching for it is not pressing it: the field stays away.
    expect(document.documentElement.hasAttribute("data-search")).toBe(false);
    opener().click();
    expect(append).toHaveBeenCalledTimes(1);
    const script = append.mock.calls[0]?.[0] as HTMLScriptElement;
    expect(script.tagName).toBe("SCRIPT");
    expect(script.getAttribute("src")).toBe("/search.js");
  });

  it("opens the field over the page from any opener, and leaves a new-tab press to the link", () => {
    vi.spyOn(document.head, "append").mockImplementation(() => {});
    new Function(BOOT)();
    const press = (init: MouseEventInit) => {
      const event = new MouseEvent("click", { bubbles: true, cancelable: true, ...init });
      opener().dispatchEvent(event);
      return event;
    };
    // jsdom has no tabs; what is held is that the script kept out of the way.
    opener().addEventListener("click", (event) => event.ctrlKey && event.preventDefault());
    press({ ctrlKey: true });
    expect(document.documentElement.hasAttribute("data-search")).toBe(false);

    expect(press({}).defaultPrevented).toBe(true);
    expect(document.documentElement.getAttribute("data-search")).toBe("open");
    expect(document.activeElement).toBe(input());
  });

  it('focuses the field on "/" and on Ctrl+K, but not while somebody types elsewhere', () => {
    vi.spyOn(document.head, "append").mockImplementation(() => {});
    new Function(BOOT)();
    const elsewhere = document.getElementById("elsewhere") as HTMLTextAreaElement;

    elsewhere.focus();
    const typed = key(elsewhere, "/");
    // The control: a slash typed into a textarea is a slash, not a shortcut.
    expect(typed.defaultPrevented).toBe(false);
    expect(document.activeElement).toBe(elsewhere);

    // Ctrl+K works from anywhere, a text field included.
    expect(key(elsewhere, "k", { ctrlKey: true }).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(input());

    input().blur();
    expect(key(document.body, "/").defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(input());
  });

  it("the close button and Escape shut it and hand the focus back to the opener", () => {
    vi.spyOn(document.head, "append").mockImplementation(() => {});
    new Function(BOOT)();
    for (const shut of [
      () => (document.querySelector("[data-search-close]") as HTMLButtonElement).click(),
      () => key(input(), "Escape"),
    ]) {
      opener().focus();
      opener().click();
      expect(document.documentElement.getAttribute("data-search")).toBe("open");
      shut();
      expect(document.documentElement.hasAttribute("data-search")).toBe(false);
      expect(document.activeElement).toBe(opener());
    }
  });
});

describe("the palette (loaded on first use)", () => {
  it("upgrades the field to a combobox that controls a hidden listbox", () => {
    palette();
    const field = input();
    expect(field.getAttribute("role")).toBe("combobox");
    expect(field.getAttribute("aria-autocomplete")).toBe("list");
    expect(field.getAttribute("aria-expanded")).toBe("false");
    const list = document.getElementById(field.getAttribute("aria-controls") ?? "");
    expect(list?.getAttribute("role")).toBe("listbox");
    expect(list?.hidden).toBe(true);
    // Its popup rules came with it, not with the page.
    expect(document.head.querySelector("style")?.textContent).toContain(".sp{");
  });

  it("lists the commands on an empty field, so they can be found", () => {
    palette();
    input().focus();
    expect(input().getAttribute("aria-expanded")).toBe("true");
    expect(texts()).toEqual([
      "/hire",
      "/today",
      "/all-time",
      "/daily",
      "/tags",
      "/humans",
      "/agents",
      // The third board's switch (spec 032), beside the other two.
      "/teams",
      "/pricing",
      "/sell",
      "/stats",
      "/docs",
      "/dashboard",
      "/sign-in",
    ]);
    // Every one says what it does, in words that follow the site's copy rules.
    for (const li of options()) {
      const said = li.querySelector(".sp-sub")?.textContent ?? "";
      expect(said, li.id).not.toBe("");
      expect(said, li.id).not.toContain("—");
    }
  });

  it("filters commands as they are typed, and Enter runs the first with nothing highlighted", () => {
    const { go } = palette();
    input().focus();
    type("/pri");
    expect(texts()).toEqual(["/pricing"]);
    const enter = key(input(), "Enter");
    // A command line is never submitted to the results page as a query.
    expect(enter.defaultPrevented).toBe(true);
    expect(go).toHaveBeenCalledWith("/pricing");

    // Nothing matches: no list, an announcement, and Enter still sends nothing to /search.
    type("/zzz");
    expect(options()).toHaveLength(0);
    expect(input().getAttribute("aria-expanded")).toBe("false");
    expect(document.querySelector("[role=status]")?.textContent).toBe("No matching command");
    expect(key(input(), "Enter").defaultPrevented).toBe(true);
    expect(go).toHaveBeenCalledTimes(1);
  });

  it("moves with the arrow keys through aria-activedescendant, wraps, and closes on Escape", () => {
    const { go } = palette();
    input().focus();
    type("/s");
    // Prefix matches first: /sell, /stats, /sign-in — then the ones that only contain an "s".
    expect(texts().slice(0, 3)).toEqual(["/sell", "/stats", "/sign-in"]);

    key(input(), "ArrowDown");
    expect(input().getAttribute("aria-activedescendant")).toBe(options()[0]?.id);
    expect(options()[0]?.getAttribute("aria-selected")).toBe("true");
    key(input(), "ArrowDown");
    expect(input().getAttribute("aria-activedescendant")).toBe(options()[1]?.id);
    expect(options()[0]?.getAttribute("aria-selected")).toBe("false");
    key(input(), "ArrowUp");
    key(input(), "ArrowUp");
    // Up from the first wraps to the last.
    expect(input().getAttribute("aria-activedescendant")).toBe(options().at(-1)?.id);

    key(input(), "ArrowDown");
    key(input(), "Enter");
    expect(go).toHaveBeenCalledWith("/sell");

    input().focus();
    type("/s");
    key(input(), "Escape");
    expect(options()).toHaveLength(0);
    expect(input().getAttribute("aria-expanded")).toBe("false");
    expect(input().hasAttribute("aria-activedescendant")).toBe(false);
  });

  it("the sign-in command carries the header's own return address", () => {
    const { go } = palette();
    input().focus();
    type("/sign");
    expect(texts()).toEqual(["/sign-in"]);
    options()[0]?.click();
    expect(go).toHaveBeenCalledWith("/login?next=%2Fpricing");
  });

  it("switches the market of the board being read, keeping its order and dropping its pages", () => {
    history.replaceState(null, "", "/tag/rust?sort=sold&hp=3&ap=2");
    const { go } = palette();
    input().focus();
    type("/agents");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/tag/rust?sort=sold&market=agents");

    // Back to humans from an agent board: the market goes, the order stays.
    history.replaceState(null, "", "/tag/rust?sort=sold&market=agents");
    type("/humans");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/tag/rust?sort=sold");

    // Today and all-time keep the market a reader is on.
    type("/all-time");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/?scope=all&market=agents");

    // Off a board, the market switch opens today's.
    history.replaceState(null, "", "/pricing");
    type("/agents");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/today?market=agents");

    // From the home page to the default market is the board itself, not the page being read.
    history.replaceState(null, "", "/?market=agents");
    type("/humans");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/today");
  });

  it("switches to the Teams board the same way, and keeps it across a span change", () => {
    // Every board's page cursor is dropped, the Teams board's `tp` with the other two.
    history.replaceState(null, "", "/tag/rust?sort=sold&hp=3&tp=2");
    const { go } = palette();
    input().focus();
    type("/teams");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/tag/rust?sort=sold&market=teams");

    // Either spelling of the Teams board is kept by Today and All-time, as the plural.
    history.replaceState(null, "", "/tag/rust?market=team");
    type("/all-time");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/?scope=all&market=teams");
    // Control: a market the boards do not read is not carried along.
    history.replaceState(null, "", "/tag/rust?market=robots");
    type("/today");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/today");
  });
});

describe("the palette's suggestions (GET /v1/search)", () => {
  /** A `fetch` that answers each call with the next payload, and records what was asked. */
  function api(...answers: (unknown | Error)[]) {
    const calls: string[] = [];
    const fetch = vi.fn(async (url: string) => {
      calls.push(url);
      const next = answers.shift();
      if (next instanceof Error) throw next;
      return { ok: next !== undefined, json: async () => next };
    });
    vi.stubGlobal("fetch", fetch);
    return calls;
  }

  it("asks the API through this origin, debounced, and renders sellers, tags and the full search", async () => {
    vi.useFakeTimers();
    const answer = {
      query: "mar",
      sellers: [
        {
          handle: "maria",
          display_name: "Maria Lopez",
          kind: "human",
          tags: ["rust", "tax", "go"],
        },
        { handle: "marvin-bot", display_name: null, kind: "agent", tags: [{ tag: "ops" }] },
      ],
      tags: [{ tag: "marketing", claims_today: 3 }, { tag: "marble" }],
    };
    const calls = api(answer, answer);
    const { go } = palette();
    input().focus();
    type("m");
    type("ma");
    type("mar");
    // Every keystroke answers at once with the full-search row; the API is asked once, after the
    // typing stops.
    expect(texts()).toEqual(["Search for “mar”"]);
    expect(calls).toEqual([]);

    await vi.advanceTimersByTimeAsync(200);
    expect(calls).toEqual(["/v1/search?q=mar&limit=6"]);
    expect(texts()).toEqual([
      "Maria Lopez",
      "@marvin-bot",
      "marketing",
      "marble",
      "Search for “mar”",
    ]);

    const [maria, marvin, marketing, marble] = options();
    // The handle and the first two tags they rank on, beside the name.
    expect(maria?.querySelector(".sp-sub")?.textContent).toBe("@maria · rust · tax");
    expect(maria?.querySelector(".badge")).toBeNull();
    // The agent disclosure travels onto the suggestion.
    expect(marvin?.querySelector(".badge")?.textContent).toBe("agent");
    expect(marvin?.querySelector(".sp-sub")?.textContent).toBe("ops");
    expect(marketing?.querySelector(".sp-sub")?.textContent).toBe("3 ranks claimed today");
    expect(marble?.querySelector(".sp-sub")).toBeNull();
    expect(document.querySelector("[role=status]")?.textContent).toBe("5 suggestions");

    key(input(), "ArrowDown");
    key(input(), "Enter");
    expect(go).toHaveBeenLastCalledWith("/@maria");
    expect(options()).toHaveLength(0);

    type("mar");
    await vi.advanceTimersByTimeAsync(200);
    expect(calls).toHaveLength(2);
    options()[2]?.click();
    expect(go).toHaveBeenLastCalledWith("/tag/marketing");
  });

  it("with nothing highlighted, Enter is the form's own submit to /search", async () => {
    vi.useFakeTimers();
    api({ sellers: [], tags: [] });
    const { go } = palette();
    input().focus();
    type("rust");
    await vi.advanceTimersByTimeAsync(200);
    const enter = key(input(), "Enter");
    expect(enter.defaultPrevented).toBe(false);
    expect(go).not.toHaveBeenCalled();
    // The one row left is the same destination, for a pointer.
    expect(texts()).toEqual(["Search for “rust”"]);
    options()[0]?.click();
    expect(go).toHaveBeenCalledWith("/search?q=rust");
  });

  it("renders what a seller typed as text, never as markup", async () => {
    vi.useFakeTimers();
    api({ sellers: [{ handle: "evil", display_name: '<img src=x onerror="alert(1)">' }] });
    palette();
    input().focus();
    type("evil");
    await vi.advanceTimersByTimeAsync(200);
    expect(document.querySelector("#site-q-list img")).toBeNull();
    expect(texts()[0]).toBe('<img src=x onerror="alert(1)">');
  });

  it("discloses a team as the search page and the boards do, and a person not at all", async () => {
    vi.useFakeTimers();
    api({
      sellers: [
        { handle: "stack-smiths", display_name: null, kind: "team" },
        { handle: "maya", display_name: null, kind: "human" },
      ],
    });
    palette();
    input().focus();
    type("j");
    await vi.advanceTimersByTimeAsync(200);
    const [team, person] = options();
    expect(team?.querySelector(".badge")?.textContent).toBe("team");
    // Control: an unmarked suggestion is a person's.
    expect(person?.querySelector(".badge")).toBeNull();
  });

  it("degrades to the full search when the API is down, refuses, or answers without fields", async () => {
    vi.useFakeTimers();
    api(new Error("offline"), undefined, { sellers: [{ display_name: "no handle" }], tags: [{}] });
    palette();
    input().focus();
    for (const query of ["one", "two", "three"]) {
      type(query);
      await vi.advanceTimersByTimeAsync(200);
      expect(texts(), query).toEqual([`Search for “${query}”`]);
    }
  });

  it("never lets a slow answer paint over a newer query", async () => {
    vi.useFakeTimers();
    let release: (value: unknown) => void = () => {};
    const slow = new Promise((resolve) => {
      release = resolve;
    });
    const fetch = vi
      .fn()
      .mockImplementationOnce(async () => ({ ok: true, json: () => slow }))
      .mockImplementationOnce(async () => ({
        ok: true,
        json: async () => ({ sellers: [], tags: [{ tag: "newer" }] }),
      }));
    vi.stubGlobal("fetch", fetch);
    palette();
    input().focus();
    type("old");
    await vi.advanceTimersByTimeAsync(200);
    type("newer");
    await vi.advanceTimersByTimeAsync(200);
    expect(texts()).toEqual(["newer", "Search for “newer”"]);
    release({ sellers: [{ handle: "stale" }], tags: [] });
    await vi.advanceTimersByTimeAsync(0);
    expect(texts()).toEqual(["newer", "Search for “newer”"]);
  });
});
