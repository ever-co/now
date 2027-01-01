// SPDX-License-Identifier: Apache-2.0
/**
 * The vocabulary gate (Feature 025). `docs/product/vocabulary.md` bans a short
 * list of words everywhere, and bans "auction" in the rank lane's merchant-facing copy outright —
 * a compliance requirement (C1, penny-auction pattern-match risk), not a style choice. The pages
 * this feature adds are the most merchant-facing copy the site has, so the words are asserted on
 * the page sources themselves: the text a visitor reads is JSX, not a constants module, and a gate
 * on the constants would pass while the JSX said "gig".
 *
 * Comments are stripped first: the rule is quoted in the sources' doc comments, and a gate that
 * trips on its own citation would be removed the first time it annoyed someone.
 */

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

import { describe, expect, it } from "vitest";

import { attentionItems } from "../dashboard/attention";
import { onboardingSteps } from "../dashboard/summary";
import { type Profile, profileBlocks } from "../profile/view";

const ROUTES = path.resolve(__dirname, "../routes");

/** Banned everywhere (docs/product/vocabulary.md, "Banned everywhere"). */
const BANNED_EVERYWHERE = [
  /\bgigs?\b/i,
  /\bhustle\b/i,
  /monetize yourself/i,
  /human capital/i,
  /\binventory\b/i,
  /auction (off|them|him|her|people|a person|humans?)\b/i,
];

/**
 * The rank lane never says "auction" — nor the two rank-lane words the table forbids, nor the
 * verb that describes losing one.
 *
 * `outbid` is on the list because an attention strip telling a seller "Outbid on rust" with a
 * "Raise" button is the auction framing C1 forbids, arriving by a different word. It is
 * deliberately `\boutbid` and not `\bbid`: the rank lane is allowed — is in fact required — to say
 * what a claim is NOT ("a claim is a placement … never a bid"), and a blanket ban would delete the
 * sentence that draws the very line this gate is enforcing.
 */
const BANNED_IN_RANK_LANE = [/\bauction/i, /\bboost/i, /\bsponsor/i, /\boutbid/i];

/** Source text without its comments — the rule is cited in them. */
function copyOf(file: string): string {
  return readFileSync(path.join(ROUTES, file), "utf8")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/^\s*\/\/.*$/gm, "");
}

// `sell/tags.tsx` joined the rank lane when it stopped being thirteen lines of re-render and
// started carrying the ranking explainer itself: it is now merchant-facing copy about how a rank
// claim works, which is exactly the copy C1 forbids calling an auction.
const RANK_LANE = ["sell/index.tsx", "sell/tags.tsx", "pricing.tsx", "start.tsx", "tags.tsx"];
const ALL_PAGES = [...RANK_LANE, "manifesto.tsx"];

describe("the merchant-facing pages", () => {
  it.each(ALL_PAGES)("%s uses none of the words banned everywhere", (file) => {
    const copy = copyOf(file);
    for (const banned of BANNED_EVERYWHERE) {
      expect(copy, `${file}: ${banned}`).not.toMatch(banned);
    }
  });

  it.each(RANK_LANE)("%s never calls a rank claim an auction, a boost or a sponsorship", (file) => {
    const copy = copyOf(file);
    for (const banned of BANNED_IN_RANK_LANE) {
      expect(copy, `${file}: ${banned}`).not.toMatch(banned);
    }
  });

  it("would catch the word it exists for (a known-bad control)", () => {
    expect("Claim your rank at auction").toMatch(/\bauction/i);
    expect(BANNED_IN_RANK_LANE.some((banned) => banned.test("Claim your rank at auction"))).toBe(
      true,
    );
    expect(BANNED_EVERYWHERE.some((banned) => banned.test("post a gig"))).toBe(true);
    expect(BANNED_IN_RANK_LANE.some((banned) => banned.test("Outbid on rust"))).toBe(true);
    // The comment stripper does not eat a string that merely contains a slash.
    expect(copyOf("pricing.tsx")).toContain("Pricing");
  });
});

