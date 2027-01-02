// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import {
  action,
  createAsync,
  query,
  type RouteDefinition,
  redirect,
  useSearchParams,
  useSubmission,
} from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { For, Show } from "solid-js";

import { PAYOUT_COUNTRIES } from "~/dashboard/payout-countries";
import { payoutDesk } from "~/dashboard/payouts";
import "./dashboard.css";

/**
 * `/dashboard/payouts` — where a seller says where their money goes (spec 017 FR-016, FR-031,
 * FR-032; D2, D77, D91).
 *
 * # This URL is load-bearing outside the web app
 *
 * `crates/checkout/src/payouts.rs` mints the rail's return links as
 * `{web_url}/dashboard/payouts?return=1` and `?refresh=1`, so a seller who completes the rail's
 * hosted onboarding — the last step of getting paid — comes back here. Without this route they
 * would land on `[...notfound].tsx`: not an error page about payouts, the site's 404. An onboarding
 * started on a workspace's page returns to that page instead, with the same two parameters.
 *
 * It is also where onboarding starts, through `GET /v1/my/payouts` and
 * `POST /v1/my/payouts/onboard`. Until a seller onboards,
 * `crates/plugins/payments-stripe/src/rail.rs` answers every settled sale's transfer with
 * `RailError::Permanent { "no receiving position on file for account …" }`, so a dashboard with no
 * way in leaves every seller unpaid.
 *
 * # Why this is a route and not a `?view=` panel
 *
 * The rest of the dashboard is one page with `DASH_VIEWS`. This one has a fixed URL that an
 * EXTERNAL system redirects to, which a query-parameter view cannot be: `?view=payouts&return=1`
 * would have to be minted by the Rust side and would tie the rail's return link to the
 * dashboard's internal view naming. `/dashboard/settings` is already a sibling route for its own
 * reasons, so the shape is not new.
 *
 * # What this page does NOT do
 *
 * It takes no bank detail, no document and no account number — FR-032 requires the KYC handoff to
 * use the provider's hosted UI, and the only field here is a country. Everything else is typed on
 * the rail's origin. It also does not touch *Withdraw*: FR-033 keeps that control disabled and
 * honest, and the wallet's e2e spec holds it that way. Connecting a destination and moving money
 * out are different things, and only the first one is blocking every payout today.
 */

const loadStanding = query(async () => {
  "use server";
  const { payoutStanding } = await import("~/server/payouts");
  return payoutStanding();
}, "my-payouts");

/**
 * Whether a live session stands behind this request, asked separately from the standing read.
 *
 * Exactly the reasoning `settings.tsx` records for one signed-out status, and it applies here for the same
 * reason: `payoutStanding()` reports THREE states that are not a standing — no session, no handle
 * yet, and no rail on this deployment. Two of those readers are authenticated and one is not, and the
 * status code is the only thing an agent client, a monitor or a crawler reads. So the STATUS is
 * decided by the session and the BODY is decided by the standing.
 */
const loadSignedIn = query(async (): Promise<boolean> => {
  "use server";
  const { currentAccount } = await import("~/server/session");
  return (await currentAccount()) !== null;
}, "my-payouts-session");

export const route = {
  preload: () => {
    loadStanding();
    loadSignedIn();
  },
} satisfies RouteDefinition;

/**
 * Ask the rail for a setup link and send the seller to it.
 *
 * A fresh link is minted on every submit rather than cached: it expires in minutes and is
 * single-use, and a seller who corrects their country is making a different request rather than
 * repeating the last one. `crates/checkout/src/payouts.rs` documents the refusal it would cache
 * by doing otherwise.
 *
 * The redirect is to the RAIL's domain. That is the point of the whole flow — the form that takes
 * bank details is served by the rail, over the rail's TLS, and never by Ever Now.
 */
const startOnboardingAction = action(async (form: FormData) => {
  "use server";
  const { startPayoutOnboarding } = await import("~/server/payouts");
  const country = String(form.get("country") ?? "").trim();
  if (!/^[A-Za-z]{2}$/.test(country)) {
    // The picker cannot produce this; a hand-made POST can. Refusing here keeps the API's 422 for
    // the case it is actually about — a well-formed code this deployment does not pay out to.
    return { ok: false as const, error: "choose the country your account is in" };
  }
  const started = await startPayoutOnboarding(country.toUpperCase());
  if (!started.ok) return started;
  throw redirect(started.url);
}, "start-payout-onboarding");

