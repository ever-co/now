// SPDX-License-Identifier: Apache-2.0
/**
 * How the web reads a board filter (spec 036 phase B): the five facets, their canonical spelling,
 * and the canonical query a filtered request is answered `308` to (FR-002). The web half of
 * `crates/api/src/board_filter.rs`.
 *
 * # Why plain JavaScript, beside `site-origin.mjs`
 *
 * Two runtimes need this one reading. The board routes need it to read the filter, send it and
 * keep it on their links; and `serve.mjs` needs it because the `308` has to come from there: a
 * redirect thrown through a route's `query` is flattened to 302 by the router on the server (the
 * finding the tag lane in `serve.mjs` and `src/routes/t/[handle].tsx` record), and a 302 is not
 * the permanent answer FR-002 asks for. `serve.mjs` is plain Node with no build step, so the
 * reading is plain JavaScript, typed by `board-filter.d.mts`, and `src/board-filter.ts` is the
 * `~/board-filter` specifier the app imports it under — one implementation, nothing to hold level.
 *
 * # One reading, the API's
 *
 * A transcription of the Rust parse, rule for rule — the same trim, the same bounds, the same
 * lower-casing, the same host parse over the same WHATWG URL parser — held to the API's own
 * spellings by `src/board-filter.test.ts`, which reads them out of the Rust sources. Where the two
 * could still disagree the API decides: a query this module refuses is never redirected and is sent
 * as typed, so the sentence the reader sees is the API's.
 */

/** The five facets, in the canonical order of the filter string (FR-011): `FACETS` in Rust. */
export const FACETS = Object.freeze(["billing", "operated_by", "rate", "run", "starts"]);

/** `run`: `profiles::matching::Run`, in its `ALL` order. */
export const RUN = Object.freeze(["operated", "automated"]);
/** `rate`, cheapest first: `auction::matching::RateBand`. US dollars an hour, half-open bands. */
export const RATE = Object.freeze(["lt25", "25-50", "50-100", "100-plus"]);
/** `starts`, sooner first: `auction::matching::StartsWithin`. */
export const STARTS = Object.freeze(["24h", "7d"]);
/** `billing`: `board_filter::Billing`. Refused on every board until a team can choose how it bills. */
export const BILLING = Object.freeze(["per_member", "team_rate"]);

/** The four closed vocabularies; `operated_by` is a host, not a list. */
const VOCABULARY = { billing: BILLING, rate: RATE, run: RUN, starts: STARTS };

/** A closed value longer than this once trimmed, in UTF-8 bytes, is refused (`MAX_TOKEN`). */
export const MAX_TOKEN = 16;

/** The longest RAW closed value, padding included, before it is even trimmed (`MAX_RAW_TOKEN`). */
export const MAX_RAW_TOKEN = 64;

/** The longest host `operated_by` may name: DNS's own limit (`MAX_OPERATOR_HOST`). */
export const MAX_OPERATOR_HOST = 253;

/**
 * The most text `operated_by` reads, in UTF-8 bytes once trimmed: a link's own limit
 * (`MAX_OPERATOR_TEXT`, which is `store::MAX_LINK_URL`), so any link a card holds can be pasted in.
 */
export const MAX_OPERATOR_TEXT = 300;

/**
 * Rust's `char::is_whitespace` — Unicode White_Space — which is what `str::trim` strips. Not
 * JavaScript's `trim`: that one strips U+FEFF and keeps U+0085, Rust the other way round, and a
 * value the two trimmed differently would be canonical on one side and refused on the other.
 * Every member is in the BMP, so a UTF-16 unit is a code point here.
 */
const WHITE_SPACE = new Set([
  0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x20, 0x85, 0xa0, 0x1680, 0x2000, 0x2001, 0x2002, 0x2003, 0x2004,
  0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200a, 0x2028, 0x2029, 0x202f, 0x205f, 0x3000,
]);

/**
 * `str::trim`.
 *
 * @param {string} text
 * @returns {string}
 */
export function trim(text) {
  let start = 0;
  let end = text.length;
  while (start < end && WHITE_SPACE.has(text.charCodeAt(start))) start += 1;
  while (end > start && WHITE_SPACE.has(text.charCodeAt(end - 1))) end -= 1;
  return text.slice(start, end);
}

/** `str::len`: UTF-8 bytes. */
const bytes = (/** @type {string} */ text) => new TextEncoder().encode(text).length;

