// SPDX-License-Identifier: Apache-2.0
/**
 * The shell-state contract (`theme.ts`) and the two scripts that implement it.
 *
 * The pre-paint script is a string this module builds, so its size and its syntax are things a
 * unit test can hold. `shell.js` is a plain file that cannot import the constants, so the test
 * reads its SOURCE and pins the key names and attribute names to the ones spelled here — the
 * same discipline `live.test.ts` uses to keep the patcher's money format equal to the server's.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import {
  ASK_KEY,
  DESKTOP_QUERY,
  FRAME_KEY,
  FRAME_WORDS,
  nextTheme,
  PRE_PAINT_BUDGET_BYTES,
  prePaintScript,
  resolveTheme,
  SI_LOG_KEY,
  SI_MAX_PX,
  SI_MIN_PX,
  SI_WIDTH_KEY,
  siWidthOf,
  THEME_KEY,
  themeChoice,
} from "./theme";

const read = (...file: string[]) =>
  // Relative to the package, where vitest runs (`pnpm test` in apps/web, turbo likewise): under
  // vite-node `import.meta.url` is not a file URL, so the path cannot be derived from it.
  readFileSync(join(process.cwd(), "src", ...file), "utf8");

describe("resolveTheme", () => {
  it("is dark by default, whatever the OS says (Feature 025: the Ever design's ground state)", () => {
    expect(resolveTheme(null, false)).toBe("dark");
    expect(resolveTheme(null, true)).toBe("dark");
    expect(resolveTheme(undefined, false)).toBe("dark");
  });

  it("lets a stored choice decide in both directions", () => {
    expect(resolveTheme("light", true)).toBe("light");
    expect(resolveTheme("dark", false)).toBe("dark");
  });

  it("follows the device only for a person who asked for that", () => {
    expect(resolveTheme("system", true)).toBe("dark");
    expect(resolveTheme("system", false)).toBe("light");
  });

  it("ignores anything that is not one of the choices", () => {
    expect(resolveTheme("blue", true)).toBe("dark");
    expect(resolveTheme("", false)).toBe("dark");
    expect(resolveTheme("LIGHT", false)).toBe("dark");
  });
});

describe("nextTheme", () => {
  it("flips between exactly two states", () => {
    expect(nextTheme("light")).toBe("dark");
    expect(nextTheme("dark")).toBe("light");
  });
});

describe("themeChoice", () => {
  it("is what is stored, and dark for nothing or for nonsense", () => {
    expect(["light", "dark", "system", null, "blue"].map(themeChoice)).toEqual([
      "light",
      "dark",
      "system",
      "dark",
      "dark",
    ]);
  });
});

describe("siWidthOf", () => {
  it("accepts a stored pixel width inside the range", () => {
    expect(siWidthOf("400")).toBe(400);
    expect(siWidthOf(String(SI_MIN_PX))).toBe(SI_MIN_PX);
    expect(siWidthOf(String(SI_MAX_PX))).toBe(SI_MAX_PX);
    expect(siWidthOf("400.6")).toBe(401);
  });

  it("falls back to the default, null, rather than clamping bad values", () => {
    expect(siWidthOf(null)).toBeNull();
    expect(siWidthOf("wide")).toBeNull();
    expect(siWidthOf(String(SI_MIN_PX - 1))).toBeNull();
    expect(siWidthOf(String(SI_MAX_PX + 1))).toBeNull();
    expect(siWidthOf("Infinity")).toBeNull();
  });
});

describe("the pre-paint script", () => {
  const script = prePaintScript();

  it("stays under its budget — it is on the critical path of every page", () => {
    expect(Buffer.byteLength(script, "utf8")).toBeLessThanOrEqual(PRE_PAINT_BUDGET_BYTES);
  });

  it("parses as JavaScript", () => {
    // `new Function` throws on a syntax error and does not run the body.
    expect(() => new Function(script)).not.toThrow();
  });

  it("sets data-js before touching storage, so a blocked origin still gets its controls", () => {
    expect(script.indexOf("data-js")).toBeGreaterThan(-1);
    expect(script.indexOf("data-js")).toBeLessThan(script.indexOf("localStorage"));
    expect(script.indexOf("try{")).toBeGreaterThan(script.indexOf("data-js"));
  });

  it("reads the keys this module spells, guarded by the desktop query", () => {
    for (const key of [THEME_KEY, FRAME_KEY, SI_WIDTH_KEY, DESKTOP_QUERY]) {
      expect(script).toContain(key);
    }
    expect(script).toContain(`w>=${SI_MIN_PX}&&w<=${SI_MAX_PX}`);
  });

  /** Runs the script against a tiny DOM double: what it wrote on `<html>`, and nothing more. */
  const run = (stored: Record<string, string>, matches: (query: string) => boolean) => {
    const attrs: Record<string, string> = {};
    const props: Record<string, string> = {};
    const fn = new Function("document", "localStorage", "matchMedia", script) as (
      d: unknown,
      s: unknown,
      m: unknown,
    ) => void;
    fn(
      {
        documentElement: {
          setAttribute: (k: string, v: string) => {
            attrs[k] = v;
          },
          style: {
            setProperty: (k: string, v: string) => {
              props[k] = v;
            },
          },
        },
      },
      { getItem: (k: string) => stored[k] ?? null },
      (query: string) => ({ matches: matches(query) }),
    );
    return { attrs, props };
  };
  const DESK = (query: string) => query === DESKTOP_QUERY;

  it("restores the frame before paint, and only on a desktop", () => {
    // Collapsing the sidebar frees 11rem. Applied after hydration it would shove the page sideways
    // on every load for the person who chose it: the layout shift this script exists to prevent.
    // Below 64em the sidebar is a drawer and Ever SI a sheet, and neither has a stored state.
    const stored = { [FRAME_KEY]: "side-closed launcher-rail", [SI_WIDTH_KEY]: "400" };
    expect(run(stored, DESK)).toEqual({
      attrs: { "data-js": "", "data-frame": "side-closed launcher-rail" },
      props: { "--si-w": "400px" },
    });
    // The control: the same storage on a phone restores nothing.
    expect(run(stored, () => false)).toEqual({ attrs: { "data-js": "" }, props: {} });
  });

  it("puts light over the server's dark for whoever chose it, and says nothing otherwise", () => {
    const theme = (stored: Record<string, string>, light = false) =>
      run(stored, (query) => light && query.includes("light")).attrs["data-theme"];
    expect(theme({ [THEME_KEY]: "light" })).toBe("light");
    expect(theme({ [THEME_KEY]: "system" }, true)).toBe("light");
    expect(theme({ [THEME_KEY]: "system" })).toBeUndefined();
    expect(theme({ [THEME_KEY]: "dark" }, true)).toBeUndefined();
    expect(theme({}, true)).toBeUndefined();
    expect(theme({ [THEME_KEY]: "blue" }, true)).toBeUndefined();
  });

  it("ignores a width nobody could have set", () => {
    for (const width of ["9999", "10", "wide"]) {
      expect(run({ [SI_WIDTH_KEY]: width }, DESK).props, width).toEqual({});
    }
  });
});

