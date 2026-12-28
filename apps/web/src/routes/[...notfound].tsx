// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { HttpStatusCode } from "@solidjs/start";
import { siteHost } from "~/site-origin";

/**
 * The site-wide 404: any address no other route claims.
 *
 * `[handle].tsx` answers a bad HANDLE and `tag/[slug].tsx` a bad tag, but a path with more than
 * one segment (`/foo/bar`, a stale deep link, a scanner probing `/wp-admin/setup-config.php`)
 * would otherwise fall through to the framework's own bare-string page: no shell, no navigation,
 * and nothing telling the visitor where they are. That page is also the one a crawler meets most
 * often, so it is worth building rather than inheriting.
 *
 * # A real 404, because a soft one is the expensive kind
 *
 * `HttpStatusCode` sets the status on the SSR response, so this answers **404 and not 200**. A
 * 200-with-"not found" is the classic own-goal: search engines index the body, every probed URL
 * becomes a real page in the index, and the site's own error rate reads as zero because nothing
 * ever reported an error. The rest of this app already takes that care — the two `[handle].tsx`
 * arms and `tag/[slug].tsx` all emit a true 404 — and a catch-all that answered 200 would quietly
 * undo it for every address they do not cover.
 *
 * `noindex` belongs here for the same reason but is NOT a substitute: a crawler must be told not
 * to keep the page, and an agent reading the status must be told the request failed. They answer
 * different questions, so both are stated.
 *
 * No canonical, deliberately — the same rule the seller 404s follow. Canonicalising a dead end
 * asks a crawler to index the address we just said holds nothing.
 *
 * # Why it stays on the hydrating side
 *
 * It has nothing to operate and would be a fair candidate for `routes-runtime.ts`, but that table
 * classifies by PATHNAME and this route is defined by the absence of a match — there is no pattern
 * to write. Leaving it hydrated follows that file's stated asymmetry (an unlisted route keeps the
 * runtime) rather than quietly special-casing the classifier, and the cost lands on a page nobody
 * should be reading anyway.
 */
export default function NotFound() {
  return (
    <main class="page-prose">
      <HttpStatusCode code={404} />
      <Title>This page does not exist · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      {/* A description on a `noindex` page is not for a search result — it is for the unfurl a
          chat client or a link preview builds from any URL somebody pastes, which is exactly how
          a stale deep link travels. `noindex` governs the index; it does not silence a preview. */}
      <Meta
        name="description"
        content="There is no page at this address on Ever Now. Today's board, the tags, the daily archive and every seller page are all one link away."
      />

      {/*
        Deliberately NOT the seller route's "Nothing lives at this address". Two different dead
        ends deserve two different explanations — that one is about a handle nobody holds and says
        what a handle may look like, this one is about an address the site has no route for. They
        also have to be told apart in a test, and copy that differs is the only thing separating
        them once the status code is identical.
      */}
      <p class="kicker">Error 404</p>
      <h1>This page does not exist</h1>
      <p>It may have moved, or the link was wrong.</p>

      {/*
        Real links to the places worth going, not a lone "go home". A dead end is the moment a
        visitor is most likely to leave, and the boards are the product — so the way out points at
        it rather than at the front door alone. Bare links (pages minimal and to
        the point): each name already says where it goes.
      */}
      <ul>
        <li>
          <a href="/today">Today’s board</a>
        </li>
        <li>
          <a href="/tags">Tags</a>
        </li>
        <li>
          <a href="/daily">Daily archive</a>
        </li>
        <li>
          <a href="/about">About Ever Now</a>
        </li>
      </ul>

      {/* The header's search is on this page too; this line is for the reader who came with a
          handle in mind and a URL that did not work. */}
      <p class="fineprint">
        Looking for a seller? Their page is <code>{siteHost()}/@handle</code>, or{" "}
        <a href="/search">search by name</a>.
      </p>
    </main>
  );
}
