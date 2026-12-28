// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import {
  action,
  createAsync,
  query,
  type RouteDefinition,
  redirect,
  useLocation,
  useSearchParams,
  useSubmission,
} from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { For, Show } from "solid-js";

import { waitingPageHref, waitingPageOf } from "~/dashboard/gauzy";
import { GauzyPanel } from "~/dashboard/gauzy-panel";
import { panelCopy, renderIdVerifiedPill } from "~/identity/view";
import { moneyMinor } from "~/market/view";
import { minorToDollars } from "~/money-input";
import type {
  ActionResult,
  IdentityOffer,
  Settings,
  SettingsField,
  SettingsRung,
} from "~/server/my";
import "./dashboard.css";

/**
 * `/dashboard/settings` — the governed settings matrix (spec 017 US3, ab-003; D44/D47/D50).
 *
 * # Everything on this page is a sentence the SERVER wrote
 *
 * That is the design, not a shortcut. Three of the four rules here cannot be held in a browser:
 *
 *  1. **Which rungs are reachable** is `rate × block ≥ the minimum sale` (D46), and D50 rules
 *     that a seller-facing rule requiring arithmetic to state is the wrong rule. So this page
 *     renders `available` and prints `reason` verbatim; it never divides anything. The reason is
 *     ONE sentence, identical on every greyed rung, because a different sentence per rung is a
 *     formula in disguise.
 *  2. **Which fields a running round has frozen** is a fact about auction state. The controls go
 *     `disabled` and say why — and the API refuses the write independently (`refuse_frozen_rewrite`),
 *     because a lock that lives in an attribute is one deleted attribute from gone. The disabled
 *     control is the courtesy; the 409 is the rule.
 *  3. **What state the selling is in** — D47's *listed, not auctioned*, D43's *paused* — is read
 *     off the listing and its round together, so this page cannot disagree with the market
 *     endpoint a buyer is looking at.
 *
 * And the fourth, D44: **every control explains what it decides**, in the seller's own terms, at
 * the point of choosing. Slot size especially — it is the seller choosing which business they are
 * in, so each rung carries its own consequence rather than the ladder sharing one line.
 *
 * # Why the greyed rungs are still rendered
 *
 * A rung that vanished at a low rate would leave the seller looking at a shorter ladder with no
 * idea one existed: an unexplained restriction, which is worse than a visible one. Greyed WITH the
 * reason says both things at once: this exists, and here is what would unlock it.
 */

const loadSettings = query(async () => {
  "use server";
  const { settings } = await import("~/server/my");
  return settings();
}, "my-settings");

/**
 * Whether a live session stands behind this request — asked separately from the settings read,
 * and the difference is the whole of the one-status rule.
 *
 * `settings()` folds THREE states into one `null`: no cookie, a dead cookie, and a signed-in
 * account with no handle yet (the API answers `409` for that last one and the reader is told to
 * claim a handle). The page rendered the same friendly panel for all three and answered **200**,
 * while `/dashboard` — the other door onto the same signed-out wall — answered **401**. Two
 * statuses for one state, on a pair of pages `pages-and-ia.md` lists as one `noindex` logged-in
 * app; an agent following the rule `/docs/api` publishes ("401 for a presented session that is no
 * longer live, and for a money action carrying no credential at all") would read the settings page
 * as a successful read of an empty settings object.
 *
 * So the status is decided by the SESSION and the body is decided by the settings. Signed out is
 * 401 with the sign-in wall; signed in with no handle is 200 with "nothing to configure yet",
 * because that reader is authenticated and the page is genuinely empty for them — which is what
 * 401 would have got wrong in the other direction had it simply been applied to the whole
 * fallback.
 *
 * Only the boolean crosses the wire. The account's id, email and handle stay on the server: this
 * is a status decision, not a payload.
 */
const loadSignedIn = query(async (): Promise<boolean> => {
  "use server";
  const { currentAccount } = await import("~/server/session");
  return (await currentAccount()) !== null;
}, "my-settings-session");

/**
 * Identity verification (spec 026), read beside the matrix rather than inside it: the matrix is
 * the LISTING's terms, and a verification is a fact about the ACCOUNT. `offered: false` — the
 * default, with the flag off — renders nothing at all (FR-039) and costs nothing: `identity()`
 * answers without asking the API.
 */
