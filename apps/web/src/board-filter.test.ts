// SPDX-License-Identifier: Apache-2.0
/**
 * The web's reading of a board filter, against the API's (spec 036 FR-002, FR-011).
 *
 * The web canonicalises a filter before it asks the API, to answer a non-canonical query `308`
 * without reading a board — so the two readings must be one. Where this file can, it reads the
 * API's own tables and spellings out of the Rust sources rather than restating them: the facet
 * order, the four vocabularies, the two bounds, and every operator spelling the profiles plugin's
 * own test holds to one host or to none. A change on either side that the other has not made goes
 * red here, which is the only way a transcription stays one.
 *
 * Each rule is paired with its control: the spelling that canonicalises with the one that is
 * refused, the injective key with a key builder that drops a facet.
 */
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

import {
  askFilter,
  BILLING,
  type BoardFilter,
  canonicalFilter,
  canonicalSearch,
  FACETS,
  filterPairs,
  filterRedirect,
  isBidiHost,
  linkHost,
  MAX_OPERATOR_HOST,
  MAX_OPERATOR_TEXT,
  MAX_RAW_TOKEN,
  MAX_TOKEN,
  noMatchSentence,
  OFFERED,
  offeredOn,
  operatorHost,
  parseFilter,
  populationSentence,
  RATE,
  RUN,
  STARTS,
  withFilter,
} from "./board-filter";

/** Resolves a repo path from either the workspace root or `apps/web`, as the sibling suites do. */
function locate(...segments: string[]): string {
  for (const base of [join(process.cwd(), "..", ".."), process.cwd()]) {
    const candidate = join(base, ...segments);
    if (existsSync(candidate)) return candidate;
  }
  throw new Error(`cannot locate ${segments.join("/")} from ${process.cwd()}`);
}

const rust = (...segments: string[]) => readFileSync(locate(...segments), "utf8");
const BOARD_FILTER = rust("crates", "api", "src", "board_filter.rs");
const AUCTION = rust("crates", "plugins", "auction", "src", "matching.rs");
const PROFILES = rust("crates", "plugins", "profiles", "src", "matching.rs");
const OPERATED = rust("crates", "plugins", "profiles", "src", "operated.rs");
const STORE = rust("crates", "plugins", "profiles", "src", "store.rs");

/** The string tokens an enum's `token()` maps to, in its match-arm order (its `ALL` order). */
function tokensOf(source: string, type: string): string[] {
  const impl = source.indexOf(`impl ${type} {`);
  const from = source.indexOf("fn token", impl);
  const to = source.indexOf("fn parse", from);
  if (impl < 0 || from < 0 || to < 0) throw new Error(`no token() on ${type}`);
  return [...source.slice(from, to).matchAll(/=> "([^"]+)"/g)].map((match) => match[1] ?? "");
}

/** A `const NAME: usize = N;` from a Rust source. */
function constant(source: string, name: string): number {
  const found = new RegExp(`const ${name}: usize = ([0-9_]+);`).exec(source)?.[1];
  if (found === undefined) throw new Error(`no ${name}`);
  return Number(found.replaceAll("_", ""));
}

/**
 * The operator-host vectors the Rust test reads too (`operated.rs`, `shared_vectors`): one file,
 * so neither side can be held to a list the other has stopped reading. Counted, here and there.
 */
const SHARED = JSON.parse(
  rust("crates", "plugins", "profiles", "tests", "operator_hosts.json"),
) as {
  hosts: [string, string | null][];
  bidi: string[];
};

/** The query pairs of a `?` string. */
const pairs = (query: string) => [...new URLSearchParams(query)] as [string, string][];

const parsed = (query: string): BoardFilter => {
  const read = parseFilter(pairs(query));
  if (!read.ok) throw new Error(`refused: ${query}`);
  return read.filter;
};

const refused = (query: string) => !parseFilter(pairs(query)).ok;