/**
 * A closed value, canonicalised: bounded raw, trimmed, bounded again, ASCII-lower-cased (A–Z only,
 * as `to_ascii_lowercase`, so no other letter can lower-case into a token), then matched exactly.
 *
 * @param {readonly string[]} vocabulary
 * @param {string} value
 * @returns {string | null}
 */
function closed(vocabulary, value) {
  if (bytes(value) > MAX_RAW_TOKEN) return null;
  const trimmed = trim(value);
  if (bytes(trimmed) > MAX_TOKEN) return null;
  const token = trimmed.replace(/[A-Z]/g, (letter) => letter.toLowerCase());
  return vocabulary.includes(token) ? token : null;
}

/**
 * Whether `text` OPENS with a URL scheme and `://` — `opens_with_scheme`: RFC 3986's
 * `ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )` before the first `://`. A scheme-looking run later
 * in the text (`ever.tech/?r=https://x`) is part of a host's query, not its scheme.
 *
 * @param {string} text
 */
function opensWithScheme(text) {
  const at = text.indexOf("://");
  return at > 0 && /^[A-Za-z][A-Za-z0-9+.-]*$/.test(text.slice(0, at));
}

/**
 * A link's host as "operated by" reads it, with its port — `profiles::operated::link_host`, the one
 * parse behind both the card's "operated by" line and the filter's key.
 *
 * Trimmed and bounded at {@link MAX_OPERATOR_TEXT} bytes before anything else; read as
 * `http://{text}` unless it opens with a scheme; `http(s)` only. The host is the WHATWG parse's —
 * the one the `url` crate implements, which lower-cases ASCII and IDNA-maps the rest by UTS 46, so
 * nothing lower-cases ahead of it — with EVERY trailing dot dropped from a domain and a domain with
 * an empty label left in it (`a..b`, `.a`) naming nobody, so the host it names reads back as
 * itself; an IPv4 address as written and an IPv6 one in brackets, as Rust prints them. `null` past
 * {@link MAX_OPERATOR_HOST}.
 *
 * @param {string} input
 * @returns {{ host: string, port: string } | null} `port` is `""` for the scheme's own.
 */
