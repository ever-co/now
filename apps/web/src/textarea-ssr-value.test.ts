// SPDX-License-Identifier: Apache-2.0
/**
 * No `<textarea>` may carry its stored value in a `value` prop.
 *
 * ## The defect this exists to keep out
 *
 * A Bio field written the way every other field on the dashboard's profile form is written — a
 * `value` prop reading the stored profile — is correct on the client: Solid assigns the DOM
 * property. On the SERVER it is not. `babel-plugin-jsx-dom-expressions` compiles a `value` prop
 * to `ssrAttribute("value", …)`, and **HTML has no `value` attribute on `textarea`** — the value
 * lives in the element's children. The browser ignores the attribute and paints an empty box.
 *
 * That alone would be a display bug. What makes it a data-loss bug is the form around it: this
 * editor submits every field it renders, and `saveProfile` sends `bio: form.get("bio") ?? ""`,
 * where empty means CLEAR. So a seller who opens the dashboard and changes only their display
 * name submits an empty bio they have never been shown, and the save — atomic, 200, correct by
 * its own lights — deletes the paragraph under their name: save a bio, reload, the box is blank;
 * then change the name alone, save, and `p_profiles.profile.bio` is NULL.
 *
 * Nothing fails. No test goes red, no error is logged, and the API does exactly what it is
 * asked. That is why the guard is static: there is no runtime moment at which this is wrong.
 *
 * ## Why every `<textarea>`, not just that one
 *
 * An `<input>` with a `value` prop is fine — there `value` IS a real attribute — so the class of
 * bug is exactly "textarea, with a value prop", and it is invisible on review because it looks
 * identical to the twelve inputs above it. Any future textarea holding stored text will be
 * written the same way by the same reasoning. The correct form puts the value in the children,
 * which SSRs inside the element and, because a browser only re-reads children into the raw value
 * while the control is not dirty, will not overwrite what a seller is part-way through typing
 * when a resource later refreshes.
 */
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const SOURCE_ROOT = import.meta.dirname;
const DASHBOARD = join("routes", "dashboard", "index.tsx");

/** Every `.tsx` under `src/`, which is every file that can contain a JSX `<textarea>`. */
function tsxFiles(directory: string): string[] {
  const found: string[] = [];
  for (const entry of readdirSync(directory, { withFileTypes: true })) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) {
      found.push(...tsxFiles(path));
    } else if (entry.name.endsWith(".tsx")) {
      found.push(path);
    }
  }
  return found;
}

const BLOCK_COMMENT = /\/\*[\s\S]*?\*\//g;
const OWN_LINE_COMMENT = /^[ \t]*\/\/.*$/gm;

/**
 * Comments out, code in.
 *
 * Load-bearing: the comment beside the Bio field in `routes/dashboard/index.tsx` QUOTES the
 * forbidden shape in order to explain it. A scanner that read comments would report the
 * explanation of the defect as the defect — and the natural response to that is to delete the
 * explanation, which is the worst outcome available.
 *
 * Block form (which is what a JSX comment and a doc comment both are), plus a line comment ONLY
 * where the slashes open a line. Anchoring the line case is deliberate: an unanchored match eats
 * the tail of every string holding a URL, and a stripper that eats too much makes a
 * gate-on-absence green for the wrong reason. Both directions are controlled below.
 */
function withoutComments(source: string): string {
  return source.replace(BLOCK_COMMENT, " ").replace(OWN_LINE_COMMENT, " ");
}

/**
 * Opening `<textarea` tags whose attribute list carries a `value` prop.
 *
 * Deliberately not anchored to one formatting — the real field is spread over eight lines by the
 * formatter — so it takes the whole opening tag up to its first `>` and asks whether a `value=`
 * appeared in it. A `placeholder=` and a `data-value` must NOT count, which the controls prove.
 */
function textareasWithValueProp(source: string): string[] {
  const code = withoutComments(source);
  const hits: string[] = [];
  let from = 0;
  for (;;) {
    const start = code.indexOf("<textarea", from);
    if (start === -1) break;
    const end = code.indexOf(">", start);
    const tag = code.slice(start, end === -1 ? code.length : end);
    if (/[\s{]value\s*=/.test(tag)) hits.push(tag.replace(/\s+/g, " ").trim());
    from = end === -1 ? code.length : end + 1;
  }
  return hits;
}

describe("a textarea's stored value is its child, never a value prop", () => {
  it("finds none anywhere under src/", () => {
    const offenders: string[] = [];
    for (const file of tsxFiles(SOURCE_ROOT)) {
      for (const tag of textareasWithValueProp(readFileSync(file, "utf8"))) {
        offenders.push(`${file}: ${tag}`);
      }
    }
    expect(
      offenders,
      "a textarea with a value prop server-renders an attribute HTML does not have, so the box " +
        "comes back empty and the next save clears the field — put the value in the children",
    ).toEqual([]);
  });

  /**
   * THE CONTROLS. A gate on absence is worth nothing until its detector is shown to detect: the
   * test above would be green on an empty repository, a broken walker, or a matcher that never
   * matches. Both directions are asserted here against literal fixtures.
   */
  it("detects the shape it forbids, and is not fooled by the ones it allows", () => {
    expect(textareasWithValueProp('<textarea id="a" value={x} />')).toHaveLength(1);
    expect(textareasWithValueProp('<textarea\n  id="a"\n  rows="3"\n  value={x}\n/>')).toHaveLength(
      1,
    );
    expect(textareasWithValueProp('<textarea id="a">{x}</textarea>')).toEqual([]);
    expect(textareasWithValueProp('<input id="a" value={x} />')).toEqual([]);
    expect(textareasWithValueProp('<textarea id="a" placeholder={p} />')).toEqual([]);
    expect(textareasWithValueProp('<textarea id="a" data-value="x" />')).toEqual([]);
  });

  it("strips comments without eating the code beside them", () => {
    // The exact reason the stripper exists: a quoted example inside a comment is not a violation.
    expect(textareasWithValueProp("{/* never write <textarea value={x} /> */}")).toEqual([]);
    // …and the stripper must not swallow a real one that follows a comment on the same file.
    expect(textareasWithValueProp('/* explanation */\n<textarea id="a" value={x} />')).toHaveLength(
      1,
    );
    // A URL keeps its slashes: an unanchored line-comment match would truncate this string and
    // could silently drop the code after it.
    expect(withoutComments('const u = "https://now.ever.co/out";')).toContain(
      "https://now.ever.co/out",
    );
  });

  /**
   * The walker reaches the file that holds the Bio field. Without this, a `tsxFiles` that
   * silently returned nothing — a wrong root, a rename, a swallowed error — would keep the first
   * test green forever while checking nothing at all.
   */
  it("walks as far as the dashboard, which is where this happened", () => {
    const files = tsxFiles(SOURCE_ROOT);
    expect(files.length).toBeGreaterThan(20);
    const dashboard = files.find((file) => file.endsWith(DASHBOARD));
    expect(dashboard, "the dashboard route must be in scope").toBeDefined();
    // And the bio field really is still a textarea there, so the first test is scanning the
    // element this is about rather than passing because the element vanished.
    const source = readFileSync(dashboard ?? "", "utf8");
    expect(source).toContain('id="profile-bio"');
    expect(source).toContain("<textarea");
  });
});