const loadIdentity = query(async () => {
  "use server";
  const { identity } = await import("~/server/my");
  return identity();
}, "my-identity");

/**
 * The seller's own Gauzy time feed (spec 041: a seller with no workspace keeps its connection
 * here, under `/v1/my/gauzy`). Read beside the matrix for the same reason identity is: it is a
 * fact about the ACCOUNT, not the listing. A deployment without the plugin answers the router's
 * `404`, which the panel turns into one sentence rather than an error. `after` / `before` are the
 * waiting list's page, from the page's own query.
 */
const loadGauzy = query(async (after?: string, before?: string) => {
  "use server";
  const { gauzyFeed } = await import("~/server/gauzy");
  return gauzyFeed("", { after, before });
}, "my-gauzy");

export const route = {
  preload: () => {
    loadSettings();
    loadIdentity();
    loadSignedIn();
    loadGauzy();
  },
} satisfies RouteDefinition;

/**
 * The one write this page owns: the listing terms, submitted as one form.
 *
 * The block arrives as whole minutes off the ladder the server sent, so there is no preset table
 * in this file to drift from `SlotPreset`. A rung the server greyed is `disabled` and cannot be
 * submitted by the form — and if it is submitted anyway, the API's own floor check refuses it.
 */
const saveTermsAction = action(async (form: FormData) => {
  "use server";
  const { upsertListing } = await import("~/server/my");
  const { parseDollarsToMinor } = await import("~/money-input");
  const floor = parseDollarsToMinor(String(form.get("floor") ?? ""));
  if (!floor.ok) return floor;
  const block = Number.parseInt(String(form.get("block_minutes") ?? ""), 10);
  if (!Number.isInteger(block) || block <= 0) {
    return { ok: false as const, error: "pick a block from the ladder" };
  }
  const leadRaw = String(form.get("lead") ?? "0").trim() || "0";
  if (!/^\d{1,5}$/.test(leadRaw)) {
    return { ok: false as const, error: "the start delay is whole minutes, e.g. 0 or 30" };
  }
  return upsertListing(String(form.get("handle") ?? ""), {
    block_minutes: block,
    floor_minor: floor.minor,
    currency: "USD",
    lead_minutes: Number.parseInt(leadRaw, 10),
    escrow: form.get("escrow") === "on",
  });
}, "save-terms");

const setPausedAction = action(async (form: FormData) => {
  "use server";
  const { setPaused } = await import("~/server/my");
  return setPaused(String(form.get("handle") ?? ""), form.get("paused") === "true");
}, "settings-set-paused");

/**
 * Opt in to a paid identity check (spec 026 US1.3). The API prepares the checkout and this
 * redirects to it — the existing `/pay/{id}` page, never a bespoke one — so the price the seller
 * read on the panel and the price they pay are one intent's `charged_minor`. A refusal is the
 * API's own sentence, printed under the control.
 */
const optInIdentityAction = action(async () => {
  "use server";
  const { optInIdentity } = await import("~/server/my");
  const result = await optInIdentity();
  if (result.ok) throw redirect(result.checkout_url);
  return result;
}, "identity-opt-in");

function errorOf(result: ActionResult | undefined): string | null {
  return result && !result.ok ? result.error : null;
}

/** The field with this key, or `undefined` — the matrix is the server's, so nothing is assumed. */
function fieldOf(settings: Settings, key: string): SettingsField | undefined {
  return settings.fields.find((field) => field.key === key);
}

function numberOf(field: SettingsField | undefined, fallback: number): number {
  return typeof field?.value === "number" ? field.value : fallback;
}

/**
 * The explanation block that travels with every control (D44, spec 017 FR-023).
 *
 * Three lines, in the order a seller needs them: what this decides, when a change lands, and —
 * when it is locked — why. The lock reason is `role="status"` rather than a plain paragraph
 * because a control going grey is a state change a screen reader should hear about.
 */
function Explain(props: { field: SettingsField }) {
  return (
    <>
      <p class="dash-note" data-explain={props.field.key}>
        {props.field.explain}
      </p>
      <p class="dash-quiet" data-effective={props.field.key}>
        Takes effect: {props.field.effective}
      </p>
      <Show when={props.field.lock_reason}>
        {(reason) => (
          <p class="note-warn" role="status" data-lock={props.field.key}>
            Locked: {reason()}
          </p>
        )}
      </Show>
    </>
  );
}

