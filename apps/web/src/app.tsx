// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import {
  action,
  createAsync,
  query,
  Router,
  redirect,
  useBeforeLeave,
  useLocation,
} from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { FileRoutes } from "@solidjs/start/router";
import { ErrorBoundary, Show, Suspense } from "solid-js";

import "./app.css";

import { thrownIsRedirect } from "~/error-surface";
import { AppBar } from "~/shell/app-bar";
import { AppSide } from "~/shell/app-side";
import { loadsAfresh } from "~/shell/doors";
import { EverSi } from "~/shell/ever-si";
import { isAppRoute, sectionOf } from "~/shell/nav";
import { SearchBox } from "~/shell/search-box";
import { AppFooter, SiteFooter } from "~/shell/site-footer";
import { SiteHeader } from "~/shell/site-header";
import { SingleCanonicalMetaProvider } from "~/single-canonical";

/**
 * Whether a session stands behind this request — asked once, server-side, per request.
 *
 * Only what the shell DISPLAYS crosses the wire: the address (the avatar letter and the
 * signed-in line are derived from it) and the handle, when one is claimed, for the link to the
 * seller's own page. The account id stays on the server — on hydrated pages this object is
 * serialized into the HTML, and the shell has no business shipping identity fields it does not
 * show. Anonymous requests resolve without any API call (see `~/server/session::currentAccount`),
 * which is what keeps this affordable on every page view.
 */
const shellSession = query(async () => {
  "use server";
  // Dynamic import so the server module (and its process.env) never reaches a client bundle —
  // same pattern as every route's data loader.
  const { currentAccount } = await import("~/server/session");
  const account = await currentAccount();
  return account ? { email: account.email, handle: account.handle } : null;
}, "shell-session");

/**
 * Sign out. An action rather than a link because it mutates state — a GET that kills a session
 * is a GET a prefetcher will kill it with. After the logout the browser lands on the board:
 * signed-out Ever Now is still the whole public product, so home is the honest destination.
 */
const signOut = action(async () => {
  "use server";
  const { logout } = await import("~/server/session");
  await logout();
  throw redirect("/");
}, "sign-out");

/**
 * Has this browser already seen the cookie notice — asked on the server, per request, like the
 * session above and for the same reason: the answer has to be in the FIRST byte.
 *
 * A notice that appeared after paint would move the page, and this shell's layout-shift budget is
 * zero. The bar is `position: fixed`, so it moves nothing when it is there either; what would
 * shift is the alternative — deciding on the client and inserting it late.
 */
const cookieNotice = query(async () => {
  "use server";
  const { noticeAcknowledged } = await import("~/server/consent");
  return { acknowledged: noticeAcknowledged() };
}, "cookie-notice");

/**
 * Acknowledge the cookie notice.
 *
 * An action and a real form POST, not a link and not a script: it writes a cookie, and this site's
 * rule is that a control which mutates state is a form (see `signOut`). It therefore works on the
 * runtime-free pages — which is most of the public site — with no client JavaScript at all, and it
 * costs `shell.js` nothing, which matters: that file is at 1021 B of its 1024 B budget.
 *
 * The return destination rides in a hidden field and goes through `safeNext`, the same allowlist
 * the sign-in flow's `?next=` goes through. A form field is visitor-supplied exactly as a query
 * parameter is, and an open redirect reached through a POST is still an open redirect.
 */
const acknowledgeCookies = action(async (form: FormData) => {
  "use server";
  const { acknowledgeNotice } = await import("~/server/consent");
  const { DEFAULT_NEXT, safeNext } = await import("~/safe-next");
  acknowledgeNotice();
  const requested = String(form.get("from") ?? "");
  const back = safeNext(requested);
  // `safeNext`'s refusal value is the SIGN-IN flow's default, `/dashboard`, which is the wrong
  // place to land a reader who was refused here: this notice is shown to signed-out visitors on
  // public pages, and `/dashboard` answers them 401. A refusal means "we do not know where they
  // were", and the honest answer to that on this site is today's board.
  throw redirect(back === DEFAULT_NEXT && requested !== DEFAULT_NEXT ? "/" : back);
}, "cookie-notice-ack");

