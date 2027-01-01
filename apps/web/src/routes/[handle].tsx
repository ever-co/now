// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { createMemo, Show } from "solid-js";

import "~/checkout/checkout.css";
import type { CheckoutPanel } from "~/checkout/view";
import { cspNonce } from "~/csp";
import { barePagesOn, pageHandleIn } from "~/handle-pages";
import { jsonScriptText } from "~/json-script";
import { anyNoPurchaseReason, anyOffersPurchase, renderMarket } from "~/market/view";
import { profileJsonLd } from "~/profile/jsonld";
import { sellerKind } from "~/profile/kind";
import {
  type ProfileMetaInput,
  profileDescription,
  profileOgTitle,
  profileTitle,
  profileTitleNoMarket,
} from "~/profile/meta";
import { type Profile, type ProfileBlocks, profileBlocks, trialLine } from "~/profile/view";
import { providerDescription, providerTitle, renderProvider } from "~/provider/view";
import { isReservedHandle } from "~/reserved";
import type { AnyMarket } from "~/server/market";

import "./profile.css";
import "../provider/sellers.css";
import { SharePanel } from "~/share-panel";
import { profilePath, siteHost, siteUrl } from "~/site-origin";
import NotFound from "./[...notfound]";

/**
 * A seller's market: the auction / buy-now surface at `now.ever.co/{handle}` — the ROOT, because the
 * profile is the centre of gravity (pages-and-ia.md, IA principle 1) and every board card, OG card
 * and search result resolves here. The old `/t/{handle}` namespace answers 301 forever.
 *
 * The page's address is `now.ever.co/@{handle}` (`profilePath`), and this
 * route serves it — the router hands it `@wren` as the param, and `pageHandle` below strips the
 * `@`. The bare `/{handle}` renders the identical page while `EVER_NOW_BARE_HANDLE_PAGES` is on
 * (the default) and the plain 404 below when it is `off`; never a redirect. Every canonical, OG
 * URL and alternate this page writes names the `@` form whichever address was asked for.
 *
 * Being a root catch-all makes this route the enforcement point of the namespace regime
 * (via `~/reserved`): static routes match first in the file router, then this route
 * accepts only names that pass the handle shape and the reserved table, and everything else is an
 * honest 404 **without touching the API** — `/dashboard` is a page that does not exist yet, not a
 * seller to look up, and a route-shaped probe must not generate upstream traffic.
 *
 * This page is where money is committed, so it holds the strictest of the product's rules:
 *
 *  - **The concrete slot datetime is shown before any purchase control** (D36).
 *    A market payload without a slot renders no bid button — the renderer enforces it and the
 *    tests hold it with an absence assertion and its control.
 *  - **The hard cap on soft-close extension is disclosed** ("no later than …", spec 003 US4.2) —
 *    an undisclosed cap is a sniping window.
 *  - **Money never rides the stream.** The page subscribes to `seller/{handle}` for the committed
 *    consequences (leader changed, slot won); the bid itself is an idempotent HTTPS POST.
 *
 * Like the board, the route is server-rendered complete and runtime-free (see
 * `routes-runtime.ts`): the markup comes from `~/market/view` — a pure renderer the tests exercise
 * against fixture JSON, embedded here via `innerHTML` because nothing ever hydrates it — and the
 * page's one control, the bid form, is operated by the plain `/market.js` script, which also does
 * the live patching. The framework runtime would add ~30 KB to re-derive markup the server just
 * derived; the form does not need a component tree, it needs an event listener.
 */

const loadMarket = query(async (handle: string) => {
  "use server";
  const { marketForSeller } = await import("~/server/market");
  return marketForSeller(handle);
}, "market");

const loadProfile = query(async (handle: string) => {
  "use server";
  const { profileForSeller } = await import("~/server/profile");
  return profileForSeller(handle);
}, "profile");

/**
 * Whether anybody HOLDS this name — the third state, and the one the page could not see.
 *
 * A market and a card are the two things a seller MAKES. A handle is the thing they are given, and
 * it is written by `POST /v1/handles/claim` into `account.handle` alone. So an account that has
 * claimed a name and saved nothing else is invisible to both reads above, and the page concluded
 * that nobody held the name — while the dashboard was telling that same seller their handle was
 * done and to share `now.ever.co/{handle}`. See `~/server/handles`.
 */