describe("the tables are the API's", () => {
  it("names the five facets in the canonical order, and each vocabulary as its owner spells it", () => {
    const facets = /pub const FACETS: \[&str; 5\] = \[([^\]]+)\]/.exec(BOARD_FILTER)?.[1] ?? "";
    expect([...facets.matchAll(/"([a-z_]+)"/g)].map((match) => match[1])).toEqual([...FACETS]);
    expect([...RUN]).toEqual(tokensOf(PROFILES, "Run"));
    expect([...RATE]).toEqual(tokensOf(AUCTION, "RateBand"));
    expect([...STARTS]).toEqual(tokensOf(AUCTION, "StartsWithin"));
    expect([...BILLING]).toEqual(tokensOf(BOARD_FILTER, "Billing"));
    expect(MAX_TOKEN).toBe(constant(BOARD_FILTER, "MAX_TOKEN"));
    expect(MAX_RAW_TOKEN).toBe(constant(BOARD_FILTER, "MAX_RAW_TOKEN"));
    expect(MAX_OPERATOR_HOST).toBe(constant(OPERATED, "MAX_OPERATOR_HOST"));
    // `MAX_OPERATOR_TEXT` is the card's own link limit, by name.
    expect(OPERATED).toContain("pub const MAX_OPERATOR_TEXT: usize = crate::store::MAX_LINK_URL;");
    expect(MAX_OPERATOR_TEXT).toBe(constant(STORE, "MAX_LINK_URL"));
    // Control: the reader really reads — a type with no `token()` is an error, not an empty list.
    expect(() => tokensOf(AUCTION, "NoSuchBand")).toThrow();
  });
});

describe("one operator, every spelling", () => {
  it("names the host the API names for every shared vector, and nobody where it names nobody", () => {
    // The counts the Rust test asserts too: a vector lost on the way into either side fails.
    expect(SHARED.hosts).toHaveLength(41);
    expect(SHARED.bidi).toHaveLength(279);
    expect(OPERATED).toContain('include_str!("../tests/operator_hosts.json")');
    for (const [input, host] of SHARED.hosts) expect(operatorHost(input), input).toBe(host);
    // Every kind is in there: spellings of one host, other hosts, and nobody.
    expect(SHARED.hosts.filter(([, host]) => host === "ever.tech").length).toBeGreaterThan(10);
    expect(SHARED.hosts.filter(([, host]) => host === null).length).toBeGreaterThan(5);
    // The two the Rust test builds rather than writes: a link of the card's full 300 bytes, and
    // one byte past it.
    const link = `https://www.ever.tech/${"p".repeat(278)}`;
    expect(link).toHaveLength(MAX_OPERATOR_TEXT);
    expect(operatorHost(link)).toBe("ever.tech");
    expect(operatorHost(`${link}p`)).toBeNull();
  });

  /**
   * Node's URL parser skips UTS 46's bidi rules and the API's `url`
   * crate applies them, so on these inputs the two read different hosts (Node maps them, the API
   * names nobody). The web never decides one: no redirect, sent as typed, the API's answer shown.
   * The control: a left-to-right IDN beside them is decided and redirected as before.
   */
  it("leaves every bidi host to the API: never redirected, sent as typed", () => {
    for (const input of SHARED.bidi) {
      const query = `?market=agents&operated_by=${encodeURIComponent(input)}`;
      expect(parseFilter([["operated_by", input]]).ok, input).toBe(false);
      expect(canonicalSearch(query), input).toBeNull();
      expect(askFilter(query).send, input).toEqual([["operated_by", input]]);
    }
    expect(isBidiHost("3m.xn--4dbrk0ce")).toBe(true);
    expect(isBidiHost("xn--mgbh0fb.example")).toBe(true);
    // Controls: a left-to-right IDN and a plain host are this side's, and redirect as before.
    expect(isBidiHost("xn--bcher-kva.example")).toBe(false);
    expect(canonicalSearch("?operated_by=B%C3%BCcher.example")).toBe(
      "?operated_by=xn--bcher-kva.example",
    );
    expect(canonicalSearch("?operated_by=Ever.Tech")).toBe("?operated_by=ever.tech");
  });

  /** The host named names itself — the property the Rust test holds. */
  it("names a host that names itself, over the shared vectors and every combination", () => {
    const inputs = SHARED.hosts.map(([input]) => input);
    for (const scheme of ["", "http://", "HTTPS://"]) {
      for (const prefix of ["", "www.", "WWW.www.", "www.www.www."]) {
        for (const host of [
          "ever.tech",
          "Bücher.example",
          "a&b.example",
          "under_score.example",
          "203.0.113.7",
          "[2001:db8::1]",
          "www",
        ]) {
          for (const suffix of ["", ".", "..", "...", ":8080", "/path", "./x", "..:8080/x"]) {
            inputs.push(`${scheme}${prefix}${host}${suffix}`);
          }
        }
      }
    }
    const named = inputs.flatMap((input) => {
      const host = operatorHost(input);
      return host === null ? [] : [[input, host] as const];
    });
    expect(named.length).toBeGreaterThan(300);
    for (const [input, host] of named) expect(operatorHost(host), input).toBe(host);
    // The control: the `www.` rule this replaced (one dropped, a second kept) moves on a second
    // pass, so the property can fail.
    const oneStrip = (text: string) => {
      const read = linkHost(text);
      if (read === null) return null;
      return read.host.startsWith("www.") ? read.host.slice(4) : read.host;
    };
    expect(
      inputs.some((input) => {
        const once = oneStrip(input);
        return once !== null && oneStrip(once) !== once;
      }),
    ).toBe(true);
  });

  it("reads an address as the API prints it, and a scheme only at the start", () => {
    // The WHATWG parser normalises an IPv4 address the way Rust prints it...
    expect(operatorHost("0x7f.1")).toBe("127.0.0.1");
    // ...and an IPv4-mapped IPv6 one the way Rust prints it, not the way WHATWG serialises it.
    expect(operatorHost("http://[::ffff:203.0.113.7]/")).toBe("[::ffff:203.0.113.7]");
    // A scheme-looking run inside the text is part of its query; one at the start is a scheme.
    expect(operatorHost("ever.tech/?r=https://elsewhere.example")).toBe("ever.tech");
    expect(operatorHost("mailto://ever.tech")).toBeNull();
    // Every trailing dot is dropped; `www.` alone is a name, not a prefix to drop.
    expect(operatorHost("www.")).toBe("www");
    expect(linkHost("https://Ever.Tech.:8443/x")).toEqual({ host: "ever.tech", port: "8443" });
    expect(linkHost("https://ever.tech:443/")).toEqual({ host: "ever.tech", port: "" });
  });

  it("bounds the HOST at 253, whatever the path beside it", () => {
    const at = `${"a".repeat(63)}.${"b".repeat(63)}.${"c".repeat(63)}.${"d".repeat(61)}`;
    expect(at).toHaveLength(MAX_OPERATOR_HOST);
    expect(operatorHost(at)).toBe(at);
    expect(operatorHost(`https://${at}/some/path`)).toBe(at);
    expect(operatorHost(`${at}x`)).toBeNull();
  });

  it("trims as Rust trims: U+0085 is white space and U+FEFF is not", () => {
    // Rust's `str::trim` strips NEL and keeps the BOM; JavaScript's `trim` does the opposite. A
    // NEL left in a host is a control the parser refuses, so the trim decides this one…
    expect(
      operatorHost(`${String.fromCharCode(0x85)}ever.tech${String.fromCharCode(0x3000)}`),
    ).toBe("ever.tech");
    // …and a BOM left on a closed value is a value outside the vocabulary (a host would lose it
    // to the IDNA mapping either way).
    expect(refused(`?run=${encodeURIComponent(`${String.fromCharCode(0xfeff)}operated`)}`)).toBe(
      true,
    );
    expect(refused(`?run=${encodeURIComponent(`${String.fromCharCode(0x85)}operated`)}`)).toBe(
      false,
    );
  });
});