/**
 * The frame around every page: one of two (ruling D128), the same two every Ever product has.
 *
 *  - **The website** (`SiteHeader`, `SiteFooter`): the strip, the bar with its menus, the page at
 *    its full width, the footer in columns. Every page a signed-out visitor sees, and the reading
 *    pages for everybody. There is no side column in it.
 *  - **The app** (`AppSide`, `EverSi`, `AppBar`): the sidebar, the Ever SI panel, the page. What a
 *    signed-in person sees on the market and the dashboard (`isAppRoute`).
 *
 * Which one it is depends on the session, and the session is read behind `<Suspense>`: an async
 * read outside one does not hold the server's first byte, so an attribute on `.shell` computed
 * from it would be written before the answer and be wrong. So the root says nothing, and the
 * stylesheets ask what is in the document instead (`.shell:has(> .app-side)`).
 *
 * A signed-out page therefore carries none of the app's markup, script or styles: not hidden, not
 * there (ruling D105).
 */
export default function App() {
  return (
    <Router
      root={(props) => {
        // Server-resolved before the shell flushes (`deferStream`), so the frame is right in the
        // very first byte of HTML the browser sees: no website that turns into the app.
        const session = createAsync(() => shellSession(), { deferStream: true });
        const notice = createAsync(() => cookieNotice(), { deferStream: true });
        const location = useLocation();
        // A page plain scripts work, and the other frame, are loaded and never swapped in.
        useBeforeLeave((event) => {
          if (typeof event.to !== "string" || event.defaultPrevented) return;
          const to = new URL(event.to, window.location.href);
          if (!loadsAfresh(event.from.pathname, to.pathname)) return;
          event.preventDefault();
          if (event.options?.replace) window.location.replace(to);
          else window.location.assign(to);
        });
        /** The signed-in person, on the pages that belong to the app; otherwise nobody. */
        const inApp = () => (isAppRoute(location.pathname) ? session() : null);

        return (
          <SingleCanonicalMetaProvider>
            <a class="skip-link" href="#main">
              Skip to content
            </a>
            <div class="shell" data-section={sectionOf(location.pathname)}>
              <Suspense>
                <Show
                  when={inApp()}
                  fallback={
                    <SiteHeader path={location.pathname} search={location.search} who={session} />
                  }
                >
                  {(who) => (
                    <>
                      <AppSide
                        path={location.pathname}
                        search={location.search}
                        who={who()}
                        signOut={signOut}
                      />
                      <EverSi of={who().email} />
                    </>
                  )}
                </Show>
              </Suspense>
              <div class="canvas">
                <Suspense>
                  <Show when={inApp()}>
                    <AppBar path={location.pathname} search={location.search} />
                  </Show>
                </Suspense>
                <div id="main">
                  {/*
                  The 500 surface (Phase 1's error surfaces, with the 404 in `[...notfound].tsx`).
                  Without it an unhandled throw anywhere in a route reaches the framework's own
                  error page: no shell, no navigation, and — in a development build — the
                  exception text and stack rendered to whoever triggered it.

                  Two rules the fallback keeps.

                  It says NOTHING about the error. Not the message, not the type, not a
                  "reference id" we have no way to look up. An error string is written for us
                  and leaks whatever the throwing code happened to interpolate — a query, a
                  path, an address. The person on this page cannot act on any of it; the server
                  log is where it belongs.

                  A thrown Response is NOT an error and is re-thrown untouched. `redirect()`
                  works by throwing one, so a boundary that swallowed it would turn every
                  sign-out and every post-login bounce into a 500 — an error surface that
                  manufactures the errors it exists to display. This is asserted rather than
                  assumed: the login and sign-out e2e cover both directions and were run
                  against this boundary.
                */}
                  <ErrorBoundary
                    fallback={(error) => {
                      if (thrownIsRedirect(error)) throw error;
                      return (
                        <main class="page-prose">
                          <HttpStatusCode code={500} />
                          <Title>Something went wrong · Ever Now</Title>
                          <Meta name="robots" content="noindex" />
                          <p class="kicker">Error 500</p>
                          <h1>Something went wrong</h1>
                          <p>
                            The fault is ours, not yours. Try again in a moment, or go to{" "}
                            <a href="/today">today’s board</a>.
                          </p>
                        </main>
                      );
                    }}
                  >
                    <Suspense>{props.children}</Suspense>
                  </ErrorBoundary>
                </div>
                <Suspense>
                  <Show when={inApp()} fallback={<SiteFooter />}>
                    <AppFooter />
                  </Show>
                </Suspense>
              </div>
            </div>
            <SearchBox />
            {/*
              THE COOKIE NOTICE (all three Ever Now sites carry one).
              ------------------------------------------------------------------------------
              This SUPERSEDES the earlier ruling this site was built to, which selected
              cookieless analytics and no banner, and the supersession is written down rather
              than implied: D74 §2.22.

              What it is NOT, and why the wording is what it is. This site gates nothing. It
              loads no analytics, sets no measurement or advertising cookie, and makes no
              third-party request on any page — `e2e/counters.spec.ts` asserts that last one as
              an EQUALITY against exactly one origin across eight page classes, so it is a
              checked fact. The cookies are `ever_now_session`, `ever_now_next` and this bar's own
              acknowledgement, all three strictly necessary. So there is nothing to consent to,
              and this is a NOTICE with an acknowledgement rather than a consent gate with an
              Accept and a Reject. Drawing those two buttons here would be a control whose only
              behaviour is to look like one: "Reject all" would reject nothing, which is exactly
              the dishonesty a banner is supposed to cure. The decision record makes gating a
              CONDITION of ever adopting optional storage, not a later nicety.

              One button, and beside it the link to the full policy: `/cookies`, the top of that
              page — NOT the `/cookies#preferences` anchor the footer's "Cookie preferences" link
              carries. The markup below links to `/cookies`, not to an anchor, and this comment
              says the same: the words in the link are "Read the cookie policy", and
              the honest destination for those words is the policy from its first line. The anchor
              is for a reader who arrived wanting the controls, which is what the footer link is
              for. `e2e/counters.spec.ts` clicks this link and asserts the URL ends at `/cookies`,
              so the two cannot drift apart silently a second time.

              `position: fixed`, so nothing on the page moves when it appears or when it goes;
              rendered OUTSIDE `.shell` so it cannot land in one of that grid's tracks, which is
              how a bottom bar quietly becomes a column (the phone-layout defect this shell
              already has an e2e for).

              The Suspense is load-bearing, exactly as it is on the session zone and the
              app's frame, and the failure it prevents is theirs verbatim: an async read
              outside a boundary does not suspend SSR — it renders the PENDING answer into the
              stream. Here that answer is `undefined`, which this `Show` reads as "render
              nothing", so without the boundary the bar would reach NOBODY in server HTML and
              nothing would correct it on the runtime-free pages, which never hydrate. Under
              `deferStream` the boundary resolves before the first byte.

              `notice() && !notice()?.acknowledged` rather than `!notice()?.acknowledged`, and the
              extra term is the direction this fails in: a pending or failed read renders no bar
              rather than a bar the server has not actually decided on.
            */}
            <Suspense>
              <Show when={notice() && !notice()?.acknowledged}>
                {/*
                  An `<aside>` with a name, not a `role="region"`: `<aside>` already IS a landmark
                  (`complementary`), so the role would be a second spelling of the same fact — and
                  biome refuses it for exactly that reason. The name is what makes it findable and
                  what keeps it distinct from Ever SI, the page's other `<aside>`.
                */}
                <aside class="card cookie-notice" aria-label="Cookie notice">
                  {/*
                    THE LENGTH OF THIS SENTENCE IS A LAYOUT DECISION, and it was measured rather
                    than judged by eye — every number here was read off the built page in a real
                    Chromium at 390x844, not estimated.

                    The first wording was 228 characters, wrapped to FIVE lines, and made this bar
                    186px tall — 22% of an 844px viewport, sitting over the footer's legal row
                    until it was dismissed. This one is 147 and wraps to three: 141px, 16.7%. (The
                    obvious next trim is not worth taking: at 131 characters and at 122 it is still
                    three lines and still 141px, so dropping the breakdown of the three cookies
                    buys nothing but a vaguer notice.)

                    What went was the repetition, not a fact. "…and nothing here is shared with
                    anyone" said a second time what "no third-party cookie" already says. Every
                    claim that remains is a checked one: three cookies, all strictly necessary
                    (`/cookies` lists them by name), and no third-party request at all, which
                    `e2e/counters.spec.ts` holds as an EQUALITY against exactly one origin rather
                    than as a search for known trackers.
                  */}
                  <p class="cookie-notice-copy">
                    Ever Now sets three strictly necessary cookies: two for sign-in, one for this
                    notice. No analytics, ads or third-party cookies.{" "}
                    <a href="/cookies">Read the cookie policy</a>.
                  </p>
                  <form method="post" action={acknowledgeCookies} class="cookie-notice-actions">
                    {/*
                      Where to come back to, allowlisted server-side by `safeNext` before it is
                      used — the same gate the sign-in `?next=` goes through. A hidden field is
                      visitor-supplied exactly as a query parameter is.
                    */}
                    <input
                      type="hidden"
                      name="from"
                      value={`${location.pathname}${location.search}`}
                    />
                    <button type="submit" class="btn btn-primary">
                      Got it
                    </button>
                  </form>
                </aside>
              </Show>
            </Suspense>
          </SingleCanonicalMetaProvider>
        );
      }}
    >
      <FileRoutes />
    </Router>
  );
}
