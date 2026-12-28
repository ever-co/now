// Measures what each row addition proposed in `../home-row-content.md` would add to the front page's
// HTML, raw (what the performance gate's transfer-size line counts) and compressed.
//
// Input: the page from a running local stack (`just stack`, web on :8991) over a database seeded
// with `ever-now-admin seed-demo`, read through the compose container `now-postgres-1`. Each option's
// markup is built from that database and inserted before every row's closing tag; the page is not
// otherwise changed. Usage: `node measure-row-additions.mjs [page-url]`.
import { execFileSync } from "node:child_process";
import { brotliCompressSync, gzipSync } from "node:zlib";

const PAGE = process.argv[2] ?? "http://127.0.0.1:8991/";

function sql(query) {
  const out = execFileSync(
    "docker",
    ["exec", "now-postgres-1", "psql", "-U", "ever_now", "-d", "ever_now", "-At", "-c", query],
    { encoding: "utf8" },
  );
  return JSON.parse(out.trim() || "null");
}

const tags =
  sql(`
  with c as (
    select seller, tag, amount_minor,
           rank() over (partition by tag, locale, market order by amount_minor desc, seller) as r
    from p_ranks.claim where day = (now() at time zone 'utc')::date)
  select json_object_agg(seller, held) from (
    select seller, json_agg(json_build_object('tag', tag, 'rank', r) order by amount_minor desc) held
    from c group by seller) s`) ?? {};
const listings =
  sql(
    `select json_object_agg(seller, json_build_object('floor', floor_minor, 'block', block_nanos, 'paused', paused)) from p_auction.listing`,
  ) ?? {};
const profiles =
  sql(
    `select json_object_agg(handle, json_build_object('tagline', tagline, 'avatar', avatar_key)) from p_profiles.profile`,
  ) ?? {};

const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
const money = (minor) => `$${(minor / 100).toFixed(2).replace(/\.00$/, "")}`;
const BLOCKS = new Map([
  [15 * 60e9, "15 min"],
  [30 * 60e9, "30 min"],
  [3600e9, "hour"],
  [2 * 3600e9, "2 h"],
  [4 * 3600e9, "4 h"],
  [8 * 3600e9, "day"],
  [40 * 3600e9, "week"],
  [176 * 3600e9, "month"],
]);

const OPTIONS = {
  "A1 top-2 tag chips + count": (h) => {
    const held = tags[h] ?? [];
    if (!held.length) return "";
    const shown = held
      .slice(0, 2)
      .map((t) => `<a href="/tag/${encodeURIComponent(t.tag)}">#${t.rank} ${esc(t.tag)}</a>`)
      .join("");
    const more = held.length > 2 ? `<span>+${held.length - 2}</span>` : "";
    return `<span class="row-tags">${shown}${more}</span>`;
  },
  "A2 tag count only": (h) => {
    const n = (tags[h] ?? []).length;
    return n ? `<span class="row-note">${n} tag${n === 1 ? "" : "s"}</span>` : "";
  },
  "B1 floor + block": (h) => {
    const l = listings[h];
    if (!l || l.paused) return "";
    const block = BLOCKS.get(Number(l.block)) ?? "";
    return `<span class="row-price" data-price-minor="${l.floor}">${money(l.floor)}/${block}</span>`;
  },
  "C1 tagline": (h) => {
    const t = profiles[h]?.tagline;
    return t ? `<span class="row-tagline">${esc(t)}</span>` : "";
  },
  "C2 avatar img": (h) => {
    const a = profiles[h]?.avatar;
    return a
      ? `<img class="row-avatar" src="/media/${encodeURIComponent(a)}" width="24" height="24" alt="" loading="lazy" decoding="async">`
      : "";
  },
};

const html = await (await fetch(PAGE)).text();
const rows = [...html.matchAll(/<li\s[^>]*class="board-row"[^>]*data-handle="([^"]+)"[^>]*>/g)];
const gz = (s) => gzipSync(s, { level: 9 }).length;
const br = (s) => brotliCompressSync(s).length;
const base = { raw: Buffer.byteLength(html), gz: gz(html), br: br(html) };

function augment(make) {
  // Insert each row's fragment just before that row's closing </li>.
  let out = "";
  let at = 0;
  for (const m of rows) {
    const close = html.indexOf("</li>", m.index);
    out += html.slice(at, close) + make(m[1]);
    at = close;
  }
  return out + html.slice(at);
}

console.log(`page ${PAGE} · rows ${rows.length} · sellers with tags ${Object.keys(tags).length}`);
console.log(`baseline: raw ${base.raw} B, gzip ${base.gz} B, brotli ${base.br} B`);
console.log("option | +raw B | +gzip B | +brotli B | rows with content");
const all = (h) =>
  Object.values(OPTIONS)
    .map((f) => f(h))
    .join("");
for (const [name, make] of [...Object.entries(OPTIONS), ["ALL of A1+B1+C1+C2", all]]) {
  const page = augment(make);
  const filled = rows.filter((m) => make(m[1])).length;
  console.log(
    `${name} | ${Buffer.byteLength(page) - base.raw} | ${gz(page) - base.gz} | ${br(page) - base.br} | ${filled}/${rows.length}`,
  );
}