/**
 * The rank lane is not only `routes/`.
 *
 * The gate above reads six page sources, on the reasonable-sounding ground that "the text a
 * visitor reads is JSX". It is not all of it: the dashboard's attention strip composes its
 * sentences in `dashboard/attention.ts` and its onboarding checklist composes them in
 * `dashboard/summary.ts`, and both are merchant-facing copy about paying for rank — the exact
 * audience C1 names. The strip said "Outbid on rust" with a "Raise" button for as long as it had
 * existed, past a gate that could not see it.
 *
 * These are checked as OUTPUT, not source, and the difference matters twice. `attention.ts` keeps
 * `outbid-` as a per-cause render key, which a reader never sees and a source scan would trip on;
 * `summary.ts` legitimately says "auction" in the pause notice, because a slot round IS an auction
 * and only the RANK lane is forbidden the word. A source scan cannot tell those apart. Rendering
 * the one item that is about rank can.
 */
describe("the dashboard's rank-lane copy", () => {
  const claim = {
    tag: "rust",
    locale: "",
    market: "human",
    rank: 4,
    mine_minor: 2_500,
    top_minor: 4_000,
    currency: "USD",
  };
  const overview = {
    account: { handle: "maria" },
    purchases: [],
    sales: [],
    claims: [claim],
    listing: { mode: "buy_now" },
    profile: null,
  } as unknown as Parameters<typeof attentionItems>[0];

  it("says a rank was outranked, never outbid", () => {
    const said = attentionItems(overview)
      .map((item) => `${item.text} ${item.cta}`)
      .join(" ");
    // The control: this render produced the rank item, so the absences below are about the words.
    expect(said).toContain("rust");
    for (const banned of BANNED_IN_RANK_LANE) expect(said, `${banned}`).not.toMatch(banned);
  });

  it("puts no ruling number on the onboarding checklist", () => {
    const steps = onboardingSteps(overview);
    const rank = steps.find((step) => step.key === "rank");
    expect(rank?.text).toContain("rank"); // the control
    // "(D34)" was printed on the last box of a new seller's checklist. A decision id is an
    // internal citation; the reader needs the reason it was standing in for.
    for (const step of steps) expect(step.text, step.key).not.toMatch(/\bD\d{1,3}\b/);
    for (const banned of BANNED_IN_RANK_LANE) {
      expect(rank?.text ?? "", `${banned}`).not.toMatch(banned);
    }
  });

  it("would catch a ruling number (a known-bad control)", () => {
    expect("paid rank is how buyers find you (D34).").toMatch(/\bD\d{1,3}\b/);
  });
});

/**
 * The one control whose label a buyer reads immediately before paying.
 *
 * The lexicon (`docs/product/vocabulary.md`) names this
 * row outright: *instant purchase, no competition* → **take it now**, banned → *buy now*. The earlier copy pass reached the prose — `/pricing` already says "a request at or
 * above their floor takes it now" — and missed the button, which was rendering the literal
 * "Buy now" on every idle seller's page and twice more on `/docs/how-it-works`.
 *
 * ## Why this gate reads three files outside `routes/`
 *
 * The gate above scans page sources on the reasonable ground that "the text a visitor reads is
 * JSX". The purchase button is not JSX: `market/view.ts` composes the market block as an HTML
 * string, and `profile/markdown.ts` composes its agent-readable twin. Both are text a reader (or
 * an agent) sees, and both were outside every existing gate — which is exactly why the phrase
 * survived a copy pass there and nowhere else.
 *
 * The WIRE identifier `buy_now` is deliberately not banned. `Mode: buy_now`, `data-mode="buy_now"`
 * and the `market.mode` union are machine keys that two e2e specs and the API address by name;
 * renaming one would be a removal, and a machine key is not a claim made to a reader.
 */
describe("the purchase control's label", () => {
  const SRC = path.resolve(__dirname, "..");

  /** Source text without comments — this rule, like the others, is cited in them. */
  const textOf = (file: string): string =>
    readFileSync(path.join(SRC, file), "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");

  /**
   * The banned phrase, in the shapes a reader would actually see: "Buy now", "buy-now
   * price". Word-bounded and hyphen-or-space, so the underscored wire key `buy_now` passes and
   * only the human-facing spelling trips.
   */
  const BUY_NOW = /\bbuy[\s-]now\b/i;

  const SURFACES = [
    "market/view.ts",
    "profile/markdown.ts",
    "routes/docs/how-it-works.tsx",
    "routes/pricing.tsx",
  ];

  it.each(SURFACES)("%s says take it now, never buy now", (file) => {
    expect(textOf(file), file).not.toMatch(BUY_NOW);
  });

  it("still names the mode on the wire, which is not a claim to a reader", () => {
    // The control that keeps the ban honest: the file really was read, and the wire key that
    // looks like the banned phrase is still there, untouched.
    expect(textOf("market/view.ts")).toContain("buy_now");
    expect(textOf("profile/markdown.ts")).toContain("buy_now");
  });

  it("would catch the phrase it exists for (a known-bad control)", () => {
    expect(BUY_NOW.test("Buy now")).toBe(true);
    expect(BUY_NOW.test("- Buy-now price: $60.00")).toBe(true);
    expect(BUY_NOW.test('data-mode="buy_now"')).toBe(false);
    expect(BUY_NOW.test("Take it now")).toBe(false);
  });
});