/**
 * The seller's share kit — link, intents, QR, badge, poster and moment card — for the panel.
 *
 * One read of `GET /v1/profiles/{handle}/share-kit`, the value the MCP tool `get_share_kit` also
 * returns, so the panel and an agent cannot be offered different links. The QR inside it is
 * drawn by the Rust share plugin and inlined, so the panel still makes no request, and the moment
 * card is named only where the card route would serve it. Failure is `null`, and the panel is
 * then absent rather than composed a second way: a panel built from another source is exactly
 * how the two would drift. See `~/server/share`.
 */
const loadShareKit = query(async (handle: string) => {
  "use server";
  const { shareKit } = await import("~/server/share");
  return shareKit(handle);
}, "share-kit");

/**
 * The provider's page at this handle, when the handle is a provider's (spec 046).
 *
 * A seller workspace may hold a handle of its own, in the sellers' handle space, and list its
 * sellers there. Such a handle has no card and no market — it is not a seller — so the two reads
 * above answer `null` and `loadHandleState` answers "held". This is the read that tells that page
 * from the quiet "handle claimed" one. `null` for every other handle.
 *
 * Asked ONLY when the handle has neither a market nor a card. A seller's page is the common case
 * by orders of magnitude, and a provider lookup on every one of its views would be a request made
 * to learn nothing: who lists a seller is already on the seller's own projection
 * (`profile.provider`). The two reads it waits on are this route's own, by their query keys, so
 * within a request they are the same two calls the page makes anyway.
 *
 * A failed read throws (`~/server/provider`): the page is then in its unreachable state, not a
 * 200 placeholder at a provider's address.
 */
const loadProvider = query(async (handle: string) => {
  "use server";
  const [market, profile] = await Promise.all([loadMarket(handle), loadProfile(handle)]);
  if (market !== null || profile !== null) return null;
  const { providerFor } = await import("~/server/provider");
  return providerFor(handle);
}, "provider");

const loadHandleState = query(async (handle: string) => {
  "use server";
  const { handleState } = await import("~/server/handles");
  return handleState(handle);
}, "handle-state");

/**
 * How this deployment takes money, and whether a session stands behind this request.
 *
 * Asked on the server, once, for the same reason the shell asks about the session there: the page
 * is runtime-free, so anything the markup depends on has to be decided before the HTML flushes.
 * The posture comes from the API rather than from this process's environment — only the API knows
 * whether `POST /v1/checkout/intents` will be accepted, and a page that guessed wrong would put a
 * buyer in front of a control that answers `402` (see ~/server/checkout).
 *
 * Only booleans and the legal versions cross the wire. The account's id and address stay on the
 * server: this markup is serialized into a public page.
 */
const loadCheckout = query(async () => {
  "use server";
  const { checkoutPosture } = await import("~/server/checkout");
  const { currentAccount } = await import("~/server/session");
  const [posture, account] = await Promise.all([checkoutPosture(), currentAccount()]);
  return {
    element: posture.element,
    tos: posture.tos,
    privacy: posture.privacy,
    signedIn: account !== null,
  };
}, "checkout-bid");

/**
 * Whether the bare `/{handle}` still answers as a seller's page (`EVER_NOW_BARE_HANDLE_PAGES`,
 * `~/handle-pages`) — the same function `serve.mjs` reads the same variable with. On the server it
 * is this deployment's setting; in a browser there is no environment and it is the default, which
 * can only matter for a client-side navigation to a bare address, and no link this site writes is
 * one.
 */
const BARE_PAGES = barePagesOn();

/**
 * The seller a route param names, or `null` for an address that is not a seller's page.
 *
 * `@wren` is `wren`; a bare `wren` is `wren` only while the bare pages answer. Whatever is left
 * must then pass the handle shape and the reserved table — `/@dashboard` is no more a seller than
 * `/dashboard` is. Decided from the string alone, so a refused address never reaches the API.
 */
function pageHandle(param: string): string | null {
  // The router hands over the segment still percent-encoded; `pageHandleIn` decodes it once, the
  // way `serve.mjs` does, so `/%40wren` is the page `/@wren` is and not a 404 beside a 200 twin.
  return pageHandleIn(param, BARE_PAGES, isSellerName);
}

const isSellerName = (name: string) => !isReservedHandle(name);

/**
 * A bare address that names a seller only while the bare pages answer. With them off it is not an
 * address at all, so it gets the site's ordinary 404 ("This page does not exist", the catch-all's
 * page) — not this route's 404, which would tell a reader typing a perfectly valid name that
 * handles are 3–30 characters. `@` addresses and malformed names are never this.
 */