/**
 * The block ladder. Every rung the server sent, greyed ones included and disabled.
 *
 * `data-rung`, `data-available` and the printed reason are what the e2e asserts on: the test's
 * job is to prove the SERVER greyed them, and a page that re-derived availability would make that
 * assertion about itself.
 */
function Ladder(props: { field: SettingsField; disabled: boolean }) {
  const rungs = () => props.field.rungs ?? [];
  return (
    <ul class="dash-ladder" data-ladder>
      <For each={rungs()}>
        {(rung: SettingsRung) => (
          <li data-rung={rung.minutes} data-available={rung.available ? "yes" : "no"}>
            <label class="dash-check">
              <input
                type="radio"
                // The SAME name `saveTermsAction` reads and the SAME name it posts to the API
                // (`block_minutes`). It was `block` while the action read `block_minutes`, so every
                // save through this form parsed NaN, answered "pick a block from the ladder" and
                // wrote nothing — a whole page that looked finished and saved none of it.
                name="block_minutes"
                value={rung.minutes}
                checked={rung.minutes === numberOf(props.field, 60)}
                disabled={props.disabled || !rung.available}
              />
              <span class="dash-rung-label">{rung.label}</span>
            </label>
            <span class="dash-quiet dash-rung-explain">{rung.explain}</span>
            {/* The ONE fixed reason, printed verbatim. Never composed here, and never a
                different sentence per rung — that is the rule D50 replaced an equation with. */}
            <Show when={rung.reason}>
              {(reason) => (
                <span class="dash-rung-reason" data-rung-reason>
                  {reason()}
                </span>
              )}
            </Show>
          </li>
        )}
      </For>
    </ul>
  );
}

/** What the selling is doing right now, in the server's own words (D47/D43). */
function SaleState(props: { settings: Settings }) {
  return (
    <section class="dash-panel" data-sale-state={props.settings.sale_state}>
      <h2>Your selling</h2>
      <p class="dash-note">{props.settings.sale_state_note}</p>
      <p class="dash-quiet">
        {/*
          `moneyMinor`, not `minorToDollars`. The latter drops a trailing `.00` because it
          formats a FORM VALUE — a floor field showing "70" rather than "70.00" is right. This is
          display copy, and it has to read identically to the sentence the server puts on every
          greyed rung ("the $5.00 minimum sale"): one number rendered two ways on one page is
          exactly the confusion D50's "one number, nothing to compute" is protecting.
        */}
        The smallest sale on Ever Now is{" "}
        <b data-minimum-sale>
          {moneyMinor(props.settings.minimum_sale_minor, props.settings.currency)}
        </b>
        . One number, the same for every block length and every seller.
      </p>
    </section>
  );
}

/**
 * The identity panel (spec 026 US5): one sentence per state, one control or none, all from
 * `identity/view.ts` — this component prints that table and composes nothing.
 *
 * Rendered only for `offered: true`, which tonight nothing answers: the flag defaults off, and the
 * API has no `/v1/my/identity` route yet. With the flag on and the route absent, `identity()`
 * folds the 404 into `offered: false` and this panel stays absent too — a settings page must not
 * fall over for a feature that is not there.
 */
function IdentityPanel(props: { offer: IdentityOffer }) {
  const copy = () => panelCopy(props.offer);
  const optingIn = useSubmission(optInIdentityAction);
  return (
    <section
      class="dash-panel"
      id="dash-identity"
      data-dash-identity
      data-identity-state={props.offer.state}
    >
      <h2>Identity verification</h2>
      <For each={copy().lines}>{(line) => <p class="dash-note">{line}</p>}</For>
      <Show when={props.offer.state === "verified"}>
        {/* The seller's preview of the mark buyers see — the SAME renderer the profile card and
            the board row will use, so the preview cannot drift from the badge. */}
        <p class="dash-quiet" innerHTML={renderIdVerifiedPill(true)} />
      </Show>
      {/* FR-037: consent to Stripe's terms is Stripe's to collect, on its page; Ever Now links to
          them and claims nothing. */}
      <p class="dash-quiet" data-identity-stripe-terms>
        What you submit on Stripe's page is covered by{" "}
        <a href="https://stripe.com/privacy" rel="noopener">
          Stripe's privacy policy
        </a>
        , not by Ever Now's. Ever Now sees whether the check passed, never the documents.
      </p>
      <Show when={copy().control}>
        {(control) => {
          const c = control();
          return c.kind === "opt_in" ? (
            <form action={optInIdentityAction} method="post" class="dash-inline-form">
              <button type="submit" disabled={optingIn.pending} data-identity-opt-in>
                {c.label}
              </button>
            </form>
          ) : (
            <a href={c.href} data-identity-continue>
              {c.label}
            </a>
          );
        }}
      </Show>
      <Show when={errorOf(optingIn.result)}>
        {(message) => (
          <p class="dash-error" role="alert" data-identity-error>
            {message()}
          </p>
        )}
      </Show>
    </section>
  );
}

