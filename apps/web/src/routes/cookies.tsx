// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";

/**
 * `/cookies` — the market's Cookie Policy, version 1, honestly marked as a draft (Feature 025).
 *
 * Same pattern as `/tos` and `/privacy`: JSX prose, a version anchor from day 0, `noindex` until
 * the text is approved, absent from the sitemap for the same reason, and — since the banner was
 * lifted (tos.tsx's header carries the ruling) — no draft-review banner. The
 * substance is read from the code, not assumed:
 *
 *  - `ever_now_session` — the credential the market sets; raw session token, HttpOnly, SameSite=Lax,
 *    30 days (`~/server/session`, `verify`). `ever_now_next` — the sign-in return destination,
 *    HttpOnly, Lax, 15 minutes (`rememberNext`), cleared when the link is consumed.
 *    `ever_now_cookie_notice` — that the reader has acknowledged the notice bar, HttpOnly, Lax,
 *    one year (`~/server/consent`), set by the bar itself. `ever_now_ever_id` — an
 *    Ever ID sign-in's browser binding, HttpOnly, Lax, 10 minutes, path `/login/ever-id`
 *    (`~/server/sign-in`), cleared on the callback (spec 044).
 *  - The browser-storage keys are preferences and drafts, not cookies, and never leave the browser
 *    (`src/shell/theme.ts`, and the app launcher's two in `@ever-co/ui`). A typed list can miss a
 *    key, so `cookies-inventory.ssr.test.tsx` derives both lists from the code that writes them.
 *  - No analytics cookie exists today: Feature 019 owns whatever analytics the market adopts and
 *    has not adopted one (gate OG-025-02), so the preferences section says exactly that.
 *  - Payment pages are Stripe's: their cookies are set on Stripe's domain under Stripe's policy.
 *
 * "Cookie preferences" in every footer links to `#preferences` on this page — withdrawing consent
 * must be as easy as granting it, and today there is honestly nothing optional to withdraw.
 */
/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/cookies"];
const S = sectionsById(sections);

export default function CookiesPage() {
  return (
    <main class="page-prose legal">
      <Title>Cookie Policy · Ever Now</Title>
      <Meta
        name="description"
        content="Every cookie the Ever Now market sets, what it is for, how long it lasts, and what you can switch off."
      />
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/cookies")} />

      <h1>Cookie Policy</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2026-09-17 · applies to now.ever.co and its subdomains
      </p>

      <H2 s={S.scope}>1. What this policy covers</H2>
      <p>
        This policy lists every cookie and every piece of browser storage the Ever Now market uses,
        what each one is for, and how long it lives. Ever Labs (labs.ever.co) is a different site
        with its own cookie policy.
      </p>

      <H2 s={S["cookies-we-set"]}>2. Cookies we set</H2>
      <section class="table-scroll" aria-label="The cookies Ever Now sets" tabindex="0">
        <table class="legal-table">
          <thead>
            <tr>
              <th>Cookie</th>
              <th>Purpose</th>
              <th>Lifetime</th>
              <th>Kind</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td>
                <code>ever_now_session</code>
              </td>
              <td>
                Keeps you signed in after you follow a sign-in link. Sent only to now.ever.co.
              </td>
              <td>30 days, or until you sign out</td>
              <td>Strictly necessary</td>
            </tr>
            <tr>
              <td>
                <code>ever_now_next</code>
              </td>
              <td>
                Remembers the page you were on when you asked for a sign-in link, so the link brings
                you back to it.
              </td>
              <td>15 minutes, or until the link is used</td>
              <td>Strictly necessary</td>
            </tr>
            <tr>
              <td>
                <code>ever_now_ever_id</code>
              </td>
              <td>
                Ties an Ever ID sign-in to the browser that started it, so the sign-in cannot be
                finished anywhere else. Sent only to the sign-in pages.
              </td>
              <td>10 minutes, or until the sign-in finishes</td>
              <td>Strictly necessary</td>
            </tr>
            <tr>
              <td>
                <code>ever_now_cookie_notice</code>
              </td>
              <td>
                Remembers that you have read the cookie notice, so it is not shown to you on every
                page. It records nothing about you, only that the notice was dismissed.
              </td>
              <td>1 year</td>
              <td>Strictly necessary</td>
            </tr>
          </tbody>
        </table>
      </section>
      <p>
        All four are set with the <code>HttpOnly</code> and <code>SameSite=Lax</code> flags and,
        over HTTPS, <code>Secure</code>. None identifies you to anyone but Ever Now, and none is
        shared with a third party.
      </p>

      <H2 s={S["browser-storage"]}>3. Browser storage that is not a cookie</H2>
      <p>
        How you arranged Ever Now is kept in your browser's local storage and never sent anywhere:
      </p>
      <ul>
        <li>
          <code>ever-theme</code>: dark, light, or the same as your device
        </li>
        <li>
          <code>ever-frame</code> and <code>ever-si-w</code>: whether the sidebar and Ever SI are
          open, where the app launcher sits, and how wide you made Ever SI
        </li>
        <li>
          <code>ever-launcher:anon</code>: which Ever apps your launcher shows, and in what order
        </li>
        <li>
          <code>ever-switcher-intro-seen</code>: that the launcher's hint has played once
        </li>
      </ul>
      <p>
        Two more hold your own words while you use them. <code>ever-now-ask</code> carries a
        question from the box at the top of a page to Ever SI, and is removed when Ever SI opens
        with it. <code>ever-si-log</code> keeps your conversation with Ever SI in that one browser
        tab, until you close the tab, start a new conversation or sign out. A question is sent to
        Ever Now only to be answered, and is not stored there.
      </p>
      <p>
        Clearing site data in your browser removes all of them; nothing on Ever Now depends on them.
      </p>

      <H2 s={S["third-parties"]}>4. Third parties</H2>
      <p>
        When you pay, the card fields are Stripe's, embedded in our page (or on Stripe's own page as
        a fallback). Stripe is our payment processor, and any cookie set there is set on Stripe's
        domain under Stripe's cookie policy. Ever Now never sees your card number. No advertising,
        tracking or social-media cookie is set on now.ever.co.
      </p>

      <H2 s={S.preferences}>5. Cookie preferences</H2>
      <p>
        <strong>There is nothing optional to switch off yet.</strong> All three cookies above are
        strictly necessary (the site cannot keep you signed in without them), and Ever Now sets no
        analytics or marketing cookie.
      </p>
      <p>
        If that changes, this section becomes the place where each optional category can be turned
        on and off, and the footer link that brought you here will open it on every page. Until
        then, the honest control is the one your browser already gives you: clearing this site's
        data signs you out and forgets your preferences.
      </p>
      <p>
        The bar you may have seen at the bottom of the page is a <em>notice</em>, not a consent
        request: there is nothing here to consent to, so it asks for nothing and switches nothing on
        or off. Dismissing it sets the third cookie above and does nothing else. If Ever Now ever
        adopts optional storage, that bar becomes a real choice: nothing optional will load before
        you have made it, and refusing will be exactly as easy as accepting.
      </p>

      <H2 s={S.changes}>6. Changes</H2>
      <p>
        Each version of this policy carries its own anchor (<a href="#v1">#v1</a> for this one) and
        date. A new version gets a new anchor; old ones keep resolving.
      </p>

      <p>
        <a class="chip" href="/privacy">
          Privacy Policy
        </a>{" "}
        <a class="chip" href="/tos">
          Terms of Service
        </a>{" "}
        <a class="chip" href="/security">
          Security
        </a>
      </p>
    </main>
  );
}