describe("the parse", () => {
  /** `board_filter::tests::spellings_canonicalise_to_one_filter`, transcribed. */
  it("reads order, case, spaces, www. and a scheme as spellings of one filter", () => {
    const a = parsed("?run=operated&operated_by=ever.tech&starts=7d");
    const b = parsed("?starts=%207D%20&operated_by=https://WWW.Ever.Tech/about&run=Operated");
    expect(a).toEqual(b);
    expect(canonicalFilter(a)).toBe("operated_by=ever.tech&run=operated&starts=7d");
    // Empty values are absent, and the empty set's string is empty — the existing key.
    const empty = parsed("?run=&rate=%20%20&limit=5");
    expect(filterPairs(empty)).toEqual([]);
    expect(canonicalFilter(empty)).toBe("");
    // Control: one real value makes it a filter.
    expect(canonicalFilter(parsed("?rate=lt25"))).toBe("rate=lt25");
    // A host the WHATWG parse admits is a host, and the canonical string encodes what would
    // otherwise read as a separator: `BoardFilter::canonical`'s own example.
    const odd = parsed(`?operated_by=${encodeURIComponent("a&run=operated.example.")}`);
    expect(odd.operated_by).toBe("a&run=operated.example");
    expect(canonicalFilter(odd)).toBe("operated_by=a%26run%3Doperated.example");
    // Every byte outside `A-Z a-z 0-9 - . _ ~`, including the ones `encodeURIComponent` leaves.
    expect(canonicalFilter({ operated_by: "a!b*c(d)e'f~g_h" })).toBe(
      "operated_by=a%21b%2Ac%28d%29e%27f~g_h",
    );
  });

  /** `every_bad_value_is_refused_with_its_parameter_named`, the web's half: refused, not guessed. */
  it("refuses every value outside its vocabulary, every over-long value and every repeat", () => {
    for (const bad of [
      "?rate=25-49",
      "?run=robots",
      "?starts=1d",
      "?billing=hourly",
      `?operated_by=${"e".repeat(300)}.tech`,
      "?operated_by=not%20a%20host",
      `?run=${"x".repeat(4_000)}`,
      // A closed value is bounded raw (`MAX_RAW_TOKEN`), then trimmed and bounded again.
      `?starts=${" ".repeat(40)}7d${" ".repeat(40)}`,
      "?starts=%207d7d7d7d7d7d7d7d7d%20",
      "?run=operated&starts=7d&run=automated",
      // A repeat is a repeat even when one of the two is empty.
      "?rate=&rate=lt25",
    ]) {
      expect(refused(bad), bad).toBe(true);
    }
    // Controls: padding inside the raw bound is trimmed away, and a link of the card's whole 300
    // bytes names its host...
    expect(parsed(`?starts=${" ".repeat(30)}7d${" ".repeat(30)}`).starts).toBe("7d");
    expect(parsed(`?operated_by=https://www.ever.tech/${"p".repeat(278)}`).operated_by).toBe(
      "ever.tech",
    );
    // ...and every facet at once, valid, beside the board's own coordinates.
    const all = parsed(
      "?starts=7d&run=operated&rate=25-50&operated_by=ever.tech&billing=team_rate&market=team&sort=earned",
    );
    expect(canonicalFilter(all)).toBe(
      "billing=team_rate&operated_by=ever.tech&rate=25-50&run=operated&starts=7d",
    );
  });

  /** `the_canonical_string_is_injective_and_a_dropped_facet_is_caught`, transcribed. */
  it("keys every filter set on its own string, and a builder that drops a facet collides", () => {
    const hosts = [
      undefined,
      "ever.tech",
      "evertech.example",
      "xn--bcher-kva.example",
      // Hosts that would forge a facet if a value were not encoded.
      "a&run=operated",
      "a",
      "x&rate=lt25",
    ];
    const every: BoardFilter[] = [];
    for (const billing of [undefined, ...BILLING])
      for (const operated_by of hosts)
        for (const rate of [undefined, ...RATE])
          for (const run of [undefined, ...RUN])
            for (const starts of [undefined, ...STARTS])
              every.push(
                Object.fromEntries(
                  Object.entries({ billing, operated_by, rate, run, starts }).filter(
                    ([, value]) => value !== undefined,
                  ),
                ),
              );
    const collides = (key: (filter: BoardFilter) => string) =>
      new Set(every.map(key)).size !== every.length;
    expect(collides(canonicalFilter)).toBe(false);
    for (const dropped of FACETS) {
      const without = (filter: BoardFilter) =>
        canonicalFilter(Object.fromEntries(filterPairs(filter).filter(([f]) => f !== dropped)));
      expect(collides(without), `dropping ${dropped}`).toBe(true);
    }
    // And a builder that wrote values unencoded collides on a host carrying `&` and `=`.
    const unencoded = (filter: BoardFilter) =>
      filterPairs(filter)
        .map(([facet, value]) => `${facet}=${value}`)
        .join("&");
    expect(collides(unencoded), "an unencoded value").toBe(true);
  });
});

