// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { HttpStatusCode } from "@solidjs/start";
import { type JSX, Show } from "solid-js";

import { pageRefusal, type Scope, type StaffSession } from "~/authority";

/**
 * The page-level gate: renders the page, or refuses it **naming the missing capability**.
 *
 * # Why the refusal names the scope
 *
 * D26's staff set is tiny and known — nine capabilities and, at launch, one person. A bare
 * "forbidden" would leave that person to guess whether the problem is the grant, the factor, or
 * the twelve-hour clock, and the guess would usually be wrong (the factor is the most common
 * cause and the least likely guess). Naming it is help rather than disclosure: nobody reaches this
 * component without already holding a live staff session on this origin.
 *
 * # The status code is real
 *
 * `HttpStatusCode` makes the SSR response a genuine `403`, not a 200 that says "forbidden" in
 * body text. A page that answers 200 to a refusal is the soft-404 failure in a different costume:
 * it lies to anything that reads the status rather than the words — a monitor, a log, a script.
 */
export function Gate(props: {
  session: StaffSession | null;
  scope: Scope;
  title: string;
  children: JSX.Element;
}): JSX.Element {
  const refusal = () => pageRefusal(props.session, props.scope);
  return (
    <Show
      when={refusal() === null}
      fallback={<Refused reason={refusal() ?? ""} scope={props.scope} title={props.title} />}
    >
      {props.children}
    </Show>
  );
}

/** The refusal page itself — one sentence, and the one link that can resolve it. */
function Refused(props: { reason: string; scope: Scope; title: string }): JSX.Element {
  const needsFactor = () => props.reason.includes("second factor");
  return (
    <main class="narrow">
      <HttpStatusCode code={403} />
      <Title>{props.title} — not available to this session — Ever Now admin</Title>
      <h1>{props.title}</h1>
      <div class="banner warn" role="alert">
        <p>{props.reason}</p>
        <Show when={needsFactor()}>
          <p>
            <a href="/2fa">Enrol or present your second factor</a> — every capability stays inert
            until you do.
          </p>
        </Show>
      </div>
      <p class="lede">
        This page needs <code>{props.scope}</code>. Capabilities are granted by a holder of{" "}
        <code>scope.grant</code>, and a granted capability does nothing until the account holding it
        has a second factor enrolled.
      </p>
      <p>
        <a href="/">Back to the desk</a>
      </p>
    </main>
  );
}

/**
 * A disabled control's reason — **the one sentence**, as real text.
 *
 * Deliberately not a `title` attribute: a tooltip is invisible to a screen-reader user, invisible
 * to a keyboard user, and invisible to anyone who did not think to hover over a greyed-out button
 * to find out why it is grey.
 */
export function Reason(props: { children: JSX.Element }): JSX.Element {
  return <span class="reason">{props.children}</span>;
}

/** What the API said when a read failed — its own words, with the status for a bug report. */
export function ReadFailure(props: { status: number; message: string }): JSX.Element {
  return (
    <div class="banner danger" role="alert">
      <p>
        The API refused this read ({props.status}).{" "}
        <Show when={props.message.length > 0}>{props.message}</Show>
      </p>
      <Show when={props.status === 401}>
        <p>
          Your staff session has ended — <a href="/login">sign in again</a>. The limit is twelve
          hours and does not renew on activity.
        </p>
      </Show>
    </div>
  );
}
