// SPDX-License-Identifier: Apache-2.0
import { Meta, MetaProvider, Title } from "@solidjs/meta";
import { action, createAsync, Router, redirect, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { FileRoutes } from "@solidjs/start/router";
import { ErrorBoundary, For, Show, Suspense } from "solid-js";

import "./app.css";
import { minutesLeft, navFor } from "~/authority";
import { deskState, sessionOf } from "~/session-query";

/**
 * The desk shell: who is signed in, what they hold, and how long the session has left.
 *
 * # The navigation renders only what the session's grants admit
 *
 * A link to a page that would answer `403` is a link that teaches its reader nothing except that
 * the desk is unreliable. So the nav is filtered by grant (`navFor`), and a direct URL to an
 * unadmitted page still refuses — with the specific reason, on the page itself.
 *
 * # The session clock is not decoration
 *
 * `STAFF_SESSION_TTL` is twelve hours and ABSOLUTE: there is no renewal on activity, so a session
 * reaches its ceiling mid-decision unless something says so. The header counts it down for the
 * last hour, which is the window in which a reviewer would otherwise lose a half-written rejection
 * to a `401`.
 */

/**
 * Sign out. An action rather than a link because it mutates state — a GET that kills a session is
 * a GET a prefetcher will kill it with.
 */
const signOutAction = action(async () => {
  "use server";
  const { signOut } = await import("~/server/session");
  signOut();
  throw redirect("/login");
}, "admin-sign-out");

export default function App() {
  return (
    <Router
      root={(props) => {
        const state = createAsync(() => deskState(), { deferStream: true });
        const session = () => sessionOf(state());
        const location = useLocation();
        const remaining = () => minutesLeft(session(), new Date());
        return (
          <MetaProvider>
            {/* Belt number three, after the response header and robots.txt. */}
            <Meta name="robots" content="noindex, nofollow" />
            <a class="skip-link" href="#main">
              Skip to content
            </a>
            <header class="site-head">
              <nav class="site-nav" aria-label="Staff desk">
                <a class="brand" href="/">
                  Ever Now<span class="brand-mark">admin</span>
                </a>
                {/*
                  The navigation needs its OWN Suspense boundary, and that is not decoration.
                  An async read outside a boundary does not suspend SSR: it renders with the
                  value still undefined and the stream never revisits it. Written without this,
                  the header rendered ZERO links for a holder of all nine capabilities — the
                  pages were reachable by URL and invisible in the chrome. `deferStream` on the
                  resource is not enough by itself; the boundary is what makes the render wait.
                  Caught by driving the built container, not by any unit test.
                */}
                <Suspense>
                  <For each={navFor(session())}>
                    {(item) => (
                      <a
                        href={item.href}
                        aria-current={location.pathname === item.href ? "page" : undefined}
                      >
                        {item.label}
                      </a>
                    )}
                  </For>
                </Suspense>
                <span class="nav-session">
                  <Suspense>
                    <Show
                      when={session()}
                      fallback={
                        // A session that holds NO grant is not signed out, and telling it to
                        // sign in would send a real person round a loop they cannot leave: they
                        // sign in, successfully, and land back here. `/2fa` explains that state.
                        <Show
                          when={state()?.kind === "no-capability"}
                          fallback={
                            <Show when={location.pathname !== "/login"}>
                              <a href="/login">Sign in</a>
                            </Show>
                          }
                        >
                          <span class="pill warn">no capability</span>
                          <a href="/2fa">Second factor</a>
                          <form method="post" action={signOutAction} style="display:contents">
                            <button
                              type="submit"
                              style="background:none;border:0;padding:0;font:inherit;font-size:0.85rem;color:var(--muted);cursor:pointer"
                            >
                              Sign out
                            </button>
                          </form>
                        </Show>
                      }
                    >
                      {(who) => (
                        <>
                          <span>{who().account.email}</span>
                          {/*
                            Shown only inside the last hour. A permanent countdown is noise for
                            eleven of the twelve hours and invisible by the time it matters.
                          */}
                          <Show when={(remaining() ?? 999) <= 60}>
                            <span class="pill warn">
                              session ends in {remaining()} min
                              <span class="sr-only">
                                {" "}
                                — the staff session limit is twelve hours and does not renew
                              </span>
                            </span>
                          </Show>
                          <form method="post" action={signOutAction} style="display:contents">
                            <button
                              type="submit"
                              style="background:none;border:0;padding:0;font:inherit;font-size:0.85rem;color:var(--muted);cursor:pointer"
                            >
                              Sign out
                            </button>
                          </form>
                        </>
                      )}
                    </Show>
                  </Suspense>
                </span>
              </nav>
            </header>
            <div id="main">
              <ErrorBoundary
                fallback={(error) => {
                  // A thrown Response is a navigation, not a failure: `redirect()` works by
                  // throwing one, so a boundary that swallowed it would turn every sign-out and
                  // every post-login bounce into a 500.
                  if (error instanceof Response) throw error;
                  return (
                    <main class="narrow">
                      <HttpStatusCode code={500} />
                      <Title>Something went wrong — Ever Now admin</Title>
                      <h1>Something went wrong</h1>
                      {/*
                        Nothing about the error. Not the message, not the type. An error string is
                        written for us and leaks whatever the throwing code interpolated — a query,
                        a path, a held submission's content. The server log is where it belongs.
                      */}
                      <p class="lede">
                        The page could not be built. The failure is recorded on the server; nothing
                        you were doing was saved.
                      </p>
                      <p>
                        <a href="/">Back to the desk</a>
                      </p>
                    </main>
                  );
                }}
              >
                <Suspense>{props.children}</Suspense>
              </ErrorBoundary>
            </div>
            <footer class="site-foot">
              Staff desk · every action here is audited with the capability it relied on
            </footer>
          </MetaProvider>
        );
      }}
    >
      <FileRoutes />
    </Router>
  );
}