export default function DashboardPayouts() {
  const standing = createAsync(() => loadStanding(), { deferStream: true });
  const signedIn = createAsync(() => loadSignedIn(), { deferStream: true });
  const [params] = useSearchParams();
  const submission = useSubmission(startOnboardingAction);

  const desk = () => payoutDesk(standing() ?? null);
  /** The seller has just come back from the rail's hosted form. */
  const returned = () => params.return === "1";
  /** The rail's link expired or was abandoned before it was used. */
  const refreshed = () => params.refresh === "1";

  return (
    <main class="dash">
      <Title>Payouts · Ever Now</Title>
      {/* Private surface, like the rest of the dashboard: a leaked link must not become an
          indexed page. */}
      <Meta name="robots" content="noindex, nofollow" />
      <h1>Payouts</h1>

      {/* The session decides the status; see `loadSignedIn`. */}
      <Show when={signedIn() === false}>
        <HttpStatusCode code={401} />
      </Show>

      <Show
        when={signedIn() !== false}
        fallback={
          <section class="dash-panel">
            <h2>Sign in to set up payouts</h2>
            <p class="dash-note">
              Where your money goes belongs to your account. <a href="/login">Sign in</a> and this
              page will show where yours stands.
            </p>
          </section>
        }
      >
        {/*
          Coming back from the rail. The standing is re-read on every load, so what the desk says
          below is already the NEW state — this notice exists because landing on a page that looks
          identical to the one you left is how a person concludes the last ten minutes did nothing.

          It deliberately does not say "you are all set": the rail decides that, it may still be
          checking, and the desk underneath is where the answer actually is.
        */}
        <Show when={returned()}>
          <p class="dash-note" data-testid="payouts-returned">
            You are back from the payment rail. What it told us is below. If it is still checking,
            nothing more is needed from you.
          </p>
        </Show>

        {/*
          `?refresh=1` is the rail's "this link is no longer usable" return: expired, or opened
          twice. Nothing is wrong with the account and nothing was lost, which is worth saying,
          because the seller's reasonable reading of being bounced back is that they failed.
        */}
        <Show when={refreshed()}>
          <p class="dash-note" data-testid="payouts-refresh">
            That setup link had expired (they last a few minutes). Nothing was lost: start again
            below and you will pick up where you left off.
          </p>
        </Show>

        <section class="dash-panel">
          <h2 data-testid="payouts-headline">{desk().headline}</h2>
          <p data-testid="payouts-detail">{desk().detail}</p>
          <Show when={desk().link}>
            {(link) => (
              <p class="dash-note">
                <a href={link().href} data-testid="payouts-link">
                  {link().label}
                </a>
              </p>
            )}
          </Show>
          <Show when={desk().also}>
            {(also) => (
              <p class="dash-note" data-testid="payouts-also">
                {also().text} <a href={also().href}>{also().label}</a>
              </p>
            )}
          </Show>

          {/*
            The rail's own list of what it still wants. Rendered as it was given — these are
            identifiers the rail's hosted form recognises, and rewording them into friendlier
            English would break the one thing they are useful for, which is matching what the
            seller is about to be shown on the other side.
          */}
          <Show when={desk().outstanding.length > 0}>
            <p class="dash-note">The payment rail still needs:</p>
            <ul data-testid="payouts-outstanding">
              <For each={desk().outstanding}>{(item) => <li>{item}</li>}</For>
            </ul>
          </Show>

          <Show when={desk().action}>
            {(next) => (
              <form action={startOnboardingAction} method="post" class="dash-form payouts-start">
                <label for="payout-country">
                  Where is your account?
                  <select id="payout-country" name="country" required>
                    <For each={PAYOUT_COUNTRIES}>
                      {(country) => <option value={country.code}>{country.name}</option>}
                    </For>
                  </select>
                </label>
                {/*
                  Said before the button, not after it. A seller about to be sent to a third party
                  for their bank details should know that is what is about to happen while they
                  can still decide, which is also the honest reading of FR-032.
                */}
                <p class="dash-note">
                  This takes you to the payment rail's own secure form. Ever Now never sees or
                  stores your bank details, and never holds your money.
                </p>
                <button type="submit" disabled={submission.pending}>
                  {submission.pending ? "Opening the payment rail…" : next().label}
                </button>
                {/*
                  The API's refusal, verbatim — it carries the part the seller can act on, such as
                  a country this deployment does not pay out to. See `server/payouts.ts`.
                */}
                <Show when={submission.result && !submission.result.ok}>
                  <p class="dash-error" role="alert" data-testid="payouts-error">
                    {submission.result?.error}
                  </p>
                </Show>
              </form>
            )}
          </Show>
        </section>

        <p class="dash-note">
          <a href="/dashboard?view=wallet">Back to your wallet</a>
        </p>
      </Show>
    </main>
  );
}