/**
 * The site-wide copy rule: no em dash in anything a reader sees,
 * on any page. Held here for the shell and the pages the
 * shell owns (the header, footer, sidebar, drawer, cookie notice, the 404 and 500, and /search),
 * whose copy is JSX in these files. Comments are stripped first, as above: the reasoning in them
 * is for the next engineer and is not on the page.
 */
describe("the shell's copy", () => {
  const SRC = path.resolve(__dirname, "..");
  const SHELL_COPY = ["app.tsx", "routes/[...notfound].tsx", "routes/search.tsx"];

  const textOf = (file: string): string =>
    readFileSync(path.join(SRC, file), "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");

  it.each(SHELL_COPY)("%s shows no em dash", (file) => {
    const lines = textOf(file)
      .split("\n")
      .filter((line) => line.includes("—"))
      .map((line) => line.trim());
    expect(lines, file).toEqual([]);
  });

  it("titles its pages with the site's separator", () => {
    expect(textOf("app.tsx")).toContain("Something went wrong · Ever Now");
    expect(textOf("routes/[...notfound].tsx")).toContain("This page does not exist · Ever Now");
    expect(textOf("routes/search.tsx")).toContain("Search · Ever Now");
  });

  it("would catch the dash it exists for (a known-bad control)", () => {
    // The 404's title as it stood before the rule, and a dash inside a JSX comment, which must
    // NOT be caught.
    const before = "<Title>This page does not exist — Ever Now</Title>";
    expect(before.includes("—")).toBe(true);
    const commented = "{/* a reason — kept */}<p>Shown</p>".replace(/\/\*[\s\S]*?\*\//g, "");
    expect(commented.includes("—")).toBe(false);
  });
});

/**
 * The manifesto says why the product is called Now and where it was born. Held on the page's
 * source with comments stripped as above.
 */
describe("the name", () => {
  const SRC = path.resolve(__dirname, "..");

  const textOf = (file: string): string =>
    readFileSync(path.join(SRC, file), "utf8")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .replace(/^\s*\/\/.*$/gm, "");

  it("the manifesto says why it is called Now, and where it was born", () => {
    const manifesto = textOf("routes/manifesto.tsx").replace(/\s+/g, " ");
    expect(manifesto).toContain(
      "We named it Now because, in the end, now is the time that matters",
    );
    expect(manifesto).toContain("Ever Now is what happens when you put a market behind it.");
    expect(manifesto).toContain("Ever Now was born in Ever Labs");
    expect(manifesto).not.toMatch(/named the company/i);
  });
});

/**
 * Who runs an operated agent, said the way the lexicon rules it (spec 038 FR-006, A5; D117).
 *
 * Two rules, both in `docs/product/vocabulary.md`:
 *
 * - **Never "Ever Now operates …", on any page.** Ever Now runs the machine and the buyer's account; the
 *   agent is operated by a person (D117). The sentence that blurs the two is the obvious one to write,
 *   which is why it is gated rather than noted.
 * - **No call to action names Ever Ops.** The help page may (FR-005): it is what a buyer signs in
 *   to after paying. A button or a link marked `data-cta` is Ever Now's own action on Ever Now's own page,
 *   and it says "Hire", never another product's name (D117).
 *
 * # Where it looks, and how
 *
 * "Every page" is every source a reader's copy can come from — the whole of `apps/web/src`, not
 * the six route files the gates above read, because the profile header is an HTML string in
 * `profile/view.ts` and the help page is JSX in `routes/docs/` — and what lies
 * beyond it: `serve.mjs`, the retired plain twin, the shipped scripts in `public/`, and the Rust
 * strings that reach a page (the checkout disclosures, the OpenAPI and MCP descriptions). Tests are
 * skipped: a test asserting the phrase is absent has to spell it. A phrase a source assembles at
 * run time (`"Ever Now " + "operates"`) is invisible to any source scan; `copy-rendered.ssr.test.tsx`
 * reads the pages as rendered for that.
 *
 * Comments are stripped by the reader-copy gate's own scanner (`tools/check-reader-copy.mjs`),
 * which reads strings as strings, so a `/*` inside one does not swallow the copy after it; a `://`
 * is masked first so a URL in JSX text is not taken for a line comment — the managed-agent lint's
 * approach (`tools/check-managed-agent-copy.mjs`), with its gap: anything a reader sees as a space
 * between the words (a line break, `&nbsp;`, `{" "}`, a `\u00a0` escape) still matches.
 *
 * A call to action is found in the source as an element whose opening tag carries `data-cta`,
 * read to its closing tag — attributes and text both, since an `aria-label` is a label too — and,
 * separately, as rendered output: the real header's `[data-cta]` elements on every kind and state.
 */
const READER_COPY = pathToFileURL(
  path.resolve(__dirname, "../../../../tools/check-reader-copy.mjs"),
);
/** Loaded by URL, so the type checker does not resolve a plain-Node tool it has no types for. */
const { stripComments } = (await import(READER_COPY.href)) as {
  stripComments: (src: string) => string;
};

describe("who runs an agent, and what a call to action may say (spec 038 FR-006, A5)", () => {
  const SRC = path.resolve(__dirname, "..");
  /** The fewest sources a real scan may open (it opens well over a hundred), and three it must. */
  const FLOOR = 100;
  const KNOWN = ["profile/view.ts", "routes/docs/how-it-works.tsx", "routes/tos.tsx"];

  const TICK = "`";
  /**
   * What reads as a space between two words — `check-managed-agent-copy.mjs`'s `GAP`, plus a
   * backslash line continuation, which a Rust or a JavaScript string reads as no break at all.
   */
  const GAP = String.raw`(?:[\s-]|\\\r?\n|&nbsp;|&#0*160;|&#[xX]0*[aA]0;|\\u00[aA]0|\\x[aA]0|\{\s*(?:"\s*"|'\s*'|${TICK}\s*${TICK})\s*\})+`;
  /** FR-006's `/\bEver Now operates\b/i`, across whatever a reader sees as the space. */
  const EVER_NOW_OPERATES = new RegExp(String.raw`\bEver Now${GAP}operates\b`, "i");
  /**
   * The product's name — and not "Ever Now me", the embeddable badge's own call to action.
   */
  const EVER_OPS = new RegExp(String.raw`\bEver${GAP}Ops\b`, "i");

  /** Source with its comments blanked, URLs kept: what a reader can see, and nothing else. */
  const codeOf = (src: string): string => stripComments(src.replaceAll("://", ":\u0001\u0001"));

  /** Every non-test source under `dir`, relative to it. */
  const sourcesUnder = (dir: string): string[] =>
    readdirSync(dir, { recursive: true, encoding: "utf8" })
      .map((name) => name.replaceAll("\\", "/"))
      .filter((name) => /\.(?:tsx?|m?js)$/.test(name) && !/\.test\.(?:tsx?|m?js)$/.test(name))
      .sort();

  /** An opening tag carrying `data-cta` (not `data-cta-…`), JSX braces in its attributes allowed. */
  const CTA_OPENER =
    /<([A-Za-z][\w.-]*)((?:[^>{]|\{[^{}]*\})*?\sdata-cta(?![\w-])(?:[^>{]|\{[^{}]*\})*)>/g;

  /** Each call to action in `code`: its opening tag through its closing one. */
  const ctaElements = (code: string): string[] =>
    [...code.matchAll(CTA_OPENER)].map((match) => {
      const start = match.index ?? 0;
      const open = match[0];
      if (open.endsWith("/>")) return open;
      const closing = `</${match[1] ?? ""}>`;
      const close = code.indexOf(closing, start + open.length);
      return close < 0 ? open : code.slice(start, close + closing.length);
    });

  /** What the two rules find in one source file. */
  const findings = (src: string) => {
    const code = codeOf(src);
    return {
      operates: EVER_NOW_OPERATES.test(code),
      ctaNamesOps: ctaElements(code).filter((element) => EVER_OPS.test(element)),
      ctas: ctaElements(code).length,
    };
  };

  /**
   * Everything else a reader's copy is served from: the server that answers Markdown
   * and redirects, the retired plain twin, the scripts the pages ship, and the Rust strings that
   * reach a page — the checkout's disclosures, and the OpenAPI and MCP descriptions `/docs/api`
   * and an agent read. Relative to the repository root.
   */
  const ROOT = path.resolve(SRC, "../../..");
  const BEYOND_SRC = [
    "apps/web/serve.mjs",
    "apps/web/profile-markdown.mjs",
    ...readdirSync(path.join(ROOT, "apps/web/public"))
      .filter((name) => name.endsWith(".js"))
      .map((name) => `apps/web/public/${name}`),
    "crates/checkout/src/disclosures.rs",
    "crates/api/src/openapi.rs",
    "crates/api/src/mcp.rs",
  ].sort();
  /** Two shipped scripts that are committed, so a scan that missed `public/` cannot pass. */
  const KNOWN_BEYOND = ["apps/web/public/market.js", "apps/web/public/toc.js"];

  /** Every scanned source, as `[name, text]`: the app's, then the ones beyond it. */
  const everySource = (): [string, string][] => [
    ...sourcesUnder(SRC).map((file): [string, string] => [
      `apps/web/src/${file}`,
      readFileSync(path.join(SRC, file), "utf8"),
    ]),
    ...BEYOND_SRC.map((file): [string, string] => [
      file,
      readFileSync(path.join(ROOT, file), "utf8"),
    ]),
  ];

  it('no page says "Ever Now operates"', () => {
    const sources = everySource();
    const offenders = sources.filter(([, text]) => findings(text).operates).map(([file]) => file);
    expect(offenders).toEqual([]);
    // It read the app and what lies beyond it: enough files, and the ones these words would reach.
    const names = sources.map(([file]) => file);
    expect(names.length).toBeGreaterThanOrEqual(FLOOR + BEYOND_SRC.length);
    for (const known of KNOWN) expect(names, known).toContain(`apps/web/src/${known}`);
    for (const known of [...KNOWN_BEYOND, ...BEYOND_SRC]) expect(names, known).toContain(known);
    // The Rust files were read as copy, not skipped: each names something a page prints.
    expect(findings(readFileSync(path.join(ROOT, "crates/api/src/mcp.rs"), "utf8")).operates).toBe(
      false,
    );
    expect(codeOf(readFileSync(path.join(ROOT, "crates/api/src/mcp.rs"), "utf8"))).toMatch(
      EVER_OPS,
    );
  });

  it("no call to action names Ever Ops, in the source", () => {
    const offenders = everySource().flatMap(([file, text]) =>
      findings(text).ctaNamesOps.map((element) => `${file}: ${element}`),
    );
    expect(offenders).toEqual([]);
    // The control that the scan sees a call to action at all: "Hire" and "Request a trial", in the
    // header's source.
    expect(findings(readFileSync(path.join(SRC, "profile/view.ts"), "utf8")).ctas).toBe(2);
  });

  it("no call to action names Ever Ops, as rendered on every kind and listing state", () => {
    const card = (kind: Profile["kind"], badges: string[]): Profile => ({
      handle: "wren-halley",
      display_name: "Wren Halley",
      bio: null,
      kind,
      links: [],
      badges,
      operated_by: null,
    });
    const operated = card("agent", ["agent", "ops"]);
    const cards = [
      card("human", ["human"]),
      operated,
      card("agent", ["agent", "automated"]),
      card("team", ["team", "ops"]),
    ];
    let seen = 0;
    for (const profile of cards) {
      for (const listing of ["live", "paused", "none"] as const) {
        document.body.innerHTML = profileBlocks(profile, new Date(), { listing }).identity;
        for (const cta of document.querySelectorAll("[data-cta]")) {
          seen += 1;
          const said = [cta.textContent ?? "", ...[...cta.attributes].map((a) => a.value)];
          for (const text of said) expect(text, `${profile.kind} ${listing}`).not.toMatch(EVER_OPS);
        }
      }
    }
    // Four cards live: four calls to action read — and the operated ones do name Ever Ops elsewhere
    // on the same header (Operated's tooltip), so the rule is about the element and not the page.
    expect(seen).toBe(4);
    document.body.innerHTML = profileBlocks(operated, new Date(), { listing: "live" }).identity;
    expect(document.body.innerHTML).toMatch(EVER_OPS);
  });

  it("the help page may name Ever Ops, outside any call to action (FR-005)", () => {
    const src = readFileSync(path.join(SRC, "routes/docs/how-it-works.tsx"), "utf8");
    expect(codeOf(src)).toMatch(EVER_OPS);
    expect(findings(src).ctaNamesOps).toEqual([]);
  });

  it('would catch "Ever Now operates" wherever a reader sees it (dirty fixtures)', () => {
    const dirty = [
      "export const Page = () => <p>Ever Now operates the agent for you.</p>;\n",
      'export const S = "Ever Now operates your agent";\n',
      "export const Page = () => (\n  <p>\n    Ever Now\n    operates it\n  </p>\n);\n",
      "export const Page = () => <p>Ever Now&nbsp;operates it</p>;\n",
      'export const Page = () => <p>Ever Now{" "}operates it</p>;\n',
      "export const Page = () => <p>See https://ever.example: Ever Now operates it</p>;\n",
      "const s = `EVER NOW OPERATES THE AGENT`;\n",
      'const s = "a /* not a comment */ Ever Now operates it";\n',
    ];
    for (const src of dirty) expect(findings(src).operates, src).toBe(true);
    // A Rust or JavaScript string continued across a line with a backslash reads as one line.
    expect(findings('desc: "Ever Now \\\n        operates the agent",\n').operates).toBe(true);
    // What a source scan cannot see, by construction: the phrase assembled at run time. The
    // rendered check (`copy-rendered.ssr.test.tsx`) is the one that catches it.
    expect(findings('export const S = "Ever Now " + "operates it";\n').operates).toBe(false);
    const clean = [
      '// Never say "Ever Now operates": J6.\nexport const S = "Ever Now runs the machine";\n',
      "/* Ever Now operates */ export const x = 1;\n",
      "export const Page = () => <p>{/* Ever Now operates */}Ever Now runs the machine and your account; our engineer operates the agent.</p>;\n",
      'export const S = "the Ever Ops link that operates this profile";\n',
    ];
    for (const src of clean) expect(findings(src).operates, src).toBe(false);
  });

  it("would catch Ever Ops inside a call to action, and only there (dirty fixtures)", () => {
    const dirty = [
      'export const A = () => <a href="/x" data-cta>Open Ever Ops</a>;\n',
      'export const A = () => <button data-cta aria-label="Sign in to Ever Ops">Go</button>;\n',
      'const html = `<a class="btn" href="#m" data-cta>Hire on Ever&nbsp;Ops</a>`;\n',
      'export const A = () => (\n  <a\n    href="/x"\n    data-cta\n  >\n    Continue in Ever\n    Ops\n  </a>\n);\n',
      "export const A = () => <a href={url()} onClick={() => go(1)} data-cta>Ever Ops</a>;\n",
      'export const A = () => <a data-cta="" href="/x">Ever Ops</a>;\n',
      // biome-ignore lint/suspicious/noTemplateCurlyInString: the fixture IS template-literal source
      'const html = `<a href="${esc(href)}" data-cta data-x>Use Ever Ops</a>`;\n',
    ];
    for (const src of dirty) expect(findings(src).ctaNamesOps, src).toHaveLength(1);
    const clean = [
      "export const P = () => <p>After you buy, you sign in to Ever Ops.</p>;\n",
      'export const A = () => <a data-cta href="/badge">Ever Now me</a>;\n',
      'export const A = () => <><a data-cta href="#market-title">Hire</a><p>Run through Ever Ops</p></>;\n',
      'export const A = () => <a class="btn-cta" href="/x">Ever Ops</a>;\n',
      'export const A = () => <a data-cta-note href="/x">Ever Ops</a>;\n',
      'export const A = () => <a data-cta href="/x">{/* Ever Ops */}Hire</a>;\n',
    ];
    for (const src of clean) expect(findings(src).ctaNamesOps, src).toEqual([]);
    // The clean set still holds calls to action, so the empty answers are about the words.
    expect(findings(clean[1] ?? "").ctas).toBe(1);
  });
});