export function linkHost(input) {
  const text = trim(input);
  if (text === "" || bytes(text) > MAX_OPERATOR_TEXT) return null;
  let url;
  try {
    url = new URL(opensWithScheme(text) ? text : `http://${text}`);
  } catch {
    return null;
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") return null;
  let host = url.hostname;
  // Rust prints an IPv4-mapped IPv6 address with its IPv4 half dotted; WHATWG keeps it in hex.
  const mapped = /^[[]::ffff:([0-9a-f]{1,4}):([0-9a-f]{1,4})[\]]$/.exec(host);
  if (mapped) {
    const [high, low] = [
      Number.parseInt(mapped[1] ?? "", 16),
      Number.parseInt(mapped[2] ?? "", 16),
    ];
    host = `[::ffff:${high >> 8}.${high & 255}.${low >> 8}.${low & 255}]`;
  } else if (!host.startsWith("[")) {
    host = host.replace(/[.]+$/, "");
    if (host.split(".").some((label) => label === "")) return null;
  }
  return host.length <= MAX_OPERATOR_HOST ? { host, port: url.port } : null;
}

/**
 * The host "operated by" is keyed on, from what a reader typed: `profiles::operated::operator_host`
 * — {@link linkHost}'s host, its port dropped and EVERY leading `www.` label dropped (a host is
 * never all `www.`: it has no empty label). Idempotent, like the Rust it transcribes: what it names
 * reads back as itself, so the canonical URL a filter is redirected to is never redirected again.
 *
 * @param {string} input
 * @returns {string | null}
 */
export function operatorHost(input) {
  const read = linkHost(input);
  if (read === null) return null;
  let host = read.host;
  while (host.startsWith("www.")) host = host.slice(4);
  return host;
}

/**
 * The code points whose Bidi class is R, AL or AN fall in these blocks (the ranges Unicode
 * reserves for right-to-left scripts, unassigned ones included). Over-inclusive on purpose: a host
 * caught here is only left for the API to decide, never refused.
 */
const RTL = [
  [0x0590, 0x08ff],
  [0xfb1d, 0xfdff],
  [0xfe70, 0xfefe],
  [0x10800, 0x10fff],
  [0x1e800, 0x1efff],
];

/**
 * A Punycode label's code points (RFC 3492's decoder), or `null` when it is not valid Punycode.
 *
 * @param {string} label the part after `xn--`
 * @returns {number[] | null}
 */
function punycode(label) {
  const base = 36;
  const output = [];
  const delimiter = label.lastIndexOf("-");
  for (let at = 0; at < Math.max(delimiter, 0); at += 1) {
    const unit = label.charCodeAt(at);
    if (unit >= 0x80) return null;
    output.push(unit);
  }
  let n = 128;
  let bias = 72;
  let i = 0;
  for (let at = delimiter > 0 ? delimiter + 1 : 0; at < label.length; ) {
    const old = i;
    let weight = 1;
    for (let k = base; ; k += base) {
      if (at >= label.length) return null;
      const unit = label.charCodeAt(at);
      at += 1;
      const digit =
        unit >= 0x30 && unit <= 0x39
          ? unit - 22
          : unit >= 0x41 && unit <= 0x5a
            ? unit - 0x41
            : unit >= 0x61 && unit <= 0x7a
              ? unit - 0x61
              : base;
      if (digit >= base) return null;
      i += digit * weight;
      if (i > 0x7fffffff) return null;
      const t = k <= bias ? 1 : k >= bias + 26 ? 26 : k - bias;
      if (digit < t) break;
      weight *= base - t;
    }
    const length = output.length + 1;
    let delta = old === 0 ? Math.floor((i - old) / 700) : (i - old) >> 1;
    delta += Math.floor(delta / length);
    let k = 0;
    while (delta > 455) {
      delta = Math.floor(delta / 35);
      k += base;
    }
    bias = k + Math.floor((36 * delta) / (delta + 38));
    n += Math.floor(i / length);
    i %= length;
    if (n > 0x10ffff) return null;
    output.splice(i, 0, n);
    i += 1;
  }
  return output;
}

/**
 * Whether a host is a bidi domain name (RFC 5893): one with a right-to-left character in any
 * label, which the host carries as an `xn--` label once the parser has mapped it.
 *
 * Node's URL parser does not apply UTS 46's bidi rules (B1–B6) and the `url` crate the API reads
 * with does, so on such a host the two can disagree — a host Node maps that the API refuses. The
 * web therefore does not decide one: it is not redirected, and is sent to the API as typed, whose
 * answer the page shows. An undecodable `xn--` label is left to the API the same way.
 *
 * @param {string} host
 * @returns {boolean}
 */
export function isBidiHost(host) {
  return host.split(".").some((label) => {
    if (!label.startsWith("xn--")) return false;
    const points = punycode(label.slice(4));
    return (
      points === null ||
      points.some((point) => RTL.some(([low, high]) => point >= low && point <= high))
    );
  });
}

/**
 * Whether a query parameter's name is one of the five facets.
 *
 * @param {string} name
 * @returns {boolean}
 */
export function isFacet(name) {
  return FACETS.includes(name);
}

/**
 * The filter a query's pairs name, canonicalised — `BoardFilter::parse`, in request order.
 *
 * A facet at most once (a repeat is refused, even of an empty value); an empty value is no value
 * (a form left on "Any" sends `run=`); any other value canonical or refused. `at` is the index of
 * the pair the parse stopped at.
 *
 * @param {readonly (readonly [string, string])[]} pairs
 * @returns {{ ok: true, filter: Record<string, string> } | { ok: false, at: number }}
 */
export function parseFilter(pairs) {
  const seen = new Set();
  /** @type {Record<string, string>} */
  const filter = {};
  for (const [at, [name, value]] of pairs.entries()) {
    if (!isFacet(name)) continue;
    if (seen.has(name)) return { ok: false, at };
    seen.add(name);
    if (trim(value) === "") continue;
    const canonical =
      name === "operated_by"
        ? operatorHost(value)
        : closed(VOCABULARY[/** @type {keyof typeof VOCABULARY} */ (name)], value);
    // A bidi host is not this side's to decide (see `isBidiHost`): it goes to the API as typed.
    if (canonical === null || (name === "operated_by" && isBidiHost(canonical))) {
      return { ok: false, at };
    }
    filter[name] = canonical;
  }
  return { ok: true, filter };
}

/**
 * The set facets as `[name, value]`, in the canonical order.
 *
 * @param {Readonly<Record<string, string | undefined>>} filter
 * @returns {[string, string][]}
 */
export function filterPairs(filter) {
  return FACETS.flatMap((facet) => {
    const value = filter[facet];
    return value === undefined ? [] : [[facet, value]];
  });
}

/**
 * A value as the canonical string spells it — `board_filter::encoded`: each UTF-8 byte outside
 * RFC 3986's unreserved set (`A–Z a–z 0–9 - . _ ~`) as `%XX`, upper-case hex. Not
 * `encodeURIComponent`, which leaves `! * ' ( )` bare and would spell some hosts differently.
 *
 * @param {string} value
 * @returns {string}
 */
function encoded(value) {
  let out = "";
  for (const byte of new TextEncoder().encode(value)) {
    const char = String.fromCharCode(byte);
    out += /^[A-Za-z0-9._~-]$/.test(char)
      ? char
      : `%${byte.toString(16).toUpperCase().padStart(2, "0")}`;
  }
  return out;
}

/**
 * The canonical filter string — `BoardFilter::canonical`: `name=value` for each set facet in the
 * fixed order, each value {@link encoded}, joined by `&`, and `""` for none (FR-011). Every token
 * and every letter-digit-hyphen host reads exactly as it is; a host the WHATWG parse admits with an
 * `&` or `=` in it is spelled `%26` / `%3D`, which is what keeps the string injective.
 *
 * @param {Readonly<Record<string, string | undefined>>} filter
 * @returns {string}
 */
export function canonicalFilter(filter) {
  return filterPairs(filter)
    .map(([facet, value]) => `${facet}=${encoded(value)}`)
    .join("&");
}

/**
 * The canonical form of a filtered request's query (FR-002), or `null` when there is nothing to
 * redirect: no facet named, a value this reading refuses (the API's sentence is the answer), or a
 * query already canonical.
 *
 * Canonical means the FILTER is: its facets canonical, in the fixed order, empty ones dropped, and
 * last — after every other parameter, which stays exactly as it arrived, in its order and its
 * encoding. The board's own coordinates keep the reading they always had (a `?market=agent` is
 * served, not redirected, filter or no filter), so this answers only the question FR-002 asks, and
 * the route and `serve.mjs` answer it with the same function. Comparing against the query as it
 * arrived is what makes it loop-free: the target re-reads as itself.
 *
 * @param {string} search `url.search`: `""`, or `?` and the query.
 * @returns {string | null} `""` (no query at all) or `?…`; `null` to answer the request as it is.
 */
export function canonicalSearch(search) {
  const segments = search.replace(/^[?]/, "").split("&");
  const pairs = [...new URLSearchParams(search)];
  if (!pairs.some(([name]) => isFacet(name))) return null;
  const read = parseFilter(pairs);
  if (!read.ok) return null;
  const others = segments.filter((segment) => {
    if (segment === "") return false;
    const [name] = [...new URLSearchParams(segment)][0] ?? [""];
    return !isFacet(name);
  });
  const filter = canonicalFilter(read.filter);
  const query = [...others, ...(filter === "" ? [] : [filter])].join("&");
  const target = query === "" ? "" : `?${query}`;
  if (target === search) return null;
  // Belt and braces: a target whose filter does not read back as itself is never sent — a second
  // redirect would follow it, and a chain of them is a page no browser reaches.
  const again = parseFilter([...new URLSearchParams(target)]);
  return again.ok && canonicalFilter(again.filter) === filter ? target : null;
}

/** The pages whose filter `filterRedirect` canonicalises: `/`, its `/today` door, a tag board. */
const BOARD_PATH = /^[/](?:today[/]?)?$|^[/]tag[/][^/]+[/]?$/;

/**
 * Where a request for a board page is answered `308` (FR-002), or `null` to answer it there: the
 * same path, `canonicalSearch`'s query. `serve.mjs` writes it before anything renders, and the
 * routes' fallback redirect asks the same function, so the two cannot send a reader to two places.
 * Any other path is not a board's and is never redirected here.
 *
 * @param {string} pathname
 * @param {string} search
 * @returns {string | null}
 */
export function filterRedirect(pathname, search) {
  if (!BOARD_PATH.test(pathname)) return null;
  const target = canonicalSearch(search);
  return target === null ? null : `${pathname}${target}`;
}
