// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { createAsync, query } from "@solidjs/router";
import { For, Show, Suspense } from "solid-js";

import { may, SCOPE_PURPOSE, type Scope } from "~/authority";
import { instant, screenHealth } from "~/format";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/` — the desk: what is waiting, what this session can do, and whether the screen is alive.
 *
 * # The one number that is not a count
 *
 * "The screen last answered at T" sits beside the moderation card, and it is the point of this
 * page. D85 §3: *"a silent hold-everything is indistinguishable from a quiet day."* An empty queue
 * with a screen that answered a minute ago and an empty queue with a screen that died at 03:00 are
 * completely different systems, and a desk that rendered them identically would be the outage
 * detector failing at its only job.
 *
 * # The two empty states that are not the same
 *
 * "You hold no capability" and "you hold capabilities but nothing is enrolled" send a person to
 * two different places. The second is by far the more common — a grant lands, nothing works, and
 * the natural conclusion is that the grant failed. This page says otherwise, in one sentence, with
 * the link.
 */

/** The counts behind the cards, each read only if this session may see it. */
const deskCounts = query(async () => {
  "use server";
  const { hasSession } = await import("~/server/session");
  if (!hasSession()) return null;
  const staff = await import("~/server/staff");
  const who = await staff.me();
  if (!who.ok) return null;
  const scopes = who.data.scopes;
  // Only what this session is entitled to. A desk that fetched every queue and hid the ones it
  // could not show would be asking the API for material the session may not have, and relying on
  // the refusal — which is the "public route that just happens to return more for staff" shape
  // D26 §2 warns about, wearing a UI.
  const [moderation, appeals] = await Promise.all([
    scopes.includes("moderation.review") ? staff.moderationQueue(1) : Promise.resolve(null),
    scopes.includes("appeal.rule") ? staff.appeals(1) : Promise.resolve(null),
  ]);
  return {
    moderation:
      moderation?.ok === true
        ? {
            open: moderation.data.open,
            overdue: moderation.data.overdue,
            lastAnswered: moderation.data.screen_last_answered_at,
            screening: moderation.data.screening,
            policyVersion: moderation.data.policy_version,
          }
        : null,
    appeals: appeals?.ok === true ? { open: appeals.data.open } : null,
  };
}, "desk-counts");

export default function Desk() {
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const counts = createAsync(() => deskCounts());
  const health = () => {
    const moderation = counts()?.moderation;
    if (!moderation) return null;
    return screenHealth(moderation.lastAnswered, moderation.screening, new Date());
  };

  return (
    <main>
      <Title>Desk — Ever Now admin</Title>
      <h1>Staff desk</h1>

      <Suspense fallback={<p class="lede">Reading your session…</p>}>
        <Show
          when={session()}
          fallback={
            <>
              {/*
                Three fallbacks, not one. "You hold nothing" and "you are signed out" send a
                person to two different places, and an unreachable API is neither — telling
                somebody to sign in when the API is down produces a working sign-in and the
                same blank desk.
              */}
              <Show when={state()?.kind === "no-capability"}>
                <div class="banner warn">
                  <p>
                    <strong>Your account holds no live capability.</strong> You are signed in — this
                    is not a sign-in problem. Nothing on this desk is available until a holder of{" "}
                    <code>scope.grant</code> grants you something.
                  </p>
                </div>
              </Show>
              <Show when={state()?.kind === "unreachable"}>
                <div class="banner danger" role="alert">
                  <p>
                    <strong>The staff API is unreachable from this server.</strong> Nothing here can
                    be read or decided until it is back. This is not a permissions problem.
                  </p>
                </div>
              </Show>
              <Show when={state()?.kind === "anonymous"}>
                <p class="lede">
                  This is the staff desk for Ever Now. Everything on it is behind a session and a
                  second factor.
                </p>
                <p>
                  <a href="/login">Sign in</a>
                </p>
              </Show>
            </>
          }
        >
          {(who) => (
            <>
              {/* The two empty states, told apart. */}
              <Show when={who().scopes.length === 0}>
                <div class="banner warn">
                  <p>
                    <strong>Your account holds no live capability.</strong> Nothing on this desk is
                    available to it. A holder of <code>scope.grant</code> can grant one.
                  </p>
                </div>
              </Show>
              <Show when={who().scopes.length > 0 && !who().factor.enrolled}>
                <div class="banner warn">
                  <p>
                    <strong>
                      You hold {who().scopes.length}{" "}
                      {who().scopes.length === 1 ? "capability" : "capabilities"}, and none of them
                      work yet.
                    </strong>{" "}
                    A capability is inert until the account holding it has a second factor enrolled
                    (D97). That is the whole difference — the grants themselves are fine.
                  </p>
                  <p>
                    <a href="/2fa">Enrol a second factor</a>
                  </p>
                </div>
              </Show>
              <Show
                when={
                  who().scopes.length > 0 &&
                  who().factor.enrolled &&
                  !who().factor.presented_on_this_session
                }
              >
                <div class="banner warn">
                  <p>
                    <strong>This session has not presented your second factor.</strong> Your
                    capabilities exist; this browser session has not proved it holds them yet.
                  </p>
                  <p>
                    <a href="/2fa">Present your code</a>
                  </p>
                </div>
              </Show>

              <Suspense fallback={<p class="lede">Reading the queues…</p>}>
                <div class="cards">
                  <Show when={may(session(), "moderation.review")}>
                    <div class="card">
                      <span class="n">{counts()?.moderation?.open ?? "—"}</span>
                      <span class="k">
                        held, awaiting a decision
                        <Show when={(counts()?.moderation?.overdue ?? 0) > 0}>
                          {" "}
                          · <span class="pill danger">{counts()?.moderation?.overdue} overdue</span>
                        </Show>
                        <br />
                        <a href="/moderation">Moderation queue</a>
                      </span>
                    </div>
                  </Show>
                  <Show when={may(session(), "appeal.rule")}>
                    <div class="card">
                      <span class="n">{counts()?.appeals?.open ?? "—"}</span>
                      <span class="k">
                        appeals open
                        <br />
                        <a href="/appeals">Appeals</a>
                      </span>
                    </div>
                  </Show>
                  <div class="card">
                    <span class="n">{who().scopes.length}</span>
                    <span class="k">
                      {who().effective
                        ? "capabilities, live on this session"
                        : "capabilities, currently inert"}
                      <br />
                      <a href="/2fa">Second factor</a>
                    </span>
                  </div>
                </div>

                {/* D85 §3's dead-screen tell. */}
                <Show when={health()}>
                  {(state) => (
                    <div
                      class={`banner ${state().level === "ok" ? "plain" : state().level === "warn" ? "warn" : "danger"}`}
                      role={state().level === "ok" ? undefined : "alert"}
                    >
                      <p>
                        <strong>The moderation screen.</strong> {state().line}
                      </p>
                      <Show when={counts()?.moderation?.lastAnswered}>
                        {(at) => (
                          <p class="mono">
                            last answer {instant(at())} · policy{" "}
                            {counts()?.moderation?.policyVersion ?? "unknown"}
                          </p>
                        )}
                      </Show>
                      <Show when={state().level !== "ok"}>
                        <p>
                          Under strict hold every screening failure holds the submission, so a dead
                          screen is a marketplace that publishes nothing. An empty queue does not
                          rule that out — this line does.
                        </p>
                      </Show>
                    </div>
                  )}
                </Show>
              </Suspense>

              <h2>What this session holds</h2>
              <section class="table-wrap" aria-label="What this session holds" tabindex="0">
                <table>
                  <thead>
                    <tr>
                      <th scope="col">Capability</th>
                      <th scope="col">What it is for</th>
                      <th scope="col">On this session</th>
                    </tr>
                  </thead>
                  <tbody>
                    <For each={who().scopes}>
                      {(scope) => (
                        <tr>
                          <td class="mono">{scope}</td>
                          <td>{SCOPE_PURPOSE[scope as Scope] ?? "—"}</td>
                          <td>
                            <Show
                              when={who().effective}
                              fallback={<span class="pill warn">inert</span>}
                            >
                              <span class="pill good">live</span>
                            </Show>
                          </td>
                        </tr>
                      )}
                    </For>
                  </tbody>
                </table>
              </section>
              <p class="reason">
                Session opened {instant(who().session.created_at)} · ends{" "}
                {instant(who().session.expires_at)}. The staff limit is twelve hours and does not
                renew on activity.
              </p>
            </>
          )}
        </Show>
      </Suspense>
    </main>
  );
}