function bareAddressGone(param: string): boolean {
  return (
    !BARE_PAGES &&
    pageHandleIn(param, false, isSellerName) === null &&
    pageHandleIn(param, true, isSellerName) !== null
  );
}

export const route = {
  // Reserved or malformed names never preload: the 404 branch is decided from the string alone,
  // and fetching first would turn every typo into an API round-trip.
  preload: ({ params }) => {
    const handle = pageHandle(params.handle ?? "");
    if (handle !== null) {
      void loadMarket(handle);
      void loadProfile(handle);
      void loadHandleState(handle);
      void loadProvider(handle);
      void loadCheckout();
    }
  },
} satisfies RouteDefinition;

/**
 * The honest dead end for a name that cannot be a seller.
 *
 * SolidStart has no file-convention 404 page in this app; `HttpStatusCode` is the framework's
 * mechanism for a route that renders but must not answer 200 — the status is set on the response
 * during SSR, so crawlers and agents see a real 404, not a soft one (a 200 "not found" page would
 * get indexed and would poison the root namespace with junk URLs).
 */

/**
 * What the meta layer knows about this seller: the card when there is one, the handle when there
 * is not.
 *
 * The market payload carries `seller`, which is the HANDLE — the address, not the name. The card
 * carries the name, the kind, the tagline and the bio. A page can have the market and no card
 * (a seller listing time before writing anything), so the fallback is not a defensive nicety: it
 * is the state a brand-new seller is in for as long as it takes them to fill the form, and their
 * page has to be correct throughout it.
 */
function metaOf(
  handle: string,
  card: Profile | null | undefined,
  market: AnyMarket | null | undefined,
): ProfileMetaInput {
  // The KIND is resolved from both halves even when there is no card, because the meta layer
  // uses it for the possessive pronoun: `possessive(undefined)` is "their", and "buy their time"
  // under a title for a piece of software is the same defect as a `Person` in the JSON-LD, in
  // the one line that reaches every search result and every pasted link (D54, D62).
  const kind = sellerKind({ profile: card ?? null, market: market ?? null });
  if (!card) return kind ? { handle, kind } : { handle };
  return {
    handle: card.handle,
    display_name: card.display_name,
    kind: kind ?? card.kind,
    tagline: card.tagline,
    bio: card.bio,
  };
}

function NothingHere() {
  return (
    /*
      The prose rhythm the /404 and /500 surfaces already have. These two branches
      render inside `main.market-page`, which carries none of `.page-prose`'s vertical spacing —
      so the h1 sat crammed against the top of the canvas and the two paragraphs ran together as
      one block. `.market-404` is that rhythm without `.page-prose`'s own page padding and
      max-width, which would have nested a second page inside this one.
    */
    <div class="market-404">
      <HttpStatusCode code={404} />
      <Title>Nothing lives at this address · Ever Now</Title>
      {/* The kicker names the status before the heading does, exactly as /404 and /500 do. */}
      <p class="kicker">Error 404</p>
      <h1>Nothing lives at this address</h1>
      <p>
        Seller handles are 3–30 characters: a lowercase letter first, then lowercase letters, digits
        or hyphens. Reserved words are pages, never sellers.
      </p>
      <p>
        <a href="/today">Back to the board</a>
      </p>
    </div>
  );
}