describe("what a request asks for", () => {
  it("sends the canonical set, or the facets as typed up to the refusal", () => {
    const ok = askFilter("?market=agents&starts=7D&run=operated");
    expect(ok.present).toBe(true);
    expect(ok.send).toEqual([
      ["run", "operated"],
      ["starts", "7d"],
    ]);
    // Refused: the facets before the refusal and the refused one, as typed — nothing after it, and
    // never a coordinate.
    const bad = askFilter("?rate=lt25&market=agents&run=robots&starts=7d");
    expect(bad.filter).toBeNull();
    expect(bad.send).toEqual([
      ["rate", "lt25"],
      ["run", "robots"],
    ]);
    expect(bad.typed.run).toBe("robots");
    // A refused value is sent as typed, padding and all, so the API meets the very value: padding
    // past the raw bound is what refused this one, and trimming it would make it valid.
    const padded = `${" ".repeat(40)}7d${" ".repeat(40)}`;
    expect(askFilter(`?starts=${padded}`).send).toEqual([["starts", padded]]);
    // An enormous one is cut, and only so that it stays refused: a host trimmed, cut and closed
    // with a `!` (no cut can trim back into a name)...
    const long = askFilter(`?operated_by=x${" ".repeat(2_000)}y`);
    const [, sent] = long.send[0] ?? ["", ""];
    expect([...sent]).toHaveLength(321);
    expect(sent.endsWith("!")).toBe(true);
    expect(sent.startsWith("x ")).toBe(true);
    // ...and a closed value cut raw, past its raw bound whatever it holds.
    const [, token] = askFilter(`?run=${" ".repeat(600)}operated`).send[0] ?? ["", ""];
    expect([...token]).toHaveLength(320);
    // A long host that trims short is sent trimmed: exactly what the API reads it as.
    const [, host] = askFilter(`?operated_by=${" ".repeat(600)}not%20a%20host`).send[0] ?? ["", ""];
    expect(host).toBe("not a host");
    // Control: no facet named is no filter at all — not an empty one.
    const none = askFilter("?market=agents&sort=hours");
    expect(none.present).toBe(false);
    expect(none.send).toEqual([]);
  });

  it("answers a valid non-canonical query with its canonical query, once (FR-002)", () => {
    const canonical = "?market=agents&sort=hours&operated_by=ever.tech&run=operated";
    // Case, `www.`, order, a scheme, an empty facet, a facet among the coordinates: each is one
    // hop from the canonical query.
    for (const spelling of [
      "?market=agents&sort=hours&operated_by=Ever.Tech&run=operated",
      "?market=agents&sort=hours&operated_by=www.ever.tech&run=operated",
      "?market=agents&sort=hours&run=operated&operated_by=ever.tech",
      "?run=operated&market=agents&sort=hours&operated_by=https://ever.tech/",
      "?market=agents&sort=hours&operated_by=ever.tech&run=operated&starts=",
      "?market=agents&operated_by=ever.tech&sort=hours&run=%20OPERATED%20",
    ]) {
      expect(canonicalSearch(spelling), spelling).toBe(canonical);
    }
    // ONCE: the canonical query re-reads as itself, so it is answered, not redirected again.
    expect(canonicalSearch(canonical)).toBeNull();
    // A form left on "Any" everywhere is the unfiltered board, its coordinates untouched.
    expect(canonicalSearch("?market=agents&sort=hours&run=&operated_by=&rate=&starts=")).toBe(
      "?market=agents&sort=hours",
    );
    expect(canonicalSearch("?run=&rate=")).toBe("");
    // The board's own coordinates are not this function's: they stay as they arrived, in their
    // order and their encoding, whatever the filter does around them.
    expect(canonicalSearch("?market=agent&hp=1&x=%7E&run=Operated")).toBe(
      "?market=agent&hp=1&x=%7E&run=operated",
    );
    // Controls: no facet is no redirect, however the coordinates are spelled; a refused value is
    // answered with the API's sentence rather than sent anywhere.
    expect(canonicalSearch("?market=agent&sort=hours")).toBeNull();
    expect(canonicalSearch("")).toBeNull();
    expect(canonicalSearch("?market=agents&run=robots")).toBeNull();
    expect(canonicalSearch("?run=operated&run=operated")).toBeNull();
  });

  /**
   * No redirect is ever followed by another. Every query below either
   * is answered where it is, or is redirected once to a query that is — the long dot and `www.`
   * chains (250 hops, 25 hops, two) included. The control is a reading that strips one
   * `www.` per pass, which would chain.
   */
  it("never redirects to a query that redirects again", () => {
    const searches = [
      ...SHARED.hosts.map(([input]) => `?market=agents&operated_by=${encodeURIComponent(input)}`),
      `?market=agent&operated_by=e${".".repeat(250)}`,
      `?market=agent&operated_by=${"www.".repeat(25)}ever.tech`,
      "?operated_by=www.www.ever.tech",
      "?operated_by=..",
      "?operated_by=example.com..",
      "?run=Operated&run=",
      "?a=1&&run=operated",
      "?r%75n=Operated",
      "?run=operated&a=1",
      "?operated_by=a%26b.com",
      "?x=%0d%0a&run=Operated",
      "?starts=%207D%20&rate=LT25&run=Automated&operated_by=HTTPS://WWW.Ever.Tech./x",
    ];
    let redirected = 0;
    for (const search of searches) {
      const target = canonicalSearch(search);
      if (target === null) continue;
      redirected += 1;
      const landed = target === "" ? "" : new URL(`http://x/${target}`).search;
      expect(canonicalSearch(landed), search).toBeNull();
    }
    expect(redirected).toBeGreaterThan(15);
    // The control: one `www.` per pass is a chain of passes.
    let hops = 0;
    for (
      let host = `${"www.".repeat(25)}ever.tech`;
      host.startsWith("www.");
      host = host.slice(4)
    ) {
      hops += 1;
    }
    expect(hops).toBe(25);
  });

  /**
   * `filterRedirect` is the decision `serve.mjs` writes its `308`
   * from and the routes' fallback asks, so it is held here rather than only in e2e. A board path,
   * with or without its trailing slash, keeps its path; any other path is not redirected at all.
   */
  it("redirects a board page's path to itself with the canonical query, and no other path", () => {
    for (const [pathname, location] of [
      ["/", "/?rate=lt25"],
      ["/today", "/today?rate=lt25"],
      ["/today/", "/today/?rate=lt25"],
      ["/tag/rust", "/tag/rust?rate=lt25"],
      ["/tag/rust/", "/tag/rust/?rate=lt25"],
    ] as const) {
      expect(filterRedirect(pathname, "?rate=LT25"), pathname).toBe(location);
      // Control: the canonical query on the same path is answered there.
      expect(filterRedirect(pathname, "?rate=lt25"), pathname).toBeNull();
    }
    for (const pathname of [
      "/tags",
      "/daily",
      "/daily/2026-10-18",
      "/tag/rust/x",
      "/todayx",
      "//x",
    ]) {
      expect(filterRedirect(pathname, "?rate=LT25"), pathname).toBeNull();
    }
  });
});

