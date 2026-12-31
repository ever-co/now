// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { Show } from "solid-js";

import "./poster.css";
import { EverFigure, EverNowWordmark } from "~/shell/ever-logo";
import { profilePath, siteHost, siteUrl } from "~/site-origin";

/**
 * `/poster/{handle}` — the printable mini-poster: a name, a QR, and nothing else.
 *
 * # What this is for
 *
 * A seller at a conference table, a desk, a co-working wall. The whole artefact is one scannable
 * code and the sentence that tells somebody what scanning it does, sized so it still works from
 * across a table on A4 or Letter. Everything that is not those two things is furniture, and there
 * is deliberately very little of it.
 *
 * # Why it is a PAGE and not a generated image
 *
 * A PNG poster would have to pick a paper size, a margin and a font, and be wrong about at least
 * one of them on every printer. A page prints at whatever the reader's paper is, the browser owns
 * the margins, and the QR is vector — so it is sharp at any size, which is the one property a
 * printed code cannot do without. `@media print` in `poster.css` drops the shell, the colours and
 * the link underlines (and `app-shell.css` drops a signed-in reader's sidebar and panel, since
 * those rules ship only to pages that render them); what is left on the paper is the poster.
 *
 * # Why it 404s for a name nobody holds
 *
 * The same verdict the root route gives, for the same reason: a page that minted a plausible
 * poster for any string would be a handle-enumeration oracle with a QR code attached. A held
 * handle with no market still gets one — a seller between claiming their name and their first
 * listing is exactly the person who wants something to put on a table.
 */

const loadPoster = query(async (handle: string) => {
  "use server";
  const { handleState } = await import("~/server/handles");
  const { shareQr } = await import("~/server/share");
  const [state, qr] = await Promise.all([handleState(handle), shareQr(profilePath(handle))]);
  return { state, qr };
}, "poster");

export const route = {
  preload: ({ params }) => loadPoster(params.handle ?? ""),
} satisfies RouteDefinition;

export default function PosterPage(props: { params: { handle?: string } }) {
  // `deferStream`, like every surface that decides a STATUS: a 404 set after the head has flushed
  // is a 404 nobody receives, and this page has no hydration runtime to patch a late chunk in.
  const data = createAsync(() => loadPoster(props.params.handle ?? ""), {
    deferStream: true,
  });

  const handle = () => props.params.handle ?? "";

  return (
    <main class="poster-page">
      <Show
        when={data()?.state === "held"}
        fallback={
          <Show when={data()}>
            <div class="poster-missing">
              <HttpStatusCode code={404} />
              <Title>No poster for @{handle()} · Ever Now</Title>
              <Meta name="robots" content="noindex" />
              <h1>Nobody sells under @{handle()}</h1>
              <p>
                A poster points at a seller's page, and there is no seller here yet.{" "}
                <a href="/dashboard?view=claim">Claim the handle</a> and this page fills in.
              </p>
            </div>
          </Show>
        }
      >
        <Title>@{handle()} · Printable poster · Ever Now</Title>
        {/*
          `noindex` because this is a thing to print, not a page to rank: the seller's own page is
          the one that should be found, and two pages competing for the same name is how a search
          result ends up being the poster.
        */}
        <Meta name="robots" content="noindex" />
        <Link rel="canonical" href={siteUrl(profilePath(handle()))} />

        <article class="poster">
          <p class="poster-kicker">Buy my time</p>
          <h1 class="poster-handle">@{handle()}</h1>

          <Show
            when={data()?.qr}
            fallback={
              // No QR means no poster worth printing, and saying so beats printing a blank frame
              // somebody only notices at the printer.
              <p class="poster-noqr">
                The code could not be drawn just now. Reload, or write the address below by hand.
              </p>
            }
          >
            {(qr) => (
              // biome-ignore lint/security/noDangerouslySetInnerHtml: our own renderer's SVG, asserted in crates/plugins/share/tests/qr.rs to contain no element that can reach off-origin
              <div class="poster-qr" innerHTML={qr().svg} />
            )}
          </Show>

          <p class="poster-address">
            {siteHost()}
            {profilePath(handle())}
          </p>
          <p class="poster-line">
            Scan it. My time is for sale by the block, at a price somebody paid.
          </p>
          {/*
            The poster's mark is the still Ever lockup (docs/brand/ever-logo-lockup.md), then the
            line. The figure carries its OWN star here rather than drawing the header's: in print
            the header is `display: none`, and a path referenced out of an undrawn element is not
            something every print engine draws. The lockup is a picture, so it has a name
            (`role="img"`), and the line beside it does not repeat the name.
          */}
          <p class="poster-mark">
            <span class="poster-logo" role="img" aria-label="Ever Now">
              <EverFigure id="poster-star" />
              <EverNowWordmark />
            </span>
            The open market for time
          </p>
        </article>

        <p class="poster-hint">
          Print this page. It fits A4 and Letter, and the code stays sharp at any size.
        </p>
      </Show>
    </main>
  );
}
