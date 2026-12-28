// SPDX-License-Identifier: Apache-2.0
import { Meta } from "@solidjs/meta";
import { siteUrl } from "~/site-origin";

/**
 * The unfurl card every page that is not a profile or a tag board shares.
 *
 * ## The gap this closes
 *
 * A seller's profile and a tag board each carried `og:image` and a `twitter:card`. The HOME page
 * did not — nor the manifesto, the pricing page, `/sell`, or the docs. So the pages built to be
 * shared BY sellers unfurled with a picture, and the pages that introduce the product to someone
 * who has never seen it arrived in Slack, iMessage and every timeline as a bare link. The single
 * most shared URL in the product was the one with nothing to show.
 *
 * ## Why one component rather than three lines per route
 *
 * Because it was three lines per route that produced the gap. Two routes had them, eleven did not,
 * and nothing said so — an absent meta tag is invisible in every test that renders a page and
 * reads its text. A component is a thing a reviewer can grep for, and `unfurl.test.ts` asserts the
 * routes that use it.
 *
 * ## `og:title` is deliberately not set here
 *
 * Every page already sets `<Title>`, and unfurlers fall back to it. Setting `og:title` here would
 * mean either passing each page's title twice or writing a second, blander one for the card — and
 * a page whose tab and whose unfurl disagree is worse than one that only says it once.
 */
export function Unfurl() {
  return (
    <>
      {/*
        The MARKET's card, which changes through the day: today's headline, every board's totals,
        and the three sellers who paid most to be seen. A static wordmark would have been a tenth
        of the work and would have said nothing — this market's whole claim is that the ranking is
        live and paid for, so the card shows that rather than a picture of the logo.
      */}
      <Meta property="og:image" content={siteUrl("/og/market.png")} />
      <Meta name="twitter:card" content="summary_large_image" />
    </>
  );
}