describe("the scripts honour the same contract", () => {
  it("spell the storage keys exactly as theme.ts does", () => {
    expect(read("live", "shell.js")).toContain(`"${THEME_KEY}"`);
    for (const key of [FRAME_KEY, SI_WIDTH_KEY, SI_LOG_KEY, ASK_KEY]) {
      expect(read("live", "app-shell.js"), key).toContain(`"${key}"`);
    }
    expect(read("live", "ask.js")).toContain(`"${ASK_KEY}"`);
    expect(read("live", "switcher.js")).toContain(`"${FRAME_KEY}"`);
  });

  it("keep the widths Ever SI can be dragged to", () => {
    const app = read("live", "app-shell.js");
    expect(app).toContain(String(SI_MIN_PX));
    expect(app).toContain(String(SI_MAX_PX));
  });

  it("the stylesheet knows every word the frame may hold", () => {
    const css = read("shell", "app-shell.css");
    for (const word of FRAME_WORDS) expect(css, word).toContain(`[data-frame~="${word}"]`);
  });
});

/**
 * The stylesheet and the shell markup are what a visitor actually gets, so these read the REAL
 * files rather than a paraphrase: the ground state is written on `:root`, the only way to light
 * is the pin, no media query gates the palette, and the header toggle is an icon with an
 * accessible name rather than a pair of swapped words.
 */
describe("app.css and the shell commit to the ground state", () => {
  const css = read("app.css");
  const header = read("shell", "site-header.tsx");

  it("writes dark on the document itself, which the package's own sheets select on", () => {
    expect(read("entry-server.tsx")).toContain('<html lang="en" data-theme="dark">');
  });

  it("writes color-scheme: dark on :root and light only under the pin", () => {
    const root = css.match(/:root \{[^}]*\}/);
    expect(root, ":root block").not.toBeNull();
    expect(root?.[0]).toMatch(/color-scheme:\s*dark/);
    expect(css).toMatch(/:root\[data-theme="light"\] \{[^}]*color-scheme:\s*light/);
  });

  it("never lets the OS pick the palette", () => {
    // A prefers-color-scheme block that mentions color-scheme or the ground token would be the
    // pre-025 contract creeping back in.
    for (const block of css.match(/@media \(prefers-color-scheme[^{]*\{[\s\S]*?\n\}/g) ?? []) {
      expect(block).not.toMatch(/color-scheme|--bg:/);
    }
  });

  it("renders the header toggle as an icon with an accessible name", () => {
    expect(header).toMatch(
      /data-theme-toggle[\s\S]{0,200}aria-label=\{[^}]*"Switch between dark and light"/,
    );
  });
});