describe("the boards and their links", () => {
  it("offers how a seller is run only where sellers are run, and billing nowhere", () => {
    expect(OFFERED.human).toEqual(["rate", "starts"]);
    expect(OFFERED.agent).toEqual(["operated_by", "rate", "run", "starts"]);
    expect(OFFERED.team).toEqual(OFFERED.agent);
    for (const market of ["human", "agent", "team"] as const) {
      expect(OFFERED[market]).not.toContain("billing");
    }
    // A link to the people's board keeps what that board can read.
    const filter = { operated_by: "ever.tech", rate: "lt25", run: "operated" };
    expect(offeredOn("human", filter)).toEqual({ rate: "lt25" });
    expect(offeredOn("agent", filter)).toEqual(filter);
  });

  it("appends the filter after the board's own coordinates", () => {
    expect(withFilter("/", { starts: "24h", run: "automated" })).toBe("/?run=automated&starts=24h");
    expect(withFilter("/?market=agents", { rate: "100-plus" })).toBe(
      "/?market=agents&rate=100-plus",
    );
    // Control: no filter, the href it was given.
    expect(withFilter("/tag/rust?sort=hours", {})).toBe("/tag/rust?sort=hours");
  });
});

describe("what a filtered board says", () => {
  it("counts the matches against the board (US 1.1), and says the bound when it was reached", () => {
    const small = { bound: 1_000, searched: 12, matched: 3 };
    expect(populationSentence("team", small)).toBe("3 of 12 teams on this board match.");
    expect(populationSentence("agent", { ...small, matched: 1 })).toBe(
      "1 of 12 agents on this board matches.",
    );
    expect(populationSentence("human", { bound: 1_000, searched: 1, matched: 1 })).toBe(
      "1 of 1 human on this board matches.",
    );
    // US 3.1: past the bound, the whole board's size when it is known, and the disclosure.
    const big = { bound: 1_000, searched: 1_000, matched: 2 };
    expect(populationSentence("team", big, 1_200)).toBe(
      "2 of 1,200 teams on this board match. The filter looked at the top 1,000 by paid rank.",
    );
    // Control: a board whose size is not known is never called the size of the bound.
    expect(populationSentence("team", big)).toBe(
      "2 teams on this board match. The filter looked at the top 1,000 by paid rank.",
    );
  });

  it("says an empty filtered board in the board's own word (US 1.3)", () => {
    expect(noMatchSentence("team")).toBe("No team on this board matches these filters.");
    expect(noMatchSentence("human")).toBe("No human on this board matches these filters.");
    expect(noMatchSentence("agent", { bound: 1_000, searched: 1_000, matched: 0 })).toBe(
      "No agent on this board matches these filters. The filter looked at the top 1,000 by paid rank.",
    );
  });
});
