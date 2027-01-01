// SPDX-License-Identifier: Apache-2.0
/**
 * Production server for the built SolidStart app.
 *
 * SolidStart v2 emits a request handler, not a standalone server — v1's Nitro produced
 * `.output/server/index.mjs` and v2 does not. This is the smallest correct thing that serves it:
 * static assets from the client build, everything else through the SSR handler.
 *
 * It exists so performance can be measured against a PRODUCTION build. Measuring `vite dev` would
 * report numbers no visitor will ever experience — unminified, unbundled, with the dev client
 * attached.
 */

import { randomBytes } from "node:crypto";
import { createReadStream, existsSync, readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import { proxiesToApi } from "./api-proxy-paths.mjs";
import { canonicalSearch, filterRedirect } from "./board-filter.mjs";
import { inlineDecision, inlineStylesheets } from "./css-inline.mjs";
import app from "./dist/server/entry-server.js";
import { barePagesOn, caseFold, markdownHandle, pageAddress } from "./handle-pages.mjs";
import { canonicalOnlyOn200 } from "./head-rules.mjs";
import {
  encodeHtml,
  htmlCacheControl,
  negotiateHtmlEncoding,
  varyOnAcceptEncoding,
} from "./html-encoding.mjs";
import { originDigest } from "./origin-digest.mjs";
import { apiProxyRefusal, serverFnRefusal } from "./server-fn-guard.mjs";
import { profilePath, siteOrigin } from "./site-origin.mjs";

/**
 * Whether the bare `/{handle}` still answers as a seller's page (`EVER_NOW_BARE_HANDLE_PAGES`,
 * `./handle-pages.mjs`). Read once, at import, so a value that is neither `on` nor `off` refuses
 * the boot instead of being guessed at; the SSR route reads the same variable through the same
 * function.
 */
const BARE_PAGES = barePagesOn();

// SolidStart v2 exports an object with a web-standard `fetch` method, not a bare function.
const handler = app.fetch.bind(app);

const CLIENT = join(import.meta.dirname, "dist", "client");
const PORT = Number(process.env.PORT ?? 3000);

/**
 * Hashed CSS assets, read once and kept — they are immutable by name, so the cache can never be
 * stale within one build. `null` (cached too) for anything missing or oversized: inlining exists
 * to delete one render-blocking round trip, and a stylesheet big enough to bloat every HTML
 * response would cost more than the round trip it saves.
 *
 * **The over-budget case is SAID OUT LOUD, once per asset.** A silent `null` lets one oversized
 * stylesheet (a dev toolbar's, say) switch inlining off on every page of the site while the server
 * goes on answering 200 with correct markup, and the only evidence is a render-blocking request in
 * a Lighthouse trace nobody reads. The decision — and the
 * ceiling it is made against — live in `css-inline.mjs`, shared with `tools/check-css-inline.mjs`
 * so the gate that fails the push and the server that skips the inline cannot disagree.
 */
const cssCache = new Map();
/** Hrefs already reported as render-blocking, so the warning is once per asset, not per request. */
const renderBlockingWarned = new Set();
function cssAsset(href) {
  if (cssCache.has(href)) return cssCache.get(href);
  let css = null;
  // A `?v=…` or `#…` is part of the URL, never part of the filename. Vite's hashed assets carry
  // neither today, and resolving one literally would look for a file called `x.css?v=1`, miss,
  // and switch inlining off for that sheet — the same silent regression by a third road. Strip it
  // and let the path decide.
  const path = href.split(/[?#]/, 1)[0];
  const file = resolve(CLIENT, `.${path}`);
  if (file.startsWith(CLIENT + sep) && existsSync(file) && statSync(file).isFile()) {
    const raw = readFileSync(file, "utf8");
    const decision = inlineDecision(raw, href);
    if (decision.inline) css = raw;
    else console.warn(`CSS NOT INLINED: ${decision.reason}`);
  }
  cssCache.set(href, css);
  return css;
}

/**
 * The root-handle regime, duplicated from `src/reserved.ts` (itself a copy of
 * `crates/core/src/handle.rs::RESERVED`) — **the Rust module is the source of truth and all three
 * must move together** (D84 consequence 1). This file is plain Node and cannot import TypeScript;
 * the price of that is one deliberate copy. A name reserved there but not here would make this
 * server serve a markdown "profile" for a page URL (`/docs.md` answering as a seller), which is
 * exactly the namespace bleed the reserved table exists to prevent (pages-and-ia.md).
 * The list is all four D84 categories (routes, brand, trademarks, generic nouns).
 */
const HANDLE = /^[a-z][a-z0-9-]{2,29}$/;
const RESERVED = new Set([
  "today",
  "tags",
  "tag",
  "daily",
  "search",
  "leaderboard",
  "blog",
  "about",
  "stats",
  "hire",
  "tos",
  "privacy",
  "docs",
  "dashboard",
  "login",
  "logout",
  "claim",
  "activate",
  "pay",
  "out",
  "api",
  "mcp",
  "rt",
  "v1",
  "og",
  "badge",
  // The printable mini-poster lives at /poster/{handle}, so the first segment is a page. Reserved
  // in `src/reserved.ts` and missing from this copy and from Rust until the parity test found it.
  "poster",
  "sitemap",
  "robots",
  "admin",
  "t",
  "l",
  "assets",
  "static",
  "_build",
  // Feature 025 (market site parity): the header/footer pages, the legal set, the brand words.
  "sell",
  "buy",
  "pricing",
  "manifesto",
  "start",
  "cookies",
  "dpa",
  "subprocessors",
  "security",
  "legal",
  "terms",
  "market",
  "labs",
  "www",
  "app",
  "web",
  "help",
  "support",
  "settings",
  "account",
  "accounts",
  "profile",
  "profiles",
  "aup",
  "refunds",
  "refund",
  "imprint",
  "wallet",
  "wallets",
  "checkout",
  "billing",
  "invoice",
  "invoices",
  "receipts",
  "payouts",
  "payout",
  "auth",
  "oauth",
  "sso",
  "signin",
  "signup",
  "register",
  "verify",
  "reset",
  "session",
  "sessions",
  "sdk",
  "embed",
  "embeds",
  "widget",
  "widgets",
  "webhook",
  "webhooks",
  "graphql",
  "rpc",
  "rest",
  "ws",
  "grpc",
  "assistant",
  "chat",
  "voice",
  "agent-api",
  "new",
  "me",
  "my",
  "you",
  "us",
  "home",
  "index",
  "root",
  "public",
  "private",
  "internal",
  "notifications",
  "inbox",
  "messages",
  "feed",
  "activity",
  "explore",
  "discover",
  "browse",
  "directory",
  "categories",
  "category",
  "collections",
  "status",
  "health",
  "healthz",
  "metrics",
  "uptime",
  "ping",
  "debug",
  "test",
  "staging",
  "dev",
  "demo",
  "sandbox",
  "cdn",
  "media",
  "img",
  "image",
  "images",
  "files",
  "file",
  "download",
  "downloads",
  "upload",
  "uploads",
  "mail",
  "email",
  "smtp",
  "imap",
  "pop",
  "mx",
  "ns",
  "ns1",
  "ns2",
  "dns",
  "ftp",
  "sftp",
  "vpn",
  "proxy",
  "gateway",
  "favicon",
  "manifest",
  "service-worker",
  "well-known",
  "security-txt",
  "humans",
  "ads",
  "error",
  "errors",
  "404",
  "500",
  "offline",
  "maintenance",
  "ever-now",
  "evernow",
  "evernows",
  "evernowapp",
  "ever-now-app",
  "evernowcom",
  "ever-now-com",
  "evernowinc",
  "ever-now-inc",
  "ever-now-co",
  "evernowlabs",
  "ever-now-labs",
  "ever-now-team",
  "evernowteam",
  "ever-now-support",
  "ever-now-help",
  "ever-now-admin",
  "ever-now-official",
  "ever-now-staff",
  "ever-now-security",
  "ever-now-bot",
  "evernowbot",
  "evernowmarket",
  "ever-now-market",
  "everops",
  "ever-ops",
  // The company's own name, and its products' (D84 category 2, the brand). `/ever`
  // is the address a visitor types for Ever itself, and a product's name here reads as that
  // product: none is a seller's to claim. Reserved before anybody outside did. Handing one to
  // the company itself is a ruling and a later feature, not an edit to this list (D84 §b). The
  // un-hyphenated spellings need no line: the confusable fold strips hyphens, so `everworks` is
  // refused as a look-alike of `ever-works` at claim time.
  //
  // `ever-tech` is deliberately NOT here. It is a provider's page handle, claimed for its
  // workspace by the roster import (spec 046), and a reserved name can be claimed by nobody —
  // the import included.
  "ever",
  "ever-co",
  "ever-works",
  "ever-teams",
  "ever-pay",
  "ever-one",
  "ever-fire",
  "ever-zero",
  "ever-labs",
  "official",
  "officials",
  "staff",
  "team",
  "moderator",
  "moderators",
  "mod",
  "mods",
  "administrator",
  "administrators",
  "admins",
  "sysadmin",
  "operator",
  "operators",
  "abuse",
  "trust",
  "safety",
  "trustandsafety",
  // The dead `/quality-and-trust` slug, public and linked from the wild: unclaimable so no seller
  // inherits that traffic. Reserved in `src/reserved.ts` and missing here until the parity test.
  "quality-and-trust",
  "qualityandtrust",
  "compliance",
  "fraud",
  "risk",
  "noreply",
  "no-reply",
  "donotreply",
  "postmaster",
  "webmaster",
  "hostmaster",
  "abuse-team",
  "system",
  "systems",
  "service",
  "services",
  "bot",
  "bots",
  "daemon",
  "superuser",
  "apple",
  "google",
  "alphabet",
  "microsoft",
  "amazon",
  "aws",
  "meta",
  "facebook",
  "instagram",
  "whatsapp",
  "threads",
  "x-corp",
  "twitter",
  "tiktok",
  "bytedance",
  "netflix",
  "nvidia",
  "intel",
  "amd",
  "ibm",
  "oracle",
  "salesforce",
  "adobe",
  "tesla",
  "spacex",
  "openai",
  "anthropic",
  "deepmind",
  "huggingface",
  "stripe",
  "paypal",
  "visa",
  "mastercard",
  "amex",
  "klarna",
  "revolut",
  "wise",
  "coinbase",
  "binance",
  "github",
  "gitlab",
  "atlassian",
  "jira",
  "slack",
  "discord",
  "zoom",
  "notion",
  "figma",
  "linear",
  "vercel",
  "shopify",
  "squarespace",
  "wix",
  "wordpress",
  "cloudflare",
  "digitalocean",
  "heroku",
  "linkedin",
  "reddit",
  "pinterest",
  "snapchat",
  "twitch",
  "youtube",
  "spotify",
  "uber",
  "lyft",
  "airbnb",
  "paypalme",
  "venmo",
  "cashapp",
  "samsung",
  "sony",
  "disney",
  "nike",
  "adidas",
  "coca-cola",
  "pepsi",
  "ceo",
  "cto",
  "cfo",
  "coo",
  "cmo",
  "founder",
  "founders",
  "cofounder",
  "president",
  "director",
  "manager",
  "lawyer",
  "lawyers",
  "attorney",
  "solicitor",
  "barrister",
  "counsel",
  "legaladvice",
  "doctor",
  "doctors",
  "physician",
  "surgeon",
  "nurse",
  "dentist",
  "therapist",
  "psychologist",
  "psychiatrist",
  "accountant",
  "cpa",
  "auditor",
  "banker",
  "broker",
  "realtor",
  "agent-real-estate",
  "devs",
  "developer",
  "developers",
  "engineer",
  "engineers",
  "programmer",
  "coder",
  "hacker",
  "designer",
  "designers",
  "architect",
  "artist",
  "artists",
  "writer",
  "writers",
  "editor",
  "journalist",
  "teacher",
  "tutor",
  "professor",
  "coach",
  "mentor",
  "consultant",
  "advisor",
  "adviser",
  "expert",
  "expertise",
  "ai",
  "ml",
  "llm",
  "gpt",
  "agent",
  "agents",
  "robot",
  "automation",
  "data",
  "datascience",
  "analytics",
  "crypto",
  "blockchain",
  "web3",
  "nft",
  "defi",
  "bitcoin",
  "ethereum",
  "stablecoin",
  "startup",
  "startups",
  "vc",
  "venture",
  "investor",
  "investors",
  "angel",
  "fund",
  "funds",
  "capital",
  "marketing",
  "sales",
  "growth",
  "seo",
  "advertising",
  "pr",
  "brand",
  "branding",
  "hr",
  "recruiting",
  "recruiter",
  "talent",
  "hiring",
  "jobs",
  "job",
  "career",
  "careers",
  "finance",
  "accounting",
  "tax",
  "taxes",
  "insurance",
  "mortgage",
  "loans",
  "credit",
  "fitness",
  "trainer",
  "nutrition",
  "wellness",
  "mindfulness",
  "meditation",
  "music",
  "musician",
  "producer",
  "dj",
  "photo",
  "photography",
  "photographer",
  "video",
  "film",
  "podcast",
  "translator",
  "translation",
  "interpreter",
  "tutoring",
  "language",
  "languages",
  "time",
  "hour",
  "hours",
  "minute",
  "minutes",
  "day",
  "week",
  "month",
  "year",
  "calendar",
  "schedule",
  "booking",
  // 016 FR-074 (the profile sitemap). `/sitemap-profiles/{n}.xml` puts a new static
  // segment at the root, and the reservation-first regime says a static route enters this list
  // BEFORE it ships. `sitemap` does not cover it: handles may contain hyphens, so
  // `sitemap-profiles` is a well-formed claimable name.
  "sitemap-profiles",
  "sitemaps",
]);

/** May this name be a seller at the root? Length ≤2 restated per C2, as in `reserved.ts`. */
const isRootHandle = (name) =>
  typeof name === "string" && name.length > 2 && HANDLE.test(name) && !RESERVED.has(name);

/** Percent-decoding that cannot throw: a malformed escape is just "not a handle", never a 500. */
const decodedOr = (raw, fallback) => {
  try {
    return decodeURIComponent(raw);
  } catch {
    return fallback;
  }
};

/**
 * Nothing rendered or relayed on the main origin may be framed.
 *
 * Set this before routing so static files, redirects, API responses, SSR fallbacks and the catch
 * path all inherit the same boundary. `setHeader` is merged with later `writeHead` calls; a routed
 * response may strengthen its CSP but cannot accidentally omit the framing directive.
 */
function denyFraming(res) {
  res.setHeader("x-frame-options", "DENY");
  res.setHeader("content-security-policy", "frame-ancestors 'none'");
}

/**
 * The header the nonce travels to the SSR handler on.
 *
 * Duplicated from `src/csp.ts` because this file is plain Node and cannot import TypeScript —
 * the same deliberate copy the reserved table above carries, and **the two must move together**.
 * If they disagree, the page stamps a nonce the policy does not name and every inline script on a
 * payment page is blocked: a dark theme that flashes white, and a seller page whose structured
 * data never parses.
 */
const CSP_NONCE_HEADER = "x-ever-now-csp-nonce";

/**
 * The pages that can put a card field in front of somebody.
 *
 * The seller market is in the set even though it only mounts a payment sheet on deployments that
 * take cards — this file cannot see that setting (it lives on the API), and a policy that is
 * sometimes absent is a policy nobody can test. A stricter header on a page that turned out not
 * to need it costs nothing; the reverse is a card box with no policy at all.
 *
 * `/@{handle}` (and the bare `/{handle}`) is matched through the same reserved-name rule the
 * markdown lanes use, so `/dashboard` and `/login` — pages that hydrate, and must never host card
 * entry — stay out. Both address forms get the policy whatever `BARE_PAGES` says: a stricter header
 * on a bare address that then renders the 404 costs nothing.
 */
function isPaymentPage(pathname) {
  // Compared as strings rather than matched with a pattern: this predicate decides whether a
  // page gets a security header, and a mistyped escape in a regex fails OPEN — the page renders
  // perfectly and simply carries no policy, which is the one failure nobody would notice.
  const path = pathname.length > 1 && pathname.endsWith("/") ? pathname.slice(0, -1) : pathname;
  if (path === "/claim" || path === "/activate") return true;
  if (path === "/pay/return" || path === "/pay/trial") return true;
  const parts = path.split("/");
  if (parts.length !== 2) return false;
  const address = pageAddress(decodedOr(parts[1] ?? "", ""), true);
  return address !== null && isRootHandle(address.handle);
}

/**
 * The payment-page policy: the origin-wide framing denial, plus what a card page needs.
 *
 * **Additive, deliberately.** There is no `default-src`, so this only ever *narrows* directives
 * that were previously unset — it cannot break an image, a font or a fetch that worked a moment
 * ago on the same markup. The two directives that carry the real weight are:
 *
 * - `script-src 'self' 'nonce-…' https://js.stripe.com` — no `'unsafe-inline'`. An injected
 *   inline script on a card page is the exact attack PCI 6.4.3 is about, and this is the line
 *   that refuses it. The nonce covers the two inline scripts the document really has (the theme
 *   script and the seller page's JSON-LD; see `src/csp.ts`), and it is minted per request.
 * - `frame-src https://js.stripe.com https://hooks.stripe.com` — the card fields themselves are
 *   Stripe's iframes, and this says those two origins and nothing else may be framed here.
 *
 * `connect-src` and `img-src` are deliberately NOT set. Stripe.js talks to a set of hosts wider
 * than its documentation lists (fraud and telemetry endpoints among them), and a wrong
 * enumeration does not degrade — it stops the card box loading, on a page where that failure is
 * invisible until a buyer meets it. They belong in the same change as a run of the checkout
 * end-to-end project against real Stripe, which is where a wrong host would show up; the script
 * inventory (docs/security/payment-page-scripts.md) records that as the open item.
 */
function paymentPolicy(nonce) {
  return [
    "frame-ancestors 'none'",
    "base-uri 'none'",
    "object-src 'none'",
    `script-src 'self' 'nonce-${nonce}' https://js.stripe.com`,
    "frame-src https://js.stripe.com https://hooks.stripe.com",
    "form-action 'self' https://checkout.stripe.com",
  ].join("; ");
}

const TYPES = {
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".ico": "image/x-icon",
  ".woff2": "font/woff2",
};

/** Serves a file from the client build, or returns false if there is none. */
function serveStatic(pathname, res) {
  // normalize() first: without it, "../" in a request path escapes the client directory.
  // Reject traversal by resolving and then checking containment, rather than by pattern-matching
  // ".." out of the string — a filter is only as good as the encodings it anticipated.
  const file = resolve(CLIENT, `.${pathname}`);
  if (!file.startsWith(CLIENT + sep) || !existsSync(file) || !statSync(file).isFile()) return false;

  const type = TYPES[extname(file)] ?? "application/octet-stream";
  // Hashed build assets are immutable; anything else is revalidated.
  const immutable = file.includes("_build");
  res.writeHead(200, {
    "content-type": type,
    "cache-control": immutable
      ? "public, max-age=31536000, immutable"
      : "public, max-age=0, must-revalidate",
  });
  createReadStream(file).pipe(res);
  return true;
}

/**
 * `/robots.txt`, with its `Sitemap:` line pointing at THIS deployment.
 *
 * The policy — what is crawlable, what is not, and why — stays in `public/robots.txt`, which is
 * where it belongs and where it is read and edited. The one thing that file cannot state is the
 * host, because the sitemap protocol requires an ABSOLUTE URL there and one image serves prod,
 * stage and dev, and a hard-coded host would point the crawlers of two of them at the wrong
 * site.
 *
 * So the file is served verbatim except for that line, which is rewritten from the resolved
 * origin. A robots.txt with no `Sitemap:` line at all is still valid and still crawlable, so if
 * the static file ever loses the line this adds nothing and changes nothing — it never invents a
 * directive.
 */
function serveRobots(res) {
  const file = resolve(CLIENT, "./robots.txt");
  if (!file.startsWith(CLIENT + sep) || !existsSync(file) || !statSync(file).isFile()) return false;
  const body = readFileSync(file, "utf8").replace(
    /^Sitemap:\s*\S+$/m,
    `Sitemap: ${siteOrigin()}/sitemap.xml`,
  );
  res.writeHead(200, {
    "content-type": "text/plain; charset=utf-8",
    "cache-control": "public, max-age=0, must-revalidate",
  });
  res.end(body);
  return true;
}

/**
 * Where the API lives. `/rt/*` is proxied there rather than handled here.
 *
 * **This existed as a silent bug until a measurement caught it.** Without the proxy, `/rt/sse` fell
 * through to the SSR handler, which answered `200 text/html` — the 404 page. `EventSource` saw
 * markup instead of an event stream, fired `error`, and the patcher correctly marked the board
 * stale. Everything behaved as designed and the page was still wrong, which is exactly the class of
 * failure that only shows up when something measures the real response.
 */
const API = (process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080").replace(/\/$/, "");

/**
 * The canonical form of a tag slug, from the service that owns the rule, or `null` if it has none.
 *
 * Deliberately best-effort. An unreachable API must not turn a board page into an error: falling
 * through to SSR serves the page at the address that was asked for — a worse URL, never a broken
 * one.
 *
 * `/claims` rather than `/board` because it answers 200 with an empty row list for a tag nobody has
 * claimed, and still names the canonical slug. `/board` 404s there, which would leave every
 * unclaimed non-canonical URL un-redirected — the case a first visitor most often types.
 */
async function canonicalTag(slug) {
  try {
    const response = await fetch(`${API}/v1/tags/${encodeURIComponent(slug)}/claims?market=human`, {
      headers: { accept: "application/json" },
    });
    if (!response.ok) return null;
    const board = await response.json();
    return typeof board?.tag === "string" ? board.tag : null;
  } catch {
    return null;
  }
}

/**
 * Does anybody hold this canonical handle? The gate on the case-normalising 301 below.
 *
 * `GET /v1/handles/{handle}` is the same public read `src/server/handles.ts` uses for the third
 * state the profile page could not see, and it carries no credential because "is this name taken"
 * is a fact the available-handle 404 already says out loud.
 *
 * **`retired` counts as held** (D88). A retired handle is not free, and its canonical URL owes a
 * reason-free 410 rather than an invitation to claim it — so a mixed-case spelling must reach that
 * address rather than being left at a 404 that says the opposite.
 *
 * Swallows, deliberately, exactly as `handleState` does: this call can only decide whether to
 * IMPROVE a URL. An API that is down must cost a redirect, never a page.
 */
async function handleIsHeld(handle) {
  try {
    const response = await fetch(`${API}/v1/handles/${encodeURIComponent(handle)}`, {
      headers: { accept: "application/json" },
    });
    if (!response.ok) return false;
    const body = await response.json();
    return body?.state === "held" || body?.state === "retired";
  } catch {
    return false;
  }
}

/**
 * Streams a proxied response through without buffering.
 *
 * Buffering would defeat the point on an event stream: the whole contract of `/rt/sse` is that a
 * frame reaches the client when it is written, and a proxy that waits for the body to finish turns
 * a live stream into a request that never completes.
 */
async function proxyToApi(url, req, res) {
  // The session cookie below becomes the API's credential: a state-changing call that carries it
  // must come from this site (`apiProxyRefusal` in `server-fn-guard.mjs`).
  const refused = apiProxyRefusal(
    {
      method: req.method ?? "GET",
      secFetchSite: headerValue(req.headers["sec-fetch-site"]),
      origin: headerValue(req.headers.origin),
      hasSessionCookie: /(?:^|;\s*)ever_now_session=/.test(req.headers.cookie ?? ""),
    },
    [siteOrigin()],
  );
  if (refused) {
    res.writeHead(403, {
      "content-type": "text/plain; charset=utf-8",
      "cache-control": "no-store",
    });
    return res.end(`${refused}\n`);
  }
  const headers = { accept: req.headers.accept ?? "*/*" };
  if (req.headers["content-type"]) headers["content-type"] = req.headers["content-type"];
  // The browser credential becomes the API's header credential (the pinned session contract,
  // src/server/session.ts): the API never reads cookies, so without this hop a signed-in
  // browser's direct /v1 POSTs — bids — arrive anonymous, and the money books under a guest id
  // the buyer never sees. Authorization (agents) passes through untouched; the header whitelist
  // above means a client cannot smuggle its own x-ever-now-session past the cookie.
  const sessionCookie = /(?:^|;\s*)ever_now_session=([^;]+)/.exec(req.headers.cookie ?? "");
  if (sessionCookie) headers["x-ever-now-session"] = sessionCookie[1];
  if (req.headers.authorization) headers.authorization = req.headers.authorization;
  // Who is asking, for `/out/{id}`'s click dedupe (ruling 7a) and the checkout's per-origin
  // limit — two counters that can only ever make a number SMALLER, never grant anything, which
  // is why these two headers may cross the whitelist. The user agent goes through as sent. The
  // forwarded-for chain goes through UNCHANGED and is never seeded: the API reads the hop its
  // nearest trusted proxy wrote (`client_origin_from`, one hop by default), and that proxy is the
  // ingress, not this server — appending our own peer here would put the ingress's address in the
  // slot the visitor's belongs in and make every visitor one. With no chain at all (local, the
  // e2e stack) the API dedupes on the agent alone.
  if (req.headers["user-agent"]) headers["user-agent"] = req.headers["user-agent"];
  if (req.headers["x-forwarded-for"]) headers["x-forwarded-for"] = req.headers["x-forwarded-for"];
  // And whether the browser is asking on its own initiative: the prefetch/prerender/preview
  // declarations (`Sec-Purpose`, `Purpose`, `X-Purpose`, `X-Moz`) tell `/out/{id}` that the
  // pointer paused over a link and nobody has necessarily clicked, so it redirects and does not
  // count. Same posture as the two above — a header that can only ever make a count smaller.
  for (const name of ["sec-purpose", "purpose", "x-purpose", "x-moz"]) {
    if (req.headers[name]) headers[name] = req.headers[name];
  }

  // A bid is a small JSON body; buffering it is simpler than streaming and loses nothing. GET and
  // HEAD carry no body, and `fetch` rejects one on them.
  let body;
  if (req.method !== "GET" && req.method !== "HEAD") {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    body = Buffer.concat(chunks);
  }

  // `manual`, because a proxy RELAYS redirects, it does not take them: undici's default follows
  // a 302 server-side, which turned `/out/{id}` into "fetch the destination site and serve its
  // HTML as ours" — the redirect reached the API, was counted, and the browser never moved.
  const upstream = await fetch(`${API}${url.pathname}${url.search}`, {
    method: req.method,
    headers,
    body,
    redirect: "manual",
  });

  res.writeHead(upstream.status, Object.fromEntries(upstream.headers));
  if (!upstream.body) return res.end();

  const reader = upstream.body.getReader();
  // The client going away is the normal end of an SSE connection, not an error.
  res.on("close", () => reader.cancel().catch(() => {}));
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    res.write(value);
  }
  res.end();
}

/**
 * The agent-readable projection of a seller's market page (rulings D62/D33).
 *
 * Two triggers, deliberately both: the `.md` alias — crawlers fetch `.md` URLs
 * heavily — and content negotiation on
 * `Accept: text/markdown`, which has measured consumers. `llms.txt` is deliberately absent:
 * crawlers never probe for it (97% of published files get zero traffic).
 *
 * One projection of the same market state the HTML renders (D62: it is the SAME profile an
 * agent reads), built from the API's JSON so the two surfaces cannot drift apart.
 *
 * This function is the FETCH half only. The body it serves is built by
 * `./profile-markdown.mjs`, which is pure and therefore testable — and the projection needs to be
 * tested, because untested it drifts from the card it is supposed to mirror: raw enum spellings
 * for link types, no operator, no tagline, no grouping, no disclosure, and every duration
 * formatted as minutes, so a day rung reads "480-minute blocks".
 */
async function serveMarkdownProfile(handle, url, res) {
  // Delegated to `src/routes/api/markdown/[handle].ts`, which renders it from the SAME typed
  // loaders and the SAME `Profile`/`Market` shapes the HTML page and the JSON-LD are built
  // from (D73: one source rendered N ways, never two templates).
  //
  // This function does not fetch the API itself and compose the markdown here, in plain
  // JavaScript against no types — a third projection, shadowing the other two. That is how
  // `escrow` once came to be a fact the machine surface stated and the human page could not: the
  // field was on the wire and in this composer, and `~/server/market` had never declared it,
  // so no typed renderer could read it. A projection composed somewhere else is a projection
  // that drifts, and this one had.
  //
  // What stays HERE is routing, which is what this file owns: the `.md` alias, the
  // `Accept: text/markdown` negotiation above, the reserved-name gate, and `Vary: accept` on
  // both the positive and the negative answer — a cache that stored this response without the
  // header would serve "no time on Ever Now" to a browser asking for HTML.
  const response = await handler(
    new Request(new URL(`/api/markdown/${encodeURIComponent(handle)}`, url), {
      method: "GET",
      headers: { accept: "text/markdown" },
    }),
  );
  const markdown = await response.text();
  res.writeHead(response.status, {
    "content-type": "text/markdown; charset=utf-8",
    "cache-control": "no-store",
    vary: "accept",
    // `now.ever.co/@{handle}.md` is the canonical address for this document; the internal route is
    // not. The header is carried through rather than restated so the two spellings of one
    // document cannot disagree about which of them is indexable.
    "x-robots-tag": response.headers.get("x-robots-tag") ?? "noindex",
  });
  res.end(markdown);
}
/** A request header as one string, or `null` — Node gives `string[]` for a repeated header. */
function headerValue(value) {
  if (typeof value === "string") return value;
  return Array.isArray(value) && typeof value[0] === "string" ? value[0] : null;
}

createServer(async (req, res) => {
  denyFraming(res);
  try {
    const url = new URL(req.url ?? "/", `http://${req.headers.host ?? "localhost"}`);

    // Minted per request and used exactly twice: in the policy this response carries, and in the
    // header the SSR handler reads to stamp its two inline scripts. Both or neither — a page
    // whose nonce is missing from its own policy is a page whose theme script is silently
    // blocked, which looks like a CSS bug and is not one.
    const nonce = isPaymentPage(url.pathname) ? randomBytes(16).toString("base64") : "";
    if (nonce) res.setHeader("content-security-policy", paymentPolicy(nonce));

    // Before the static handler, and only for this one path: `public/robots.txt` is a real
    // file that would otherwise win, and the absolute URL on its `Sitemap:` line is a fact
    // about the deployment rather than about the policy.
    if (url.pathname === "/robots.txt" && serveRobots(res)) return;

    if (serveStatic(url.pathname, res)) return;

    // Before the SSR handler: the API's routes are not this app's routes, and falling through to
    // SSR would answer them with a page instead of a stream. `/v1/` is here for the bid POST —
    // money actions go to the API over HTTPS, and the SSR handler answering them with 200 + HTML
    // would be the same silent-wrong-response bug `/rt/` had.
    // `/out/` is the profile-link click-through (profiles plugin): the API counts the click and
    // answers 302. Proxied for the same reason as `/v1/` — SSR answering it with a 200 page
    // would be a redirect that never redirects and a click that never counts.
    // The list itself lives in `api-proxy-paths.mjs` — this file calls `.listen()` at module
    // scope, so nothing could import it to test the decision here. A hole in the list (a missing
    // `/mcp`, say) answers 404 with an HTML page at every public origin while the server behind it
    // would have answered.
    if (proxiesToApi(url.pathname)) return await proxyToApi(url, req, res);

    // The legacy /t/ namespace answers 301 forever — the market moved to the root
    // (pages-and-ia.md: now.ever.co/<handle> is the ruled home) and URLs in the wild (bookmarks,
    // the seeded-corpus era, agents) must not break. Curl and fetch follow redirects; a 301
    // lets crawlers transfer each URL's standing. This file owns the two markdown lanes; the
    // plain-HTML case is redirected by the route itself (`src/routes/t/[handle].tsx`), so a
    // `vite dev` run without this server redirects identically.
    //
    // A seller's page is `/@<handle>`, and the 301 lands there in one hop — never
    // on the bare address, which `EVER_NOW_BARE_HANDLE_PAGES` may already have turned into a 404.
    const legacyMd = url.pathname.match(/^\/t\/([^/]+)\.md$/);
    if (legacyMd) {
      const handle = decodedOr(legacyMd[1] ?? "", legacyMd[1] ?? "");
      res.writeHead(301, { location: `${profilePath(handle)}.md` });
      return res.end();
    }
    const legacyPage = url.pathname.match(/^\/t\/([^/]+)$/);
    if (legacyPage && /\btext\/markdown\b/.test(req.headers.accept ?? "")) {
      // The client re-sends its Accept header at the new location and gets markdown there.
      const handle = decodedOr(legacyPage[1] ?? "", legacyPage[1] ?? "");
      res.writeHead(301, { location: profilePath(handle), vary: "accept" });
      return res.end();
    }

    // One tag, one URL. A board reachable as `/tag/Marketing`, `/tag/marketing` and
    // `/tag/--marketing--` splits its search authority across three addresses that are all meant
    // to be the same page.
    //
    // It lives HERE rather than only in the route because a redirect thrown through a
    // `query`/`preload` is flattened to 302 by the router on the server — the same finding
    // `src/routes/t/[handle].tsx` records, and 302 is precisely the status that does NOT
    // consolidate authority, which is the entire point. The route keeps its own redirect so a
    // `vite dev` run without this server still redirects (at 302); production gets the 301.
    //
    // The regex is a cheap pre-filter, NOT a second copy of the canonicalisation rule. It decides
    // only whether to ASK — a slug already in canonical shape cannot need a redirect, and that is
    // the overwhelming majority of requests to the busiest page in the product. The authoritative
    // answer comes from the API, which owns the rule in one language. Being wrong here costs one
    // extra request; it can never produce a wrong redirect.
    const tagPage = url.pathname.match(/^\/tag\/([^/]+)\/?$/);
    if (tagPage && !/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(decodedOr(tagPage[1], tagPage[1]))) {
      const canonical = await canonicalTag(decodedOr(tagPage[1], tagPage[1]));
      // `null` = the API refused it, so there is no canonical address to send anyone to. Falls
      // through to SSR, which renders its own honest 404 for a tag that cannot exist.
      if (canonical && canonical !== decodedOr(tagPage[1], tagPage[1])) {
        // The board filter rides along already canonical (spec 036 FR-002), so a hand-typed
        // `/tag/Rust?run=Operated` is one hop to the canonical URL, not this 301 and a 308.
        const query = canonicalSearch(url.search ?? "") ?? url.search ?? "";
        res.writeHead(301, { location: `/tag/${encodeURIComponent(canonical)}${query}` });
        return res.end();
      }
    }

    // One filtered view, one URL (spec 036 FR-002): a board filter that is valid but not spelled
    // canonically — case, `www.`, order, an empty facet left by a form submitted with no
    // JavaScript — is ONE `308` to the URL that is, before anything renders. Here rather than in
    // the routes for the tag lane's reason above: a redirect thrown through a route's `query` is
    // flattened to 302, and the route's own redirect is only the `vite dev` fallback. Both ask
    // `board-filter.mjs`, the reading the routes read the filter with, so the two cannot disagree
    // about which URL is canonical; a value that reading refuses is not redirected, and renders
    // the API's sentence instead. `filterRedirect` holds the whole decision — which paths are a
    // board's (`/`, `/today`, `/tag/{slug}`, each with or without its trailing slash) and where
    // each goes — so it is unit-tested rather than only reachable through this server.
    const filtered = filterRedirect(url.pathname, url.search ?? "");
    if (filtered !== null) {
      res.writeHead(308, { location: filtered });
      return res.end();
    }

    // ONE seller, ONE URL — the handle half of the rule the tag lane above already keeps.
    //
    // `HANDLE` is lowercase by construction (spec 018 FR-016: lowercase ASCII, 3–30, starts with
    // a letter, single internal hyphens), so `/Wren-Halliday-4c` is not a handle. `reserved.ts`
    // therefore classified every mixed-case spelling as RESERVED and the root route answered a
    // 404 — and not a neutral one. The available-handle 404 says "@Wren-Halliday-4c is
    // available", so a visitor who typed a capital, or followed a link from a mail client that
    // title-cased it, or read the name off a business card, was told the seller's name was free
    // while the seller's page sat one byte away. Search engines saw the same thing.
    //
    // FR-017 rules it exactly: a valid non-canonical spelling issues ONE server-side 301 to the
    // canonical root URL. So: lowercase it, and if THAT is a handle this product would serve,
    // send them there permanently.
    //
    // Three deliberate properties, each of which is a way this could have gone wrong:
    //
    //  - **Only for a name somebody HOLDS**, which is FR-017's own wording and not a detail. A
    //    mixed-case name nobody holds keeps its existing honest 404 — `/UPPER` is pinned at 404
    //    by `root-handles.spec.ts` and stays there — because redirecting it would send a visitor
    //    on a hop to reach the same refusal. The string filter runs FIRST and rejects everything
    //    that could not be a handle anyway, so FR-019's "a reserved or malformed root path must
    //    not query the profile API" holds: `/x`, `/-bad--`, `/x%20y` and `/ADMIN` ask nothing.
    //    Stated plainly because it is the cost: a mixed-case path whose lowercase form IS a
    //    well-formed name — `/UPPER` — does spend one bounded `/v1/handles` read before its 404.
    //    That read carries no credential, touches no profile, and can only ever tell the caller
    //    what the available-handle 404 says out loud anyway. It is the same trade the tag lane
    //    above already makes and documents.
    //  - **Loop-free by construction.** The target is canonical, so it cannot match this branch
    //    a second time; the guard on `lower !== raw` makes that explicit rather than implied.
    //  - **An unreachable API falls through rather than throwing**, for the same reason
    //    `handleState` swallows: the worst this branch may do on a bad day is fail to improve a
    //    URL, never break a page that would otherwise have rendered.
    //
    // The query string rides along, exactly as it does for a tag.
    //
    // A seller's page is `/@<handle>`, so `/@Wren` folds to `/@wren` — the form asked
    // for is the form answered. The bare `/Wren` folds to `/wren` only while the bare pages answer
    // (`EVER_NOW_BARE_HANDLE_PAGES`); with them off it gets no redirect of any kind and falls
    // through to the app's 404. The decision is `caseFold` in `handle-pages.mjs`, unit-tested
    // there; only the held-check and the write are here.
    const folded = caseFold(url.pathname, BARE_PAGES, isRootHandle);
    if (folded && (await handleIsHeld(folded.handle))) {
      res.writeHead(301, {
        location: `${folded.location}${url.search ?? ""}`,
        vary: "accept",
      });
      return res.end();
    }

    // Agent-readable projections: /@{handle}.md, and Accept: text/markdown on the page
    // URL itself. Both reach the same projection, and the bare spellings reach it too while the
    // bare pages answer. Root namespace only — a reserved name is a page, never a profile
    // (`/docs.md`, or `/today` negotiated as markdown, falls through to SSR), and a malformed name
    // falls through to the app's honest 404. The decision is `markdownHandle` in
    // `handle-pages.mjs`, unit-tested there for both switch positions.
    const markdownFor = markdownHandle(url.pathname, req.headers.accept, BARE_PAGES, isRootHandle);
    if (markdownFor !== null) return await serveMarkdownProfile(markdownFor, url, res);

    // A server function runs only for a call this site's own page made (`server-fn-guard.mjs`):
    // SolidStart would otherwise run one for a link opened as a GET, which a `SameSite=Lax`
    // session cookie rides along on.
    const refused = serverFnRefusal(
      {
        method: req.method ?? "GET",
        pathname: url.pathname,
        secFetchSite: headerValue(req.headers["sec-fetch-site"]),
        origin: headerValue(req.headers.origin),
        serverId: headerValue(req.headers["x-server-id"]),
      },
      [siteOrigin()],
    );
    if (refused) {
      res.writeHead(403, {
        "content-type": "text/plain; charset=utf-8",
        "cache-control": "no-store",
      });
      return res.end(`${refused}\n`);
    }

    // The BODY must ride along: without it every server-function POST (login form, dashboard
    // mutations) arrives empty behind this server while working under `vite dev` — found by
    // source-reading during the login build, not by a failure, which is exactly why it is
    // called out here. `duplex: "half"` is what undici requires for a streamed request body.
    const body = req.method === "GET" || req.method === "HEAD" ? undefined : req;
    // The nonce is spread in LAST, so a client that sent its own `x-ever-now-csp-nonce` header
    // cannot have it rendered into the page: the only value that reaches the markup is the one
    // that is also in the policy on this very response.
    const response = await handler(
      new Request(url, {
        method: req.method,
        headers: nonce ? { ...req.headers, [CSP_NONCE_HEADER]: nonce } : req.headers,
        body,
        duplex: "half",
      }),
    );
    const contentType = response.headers.get("content-type") ?? "";
    if (contentType.startsWith("text/html") && response.body) {
      // HTML is buffered and its stylesheets are INLINED. The whole CSS set is ~10 KB while the
      // <link> that fetches it costs a full simulated-RTT chain before first paint — the
      // measurement matrix priced that at the difference between 97 and the ≥98 gate on every
      // board-shaped mobile page, after all other causes were fixed. Buffering costs nothing
      // real here: every public page renders with deferStream, so the body was already complete
      // before the first byte left the handler.
      const html = await response.text();
      const headers = Object.fromEntries(response.headers);
      delete headers["content-length"]; // the body is about to change size
      // The matcher lives in `css-inline.mjs` and is attribute-order- and quote-agnostic. The
      // regex that demands `href` before `rel` and double quotes would rely on what, both
      // of which are properties of today's Vite output rather than of HTML — and when a bundler
      // upgrade reorders them, a pattern like that matches nothing, every page goes back to a
      // render-blocking request, and no gate notices because the file on disk is still small.
      const result = inlineStylesheets(html, cssAsset);
      let out = result.html;
      // Anything still render-blocking after that is either over the ceiling (already said out
      // loud, once, by `cssAsset`) or a shape the matcher failed to recognise — the silent case,
      // and the one worth a noisy line. Once per href, not once per request.
      for (const href of result.left) {
        if (renderBlockingWarned.has(href)) continue;
        renderBlockingWarned.add(href);
        console.warn(
          `RENDER-BLOCKING STYLESHEET SURVIVED: ${href} — it was not inlined and first paint on ` +
            "every page that loads it now waits for a round trip. If the sheet is over the " +
            "ceiling the reason is logged above; otherwise inlineStylesheets() did not recognise " +
            "the tag, which is a bug in apps/web/css-inline.mjs.",
        );
      }
      // A page that ships no hydration entry point can never hydrate — yet the framework still
      // serializes its resource data ($R blobs, the _$HY bootstrap) and emits modulepreloads
      // for chunks nothing will execute. On the runtime-free pages that is 10–15 KB of dead
      // payload per response, and document bytes are exactly what prices mobile first paint
      // (the measurement matrix put every board page at 97 on this alone). The discriminator
      // is the entry-client script tag itself: present → a hydrating page, everything stays.
      // JSON-LD (type="application/ld+json") and the inline theme script never match these
      // patterns and survive untouched.
      if (!/<script type="module"[^>]*entry-client/.test(out)) {
        out = out
          .replace(/<script>window\._\$HY[\s\S]*?<\/script>/g, "")
          .replace(/<script>self\.\$R[\s\S]*?<\/script>/g, "")
          .replace(/<link href="\/_build\/assets\/[^"]+\.js" rel="modulepreload"[^>]*>/g, "");
      }
      // FR-028's second half, applied where the status is actually known: a redirect, a 404, a
      // 410 or a 500 publishes NO canonical. A route registers its head tags as it renders, so a
      // page whose canonical sits outside its async boundary — `/` and `/tags` — had already
      // declared one by the time its loader threw, and the error boundary cannot un-declare it.
      // Without this line a 500 on the domain root ships
      // `<link rel="canonical" href="https://now.ever.co/">`, telling a crawler that the outage
      // page is the canonical version of the product's front door. See `head-rules.mjs`.
      out = canonicalOnlyOn200(out, response.status);
      // Encoded last, so every rewrite above sees the real document. Self-host has no proxy in
      // front to do this, and the mobile gate prices the bytes in 150 ms slow-start steps: the
      // raw documents put every public page one step from failing and `/tags` past it. See
      // `html-encoding.mjs`.
      const encoding = negotiateHtmlEncoding(req.headers["accept-encoding"]);
      const payload = encodeHtml(out, encoding);
      if (encoding) headers["content-encoding"] = encoding;
      headers.vary = varyOnAcceptEncoding(headers.vary);
      // An error page is never kept by a cache in front: see `html-encoding.mjs`.
      const cacheControl = htmlCacheControl(response.status, headers["cache-control"]);
      if (cacheControl) headers["cache-control"] = cacheControl;
      headers["content-length"] = String(payload.length);
      res.writeHead(response.status, headers);
      res.end(payload);
    } else {
      res.writeHead(response.status, Object.fromEntries(response.headers));
      if (response.body) {
        const reader = response.body.getReader();
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          res.write(value);
        }
      }
      res.end();
    }
  } catch (error) {
    // A 500 with the reason logged, never a hang: a request that never answers is worse to
    // diagnose than one that fails.
    console.error("request failed:", error);
    res.writeHead(500, { "content-type": "text/plain" });
    res.end("internal error");
  }
}).listen(PORT, () => {
  console.log(`web on http://127.0.0.1:${PORT}`);
  // The public origin and FR-078's configuration digest, printed once, beside the same two values
  // the API and the worker print at their own boot. A web pod serving now-dev canonicals next to
  // an API minting now-stage magic links is an entirely plausible misconfiguration, and three log
  // lines carrying the same sixteen characters is how an operator rules it out in one glance.
  // `siteOrigin()` throws on a malformed EVER_NOW_WEB_URL at import, long before this runs.
  const origin = siteOrigin();
  console.log(`public origin ${origin} digest=${originDigest(origin)}`);
});