export default function DashboardSettings() {
  const settings = createAsync(() => loadSettings(), { deferStream: true });
  const identity = createAsync(() => loadIdentity(), { deferStream: true });
  // `deferStream` for the same reason as the two above: the STATUS depends on it, and a status set
  // after the head has flushed is a status nobody receives.
  const signedIn = createAsync(() => loadSignedIn(), { deferStream: true });
  const [params] = useSearchParams();
  const location = useLocation();
  const gauzy = createAsync(() => {
    const page = waitingPageOf(params);
    return loadGauzy(page.after, page.before);
  });
  const saving = useSubmission(saveTermsAction);
  const pausing = useSubmission(setPausedAction);
  /** The identity record only when the API OFFERS the feature; `undefined` renders nothing. */
  const identityOffer = (): IdentityOffer | undefined => {
    const record = identity();
    if (!record?.offered) return undefined;
    return record;
  };

  return (
    <main class="dash" id="main">
      {/* A middle dot, like every other title on the site (no em dashes a
          reader sees). A browser-tab title is one of the few places a reader sees two pages of
          the product side by side. */}
      <Title>Settings · Ever Now</Title>
      {/* Private surface, like the rest of the dashboard: a leaked link must not become an
          indexed page. */}
      <Meta name="robots" content="noindex, nofollow" />
      <h1>Settings</h1>
      {/*
        One signed-out status: the STATUS, on the same branch the wall renders on. `/dashboard`
        answers 401 signed out; this page answering 200 with an equivalent wall would leave the two doors
        onto one signed-out state disagreeing about the only thing a crawler, a monitor or an agent
        client reads. 401 is the honest answer and it is the one `/docs/api` already documents.

        It is deliberately NOT on the whole fallback: a signed-in seller with no handle also lands
        there (the API answers 409 and `settings()` folds it into the same null), and that reader
        IS authenticated — telling their agent client "unauthorised" would be the same defect
        pointed the other way. The body stays exactly as it was for both.
      */}
      <Show when={signedIn() === false}>
        <HttpStatusCode code={401} />
      </Show>
      <Show
        when={settings()}
        fallback={
          <section class="dash-panel">
            <h2>Nothing to configure yet</h2>
            <p class="dash-note">
              Settings govern the time you sell. <a href="/login">Sign in</a> and claim a handle,
              and they appear here. Your page, rank and links work without them.
            </p>
          </section>
        }
      >
        {(loaded) => {
          const block = () => fieldOf(loaded(), "block");
          const floor = () => fieldOf(loaded(), "floor");
          const lead = () => fieldOf(loaded(), "lead");
          const escrow = () => fieldOf(loaded(), "escrow");
          const paused = () => fieldOf(loaded(), "paused");
          // One frozen flag for the whole form: the four terms are frozen together because they
          // are frozen by one cause — the open round holds all four.
          const frozen = () => block()?.editable === false;
          return (
            <>
              <SaleState settings={loaded()} />

              <section class="dash-panel" id="dash-terms" data-dash-terms>
                <h2>What you sell</h2>
                <form action={saveTermsAction} method="post" class="dash-form">
                  <input type="hidden" name="handle" value={loaded().handle} />

                  <Show when={block()}>
                    {(field) => (
                      <fieldset class="dash-fieldset" disabled={frozen()}>
                        <legend>{field().label}</legend>
                        <Explain field={field()} />
                        {/*
                          Which ladder this is, said out loud. The rungs a seller is offered are
                          their KIND's rungs (D50 §1, D89: a human sells 15 min → month, an agent
                          6 min → day), and a page that silently showed five rows instead of six
                          would read as a bug rather than as a decision the seller made on their
                          profile. So it names the kind and points at where it is changed.
                        */}
                        <p class="dash-quiet" data-ladder-kind={loaded().kind}>
                          These are the blocks{" "}
                          {loaded().kind === "agent"
                            ? "an agent"
                            : loaded().kind === "team"
                              ? "a team"
                              : "a person"}{" "}
                          can sell. <a href="/dashboard?view=profile">Your profile</a> decides
                          which.
                        </p>
                        <Ladder field={field()} disabled={frozen()} />
                      </fieldset>
                    )}
                  </Show>

                  <Show when={floor()}>
                    {(field) => (
                      <fieldset class="dash-fieldset" disabled={frozen()}>
                        <legend>{field().label}</legend>
                        <Explain field={field()} />
                        <span class="field">
                          <label for="settings-floor">Floor (USD)</label>
                          <input
                            id="settings-floor"
                            name="floor"
                            type="text"
                            inputmode="decimal"
                            autocomplete="off"
                            placeholder="e.g. 70"
                            disabled={frozen()}
                            value={
                              typeof field().value === "number"
                                ? minorToDollars(field().value as number)
                                : ""
                            }
                          />
                        </span>
                      </fieldset>
                    )}
                  </Show>

                  <Show when={lead()}>
                    {(field) => (
                      <fieldset class="dash-fieldset" disabled={frozen()}>
                        <legend>{field().label}</legend>
                        <Explain field={field()} />
                        <span class="field">
                          <label for="settings-lead">Start after (minutes)</label>
                          <input
                            id="settings-lead"
                            name="lead"
                            type="text"
                            inputmode="numeric"
                            autocomplete="off"
                            disabled={frozen()}
                            value={String(numberOf(field(), 0))}
                          />
                        </span>
                      </fieldset>
                    )}
                  </Show>

                  <Show when={escrow()}>
                    {(field) => (
                      <fieldset class="dash-fieldset" disabled={frozen()}>
                        <legend>{field().label}</legend>
                        <Explain field={field()} />
                        <label class="dash-check">
                          <input
                            type="checkbox"
                            name="escrow"
                            disabled={frozen()}
                            checked={field().value === true}
                          />
                          Get paid after the work
                        </label>
                      </fieldset>
                    )}
                  </Show>

                  <button type="submit" disabled={saving.pending || frozen()} data-save-terms>
                    Save
                  </button>
                </form>
                <Show when={errorOf(saving.result)}>
                  {(message) => (
                    <p class="dash-error" role="alert" data-terms-error>
                      {message()}
                    </p>
                  )}
                </Show>
              </section>

              {/* Pausing is deliberately OUTSIDE the terms form and outside the freeze: it
                  rewrites nothing a bidder was shown, so an open round does not lock it. */}
              <Show when={paused()}>
                {(field) => (
                  <section class="dash-panel" id="dash-pause" data-dash-pause>
                    <h2>{field().label}</h2>
                    <Explain field={field()} />
                    <form action={setPausedAction} method="post" class="dash-inline-form">
                      <input type="hidden" name="handle" value={loaded().handle} />
                      <input
                        type="hidden"
                        name="paused"
                        value={field().value === true ? "false" : "true"}
                      />
                      <button type="submit" disabled={pausing.pending || !field().editable}>
                        {field().value === true ? "Start selling again" : "Stop selling for now"}
                      </button>
                    </form>
                    <Show when={errorOf(pausing.result)}>
                      {(message) => (
                        <p class="dash-error" role="alert">
                          {message()}
                        </p>
                      )}
                    </Show>
                  </section>
                )}
              </Show>

              {/* Spec 026: absent unless the API says `offered: true` — and tonight nothing
                  does (flag off by default; no route yet). See `IdentityPanel`. */}
              <Show when={identityOffer()}>{(offer) => <IdentityPanel offer={offer()} />}</Show>

              {/* The seller acts on its own feed; the mapping table starts from its own handle. */}
              <GauzyPanel
                testid="settings-gauzy"
                feed={gauzy()}
                scope=""
                canWrite={true}
                workers={[{ kind: "account", ref: loaded().handle }]}
                pageHref={(page) => waitingPageHref(location.pathname, location.search, page)}
              />

              <p class="dash-quiet">
                <a href="/dashboard">Back to the dashboard</a>
              </p>
            </>
          );
        }}
      </Show>
    </main>
  );
}