export default function SellerMarket(props: { params: { handle: string } }) {
  // A derived signal, not a one-time check: soft navigation can hand this same component instance
  // a new param, and the verdict must follow it. `handle()` is the seller with the `@` stripped,
  // `""` for an address that is no seller's page (and then `reserved()` holds).
  const handle = () => pageHandle(props.params.handle ?? "") ?? "";
  const reserved = () => pageHandle(props.params.handle ?? "") === null;

  // `deferStream` for the same two crawler reasons as the board: rows in the real body, title
  // resolved before `</head>` is flushed. This page's distribution is links and search alike.
  // The reserved gate lives INSIDE the fetcher so a rejected name resolves locally — no server
  // function call, no upstream fetch — while staying reactive to param changes.
  const market = createAsync(async () => (reserved() ? null : loadMarket(handle())), {
    deferStream: true,
  });

  // The identity card (D45) — independent of the market on purpose: a seller can have a card and
  // no listing (claimed the handle, wrote the profile, sells nothing yet), and the whole seeded
  // corpus is the opposite. Either half renders alone.
  const profile = createAsync(async () => (reserved() ? null : loadProfile(handle())), {
    deferStream: true,
  });

  /**
   * Who, if anybody, HOLDS this name — the third fact, alongside the market and the card.
   *
   * `deferStream` like its two siblings, and for the sharper version of their reason: this one
   * decides the STATUS. A 404 set after the head has flushed is a 404 nobody receives, and the
   * whole point of this read is to stop serving one for a name that is taken.
   *
   * A reserved name resolves locally to "available" without a round trip, exactly as the two reads
   * above resolve to `null`: `/dashboard` is a page, not a seller, and the branch below never sees
   * it — `NothingHere` claims reserved names before any of this is consulted.
   */
  const handleState = createAsync(
    async () => (reserved() ? ("available" as const) : loadHandleState(handle())),
    { deferStream: true },
  );

  /**
   * The provider whose page this is, or `null` (spec 046). `deferStream` for its siblings' reason:
   * it decides which page this address is, and the title with it.
   */
  const provider = createAsync(async () => (reserved() ? null : loadProvider(handle())), {
    deferStream: true,
  });

  /**
   * The provider read has ANSWERED, and the answer is no. While it is still on its way `provider()`
   * is `undefined`, and a branch rendered for that moment leaves its head tags behind when the
   * provider's page replaces it: `@solidjs/meta` adds a `robots` tag on the server and never takes
   * one back, so a provider's page was sent with the claimed page's `noindex`.
   */
  const noProvider = () => provider() === null;

  /**
   * The QR for this page, resolved server-side so the panel's markup is whole in the first byte.
   *
   * `deferStream`, like its three siblings, and the reason is not politeness — it is that this
   * page ships no hydration runtime. Without it the document streams in two pieces: the shell
   * first, the market and the panel in a later chunk that only a framework runtime could patch
   * in. Measured: nineteen e2e tests went red looking for `[data-market]`, `.market-handle` and
   * `.profile-links a` on a page whose whole body had gone missing. A route that is complete in
   * the first byte is not a performance preference here, it is the rendering model.
   */
  const shareKit = createAsync(async () => (reserved() ? null : loadShareKit(handle())), {
    deferStream: true,
  });

  /**
   * The seller as a PERSON (or an agent), for the document's own metadata.
   *
   * The page body has rendered the name and the kind chip since the identity card landed, but the
   * <title>, the description and the og:title were still built from the raw handle — so every
   * browser tab, every search result and every social preview of every seller identified them by
   * their slug, on a page whose whole job is to rank for their name. "their" was applied to
   * software as well, on a product that sells the time of humans AND agents and marks the
   * difference everywhere else.
   *
   * The handle stays in the title beside the name: a handle search must still land here, and the
   * name alone is not unique.
   */
  /**
   * The card as the meta layer reads it — one accessor, three consumers.
   *
   * Two branches fixed this defect at once and each grew its own `sellerName` / `possessive` /
   * `shortBio` triple here. Keeping both would have left the page with two answers to "what does
   * this seller call themselves", which is the same class of bug as the one being fixed. The
   * rules live in `~/profile/meta` instead — the name-and-handle pairing, the pronoun, the
   * tagline-then-bio ladder and the two length budgets — where vitest holds them and where the
   * markdown twin and any future surface can read the same ones.
   */
  const meta = () => metaOf(handle(), profile(), market());

  /**
   * The card as the page's blocks, or `null` with no card.
   *
   * The page reads top to bottom as distinct, labelled blocks — who (the identity header, holding
   * the page's one h1), About, Buy time (the market), Ranked on, Track record, Share — and the
   * market sits in the middle of the card's blocks rather than under all of them, so the card
   * arrives as parts. The pause mark in the header follows the market as well as the card: a
   * paused market under a header that did not say so would be the page disagreeing with itself
   * (D43).
   */
  const blocks = createMemo((): ProfileBlocks | null => {
    const card = profile();
    if (!card) return null;
    const live = market();
    const paused = live ? live.mode === "paused" || live.paused === true : false;
    // One D35 one-liner per page: the market panel carries it under the rate when there is a
    // market, so About carries it only when there is not. `listing` is the same fact for the
    // header's "Hire" (every kind, spec 038 FR-001): a link to the buy block exactly when the
    // panel under it renders a purchase control — the panel's own predicate, `offersPurchase` —
    // and otherwise text beside the panel's own reason (`noPurchaseReason`): no market, a paused
    // one, or one with no slot to commit to (an operator-slot profile with no free window). A pause asked for during an open auction still offers that round (D43 rule 1), so
    // "Hire" stays a link there while the mark above says paused.
    const reason = live == null ? null : anyNoPurchaseReason(live);
    const listing =
      live == null
        ? "none"
        : anyOffersPurchase(live)
          ? "live"
          : live.mode === "paused"
            ? "paused"
            : "no-slot";
    return profileBlocks(card, new Date(), {
      paused,
      roundOpen: live?.mode === "auction",
      disclosure: live == null,
      listing,
      ...(reason ? { hireReason: reason } : {}),
      ...(live?.trial ? { trial: live.trial } : {}),
    });
  });
  /** The blocks above "Buy time" (who, a team's members, About) and below it (Experience, Ranked
   * on, Track record) — `""` when there are none, so no empty wrapper renders. Experience opens
   * the lower half: it is the provider's record a buyer checks the seller against, beside the two
   * blocks of record Ever Now keeps, rather than twenty engagements between a reader and the price. */
  const upper = () => {
    const parts = blocks();
    return parts ? [parts.identity, parts.members, parts.about].filter(Boolean).join("\n") : "";
  };
  const lower = () => {
    const parts = blocks();
    return parts ? [parts.experience, parts.ranks, parts.track].filter(Boolean).join("\n") : "";
  };

  // Resolved before the markup is built, because the markup differs: in element mode the bid
  // form opens a payment sheet instead of POSTing the direct lane, and the sheet is part of the
  // string this page renders. `null` — the direct lane — is today's behaviour byte for byte,
  // which is what keeps every existing bid e2e holding.
  const checkout = createAsync(() => loadCheckout(), { deferStream: true });
  const panel = (): CheckoutPanel | null => {
    const posture = checkout();
    if (!posture?.element) return null;
    return {
      kind: "bid",
      tos: posture.tos,
      privacy: posture.privacy,
      signedIn: posture.signedIn,
      // Opened by "Place bid". Most visitors to a seller page are reading it, not buying.
      hidden: true,
    };
  };

  return (
    <Show when={!bareAddressGone(props.params.handle ?? "")} fallback={<NotFound />}>
      <main class="market-page">
        <Show when={!reserved()} fallback={<NothingHere />}>
          {/*
          ONE canonical for the whole 200 surface, and deliberately not one per branch.

          The card-without-a-market and the market are separate `Show`s that name the same URL, so
          a render where both conditions hold — the market resolving after the profile, which is a
          timing question rather than a logical one — would leave TWO canonical links in the
          document. `@solidjs/meta` accumulates; it does not de-duplicate. The race depends on the
          environment, so a local run or a real browser may never reproduce it.

          It hangs off `market() || profile()` because that is the real predicate: this handle is a
          page somebody may link to. The 404 arm below is excluded on purpose — canonicalising a
          404 tells a crawler to index the name we just said nobody holds.

          The href comes from the resolved payload rather than from the route param, so it carries
          whatever normalisation the server applied: a visitor arriving at a differently-cased
          handle must be canonicalised to the one form, not to the one they typed. The same holds
          for the address form: the bare `/{handle}`, while it answers, names `/@{handle}` here.
        */}
          <Show when={market() ?? profile()}>
            <Link
              rel="canonical"
              href={siteUrl(profilePath(market()?.seller ?? profile()?.handle ?? handle()))}
            />
          </Show>
          {/*
          JSON-LD, from the SAME projection the card and the market panel render (D73).

          The ruling ships it at launch for classical ranking, not because an LLM reads it — the
          one rigorous study found no citation lift — and its operative sentence is the one this
          placement obeys: it comes from the same `PublicProfile` projection as HTML, Markdown,
          MCP and REST, and **a new field cannot land in HTML alone**.

          It is not inside the market branch, built from the market payload only: there a seller
          with a card and no listing — a real, ordinary 200 page — would emit no
          structured data at all, and the data it did emit would describe the provider as a `Person`
          named by their slug while the markdown projection carried their name, kind, bio and
          links. Same profile, two surfaces, different content.

          The predicate is the same one the canonical uses, and for the same reason: this handle
          is a page somebody may link to. The 404 arm is excluded — `profileJsonLd` returns null
          there too, so the absence is stated in both places rather than trusted to one.
        */}
          {/*
          The nonce is not decoration: this page sets a `script-src` when it is taking card
          payments, and a browser evaluates `application/ld+json` against it like any other
          inline script — Google's structured-data guidance says the same. Without it the
          markup would be dropped on exactly the pages that most need to be indexed.

          The nonce and this position go together: without the nonce, structured data no crawler
          sees on a paying seller page; inside the market branch, structured data missing from
          every seller who has a card and no listing.
        */}
          <Show
            when={profileJsonLd({
              handle: handle(),
              profile: profile() ?? null,
              market: market() ?? null,
            })}
          >
            {(document) => (
              <script type="application/ld+json" nonce={cspNonce() || undefined}>
                {jsonScriptText(document())}
              </script>
            )}
          </Show>
          {/*
          A valid handle nobody holds is a SALES surface, not an error: the name is real inventory, and the visitor most likely to hit this URL is the
          person who wants it. Still a true 404 — a 200 here would index every probed name.
          "Nobody holds it" means NEITHER half exists: no market AND no card — a profile without
          a listing is a real seller who is not selling, never inventory.
        */}
          {/*
          `noProvider()`: a provider's page is somebody's, whatever the handle-state read said. That
          read answers "available" when it FAILS (see `~/server/handles`), and without this guard
          a failed read rendered this wall — and its 404 — together with the provider's page.
        */}
          <Show
            when={
              market() === null &&
              profile() === null &&
              noProvider() &&
              handleState() !== "held" &&
              handleState() !== "retired"
            }
          >
            {/* Same rhythm as the branch above — this one is a SALES surface, and it
              was the one crammed hardest: a heading against the canvas edge and two run-together
              paragraphs, on the page most likely to be read by the person who wants the name. */}
            <div class="market-404">
              <HttpStatusCode code={404} />
              <Title>@{handle()} is available · Ever Now</Title>
              <p class="kicker">Handle available</p>
              <h1>@{handle()} is available</h1>
              <p>
                Nobody sells time under this handle yet. Its page would be {siteHost()}
                {profilePath(handle())}: one name, one page, one market.
              </p>
              <p>
                <a href="/login">Sign in</a> and claim it from your dashboard, or{" "}
                <a href="/about">read how Ever Now works</a>.
              </p>
            </div>
          </Show>
          {/*
          The claimed handle — the third state, and the one every seller passes through.

          Somebody HOLDS this name and has saved nothing under it yet: no card, no listing. That is
          exactly where the dashboard's checklist leaves a new seller — "✓ Done: Claim your handle",
          then "Then share it: now.ever.co/@{handle}" — and without this branch the page they were
          told to share would answer **404, publicly inviting the next visitor to take the name**,
          and feed a search engine a 404 for it. Measured: handle only → 404; one `PUT /v1/my/profile`
          or one saved listing → 200. The window is the whole gap between claiming a name and the
          first save, and it is a window the product itself opens.

          A **200**, because the address resolves: somebody is there. Quiet, because there is
          nothing to show yet and inventing something would be worse than the 404 was — no card, no
          market block, no price, no call to buy. The three states now read correctly end to end:
          nobody holds it (404, and it is for sale), somebody holds it (200, and it is quiet), it
          was retired (410 — D88, and the branch below writes it).

          `noindex` rather than a canonical: this page has no content to rank, and asking a crawler
          to index an empty placeholder would trade one bad search result for another. When the
          seller saves anything, the branches above take over and the page indexes normally.
        */}
          {/*
          A provider's page (spec 046): this handle is held by a seller workspace for its own
          page, which lists the sellers it owns. A 200 with a canonical, because it is a page
          somebody links to — ever.tech links its provider page here — and the sitemap names it.
          It takes the place of the quiet "handle claimed" branch below, which is what this
          address rendered before the workspace's page was public.
        */}
          <Show when={market() === null && profile() === null ? provider() : null}>
            {(page) => (
              <>
                <Title>{providerTitle(page())}</Title>
                <Meta name="description" content={providerDescription(page())} />
                <Meta property="og:title" content={providerTitle(page())} />
                <Meta property="og:description" content={providerDescription(page())} />
                {/*
                The market's own card (the one `Unfurl` gives every page that has none of its
                own): a provider has no picture and no market card, and a link to it should not
                unfurl as a bare title. Absolute, because scrapers resolve og:image against nothing.
              */}
                <Meta property="og:image" content={siteUrl("/og/market.png")} />
                <Meta name="twitter:card" content="summary_large_image" />
                <Link rel="canonical" href={siteUrl(profilePath(page().handle))} />
                <div class="profile-block" innerHTML={renderProvider(page())} />
                <Show when={page().sellers.length > 0}>
                  <script src="/hire.js" defer />
                </Show>
              </>
            )}
          </Show>
          <Show
            when={
              market() === null && profile() === null && noProvider() && handleState() === "held"
            }
          >
            <div class="market-404" data-handle-held={handle()}>
              <Title>@{handle()} · Ever Now</Title>
              <Meta name="robots" content="noindex, follow" />
              <p class="kicker">Handle claimed</p>
              <h1>@{handle()}</h1>
              <p>
                This handle is taken. Its owner has not opened their market yet, so there is nothing
                to buy here.
              </p>
              <p>
                If it is yours, your page fills in the moment you save a profile or list a block
                from <a href="/dashboard">your dashboard</a>. If it is not,{" "}
                <a href="/today">today's board</a> shows who is selling right now.
              </p>
            </div>
          </Show>
          {/*
          The fourth answer this address can give, and the only one that is about the PAST: D88.

          A retired handle is not available and is not held. It was somebody's, it ended, and it can
          never quietly become somebody else's — so **410, not 404**. The difference is the whole
          point: 404 says "there is nothing here and there may never have been", which is what the
          available-handle wall above says while it invites the reader to take the name. 410 says
          "this existed and is gone", which is what a person who followed an old link, and a crawler
          that indexed it, both need to be told. A search engine drops a 410 faster and stops asking.

          **Reason-free, and that is policy rather than terseness** (spec 007 data model: *"Public
          lookup/claim projects only reason-free 410 handle_gone; retirement reason, prior owner and
          release eligibility remain private"*). Every retired handle renders the identical body —
          the same words whether it ended in a suspension, a request or a mistake — because a body
          that varied would leak the reason by its shape. `handle_retirement` in the API projects
          only the handle, a generation and a date; the reason and the prior owner are not on the
          struct at all.

          **noindex and no canonical.** `noindex` because there is nothing to rank; no canonical
          because the canonical above hangs off `market() ?? profile()` and a retired name has
          neither, which means the exclusion is structural rather than a rule somebody has to
          remember. There is deliberately no "claim it" link, unlike the 404 above — this name is
          not inventory, and offering it would be the release surface D88 says not to build.
        */}
          <Show when={market() === null && profile() === null && handleState() === "retired"}>
            <div class="market-404" data-handle-retired={handle()}>
              <HttpStatusCode code={410} />
              <Title>@{handle()} · Ever Now</Title>
              <Meta name="robots" content="noindex" />
              <p class="kicker">Error 410</p>
              <h1>@{handle()} is retired</h1>
              <p>
                This handle was somebody's and is not in use. It is not available, and nobody can
                claim it.
              </p>
              <p>
                <a href="/today">Today's board</a> shows who is selling right now, and{" "}
                <a href="/tags">the tags</a> are how people find each other here.
              </p>
            </div>
          </Show>
          {/* The card without a market: a real page (200) — the seller exists, selling is off. */}
          <Show when={market() === null && profile()}>
            {(card) => (
              <>
                {/*
                A seller who is not selling right now still gets a title that says who they are
                and a description in their own words. This branch does not render
                `{name} — Ever Now` and no description at all, which would tell a reader nothing and a
                crawler less: the paused and between-rounds sellers are ordinary 200 pages that
                people bookmark and link to, not a degraded state to be got through.
              */}
                <Title>{profileTitleNoMarket(meta())}</Title>
                <Meta name="description" content={profileDescription(meta())} />
                <Meta property="og:title" content={profileOgTitle(meta())} />
                <Meta
                  property="og:image"
                  content={siteUrl(`/og/${encodeURIComponent(card().handle)}.png`)}
                />
                <Meta name="twitter:card" content="summary_large_image" />
                <Show when={upper()}>
                  {(html) => (
                    <>
                      <div class="profile-block" innerHTML={html()} />
                      {/*
                      The "Buy time" block is still on the page, in the place it holds on a
                      seller who IS selling, and answers the buyer's question there: the block
                      structure is the same whichever state the seller is in.
                    */}
                      <section class="profile-section profile-buy" aria-labelledby="market-title">
                        <h2 class="market-title" id="market-title">
                          Buy time
                        </h2>
                        <p class="market-note">
                          Not selling right now. The profile and its links stay live.
                        </p>
                        <ul class="meta-ctas">
                          <li>
                            <a href="/today">See today's board</a>
                          </li>
                        </ul>
                      </section>
                      <Show when={lower()}>
                        {(below) => <div class="profile-block" innerHTML={below()} />}
                      </Show>
                    </>
                  )}
                </Show>
              </>
            )}
          </Show>
          <Show when={market()}>
            {(data) => (
              <>
                {/*
                🛑 The title, the description and the unfurl all name the seller the way the CARD
                names them — not by the slug in the URL.

                This branch must not emit `atlas-mto68b69 — buy their time on Ever Now` on a page whose
                body renders "Atlas Research", an Agent chip and a `SoftwareApplication` provider
                two inches below. Every browser tab, every search result and every link anyone
                pasted identified the seller by a string no buyer has ever seen — on the page whose
                stated job is to rank for the seller's NAME — and called software "their" while
                doing it.

                `metaOf` reads the card when there is one and falls back to the handle when the
                seller has written nothing, so a page with no card is unchanged and a page with a
                card finally says what the card says. The rules and their budgets live in
                `~/profile/meta`, where vitest holds them.
              */}
                <Title>{profileTitle(meta())}</Title>
                <Meta name="description" content={profileDescription(meta())} />
                {/*
                The unfurl (share plugin): the card restates only what this page shows. The URL
                is absolute because scrapers resolve og:image against nothing.
              */}
                <Meta property="og:title" content={profileOgTitle(meta())} />
                <Meta
                  property="og:image"
                  content={siteUrl(`/og/${encodeURIComponent(data().seller)}.png`)}
                />
                <Meta name="twitter:card" content="summary_large_image" />
                <Link
                  rel="alternate"
                  type="text/markdown"
                  href={siteUrl(`${profilePath(data().seller)}.md`)}
                />

                {/* The identity first: who you are buying from, before what it costs. */}
                <Show when={upper()}>
                  {(html) => <div class="profile-block" innerHTML={html()} />}
                </Show>

                {/*
                The entire market surface, from the same renderer the tests run against fixtures.
                innerHTML rather than JSX is deliberate: this markup is never hydrated — the plain
                market script patches it by selector — so a component tree here would exist only to
                be serialized once. One renderer, one markup truth, testable as it ships.
              */}
                {/*
                Under a card, the panel is the "Buy time" block: it gives up the page's h1 to the
                card's name (the handle is printed once, as the card's @handle) and the visible kind
                badge to the card's — the panel still carries `data-kind` either way. Without a card
                there is no other block on this page that says who or what the seller is, which is
                how an agent seller came to be described to buyers as a person (D54, D62), so the
                panel keeps both. `aria-labelledby` only where the heading it names exists.
              */}
                <section
                  class={blocks() ? "market-panel profile-section profile-buy" : "market-panel"}
                  aria-labelledby={blocks() ? "market-title" : undefined}
                  innerHTML={renderMarket(data(), panel(), {
                    discloseKind: profile() == null,
                    pageHeading: profile() == null,
                    underHeading:
                      data().mode === "paused" ? "" : trialLine(data().seller, data().trial),
                    signedIn: checkout()?.signedIn === true,
                  })}
                />

                <Show when={lower()}>
                  {(html) => <div class="profile-block" innerHTML={html()} />}
                </Show>

                {/*
                The market client: live patching for this page's values AND the bid form driver.
                A plain file with its own byte budget (`tools/build-market.mjs`), loaded per route
                like the board's patcher. `defer` so it never competes with first paint.
              */}
                {/*
                The checkout client, and ONLY where a checkout is rendered: a deployment that
                takes money the direct way ships neither this file nor Stripe's, and Stripe's own
                script is fetched later still — on the first press of "Place bid" — so a visitor
                who came to read the profile downloads no payment code at all.
              */}
                <Show when={panel()}>
                  <script src="/checkout.js" defer />
                </Show>
                <script src="/market.js" defer />
              </>
            )}
          </Show>
          {/*
          The share panel, on a seller's page and nowhere else.

          `market() ?? profile()` is the same predicate the canonical hangs off, deliberately: this
          is a page somebody may link to, which is the only condition under which offering a way to
          link to it makes sense. The 404, the held-but-empty and the retired branches all render
          nothing here — a share panel on a page that says nobody is selling would be inviting a
          reader to pass on an empty room.
        */}
          <Show when={(market() ?? profile()) && shareKit()}>
            {(kit) => (
              <>
                <SharePanel kit={kit()} />
                <script src="/share.js" defer />
              </>
            )}
          </Show>
        </Show>
      </main>
    </Show>
  );
}
