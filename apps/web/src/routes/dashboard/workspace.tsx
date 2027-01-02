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

import { moneyExact, utcStamp } from "~/board-format";
import { FactorPanel } from "~/dashboard/factor-panel";
import { waitingPageHref, waitingPageOf } from "~/dashboard/gauzy";
import { GauzyPanel } from "~/dashboard/gauzy-panel";
import { PAYOUT_COUNTRIES } from "~/dashboard/payout-countries";
import {
  canSellHours,
  parseSettlement,
  SETTLEMENT_CHOICES,
  SETTLEMENT_FIELDS,
  settlementLine,
  VALIDITY_DAYS,
} from "~/dashboard/settlement";
import {
  isTakeover,
  parseWindows,
  pausedAccounts,
  payeeState,
  receiving,
  releaseWords,
  resumable,
  setupSteps,
  unrouted,
  WORKSPACE_SCOPES,
  windowsText,
} from "~/dashboard/workspace";
import { WorkspaceAccounts } from "~/dashboard/workspace-accounts";
import { WorkspaceTable } from "~/dashboard/workspace-table";
import { TrialRequests } from "~/trials/received";
import "./dashboard.css";
import "./workspace.css";

/**
 * `/dashboard/workspace` — the seller workspace console (spec 034 FR-048, ruling D120).
 *
 * # What it is for
 *
 * A provider's Ever Ops keeps dozens of seller accounts in step through a workspace credential. The
 * people behind it need the same facts and the same controls without a credential: the accounts
 * and their payees, the credentials themselves (minted here and nowhere else), the members, the
 * payees, the operator windows, the sales and payouts, and the audit log. Every control here is a
 * form that posts to an API route the credential could call too, so "the console overrides" is a
 * statement about the API, not about this page (FR-022, FR-025).
 *
 * # Owner-only actions carry the second factor in the form
 *
 * Minting or revoking a credential, inviting a person, onboarding, attaching or detaching a payee
 * ask for the owner's current code only after enrolment. The API checks it; the page only carries it.
 *
 * # Taking a workspace over
 *
 * A workspace may have been set up for its owner before they ever signed in (the roster import,
 * spec 045): the owner's membership is then pending, exactly as an invited person's is, and the
 * seller terms are not accepted. This page is where they accept — the terms linked, a box to tick,
 * one button — and where it then leads them through what is left before the workspace sells and
 * is paid: a payee, a route for every account, and nothing left paused. The
 * same panel serves an ordinary invitation, which had no screen at all.
 *
 * # The Gauzy time feed
 *
 * The workspace's Gauzy connection (spec 041) is `GauzyPanel`, shared with the seller's own
 * settings: owners and admins connect, map and retry without a second factor (the API asks for
 * none on those routes), members read, and a deployment without the plugin gets one sentence.
 */

const loadWorkspaces = query(async () => {
  "use server";
  const { myWorkspaces } = await import("~/server/workspace");
  return myWorkspaces();
}, "workspace-list");

const loadDesk = query(async (workspace: string) => {
  "use server";
  const { workspaceDesk } = await import("~/server/workspace");
  return workspaceDesk(workspace);
}, "workspace-desk");

const loadAccount = query(async (workspace: string, account: string) => {
  "use server";
  const { accountDesk } = await import("~/server/workspace");
  return accountDesk(workspace, account);
}, "workspace-account");

const loadSignedIn = query(async (): Promise<boolean> => {
  "use server";
  const { currentAccount } = await import("~/server/session");
  return (await currentAccount()) !== null;
}, "workspace-session");

/**
 * The workspace's Gauzy time feed (spec 041 FR-014). Its own read, not one more line in the desk:
 * the desk folds every refusal into an empty list, and this one must tell a deployment without
 * the plugin (the router's `404`) from a refusal and from "nothing connected yet". `after` /
 * `before` are the waiting list's page, from the page's own query (`gauzy_after`, `gauzy_before`).
 */
const loadGauzy = query(async (workspace: string, after?: string, before?: string) => {
  "use server";
  const { gauzyFeed } = await import("~/server/gauzy");
  return gauzyFeed(workspace, { after, before });
}, "workspace-gauzy");

export const route = {
  preload: () => {
    loadWorkspaces();
    loadSignedIn();
  },
} satisfies RouteDefinition;

const field = (form: FormData, name: string) => String(form.get(name) ?? "").trim();

const createWorkspaceAction = action(async (form: FormData) => {
  "use server";
  const { createWorkspace } = await import("~/server/workspace");
  const name = field(form, "name");
  if (!name) return { ok: false as const, error: "give the workspace a name" };
  const created = await createWorkspace(name);
  if (!created.ok) return created;
  throw redirect(`/dashboard/workspace?w=${encodeURIComponent(created.value.workspace.id)}`);
}, "workspace-create");

/**
 * Accepts a pending invitation. For a workspace set up for its owner (`takeover`), the box that
 * accepts the Terms of Service must be ticked (`acceptFromForm`).
 */
const acceptAction = action(async (form: FormData) => {
  "use server";
  const { acceptFromForm } = await import("~/server/workspace");
  const id = field(form, "w");
  const accepted = await acceptFromForm(
    id,
    field(form, "takeover") === "1",
    form.get("terms") === "on",
  );
  if (!accepted.ok) return accepted;
  throw redirect(`/dashboard/workspace?w=${encodeURIComponent(id)}`);
}, "workspace-accept");

/** Routes every account that has no payee to one payee that can receive (`routeAll`). */
const routeAllAction = action(async (form: FormData) => {
  "use server";
  const { routeAll } = await import("~/server/workspace");
  return routeAll(field(form, "w"), field(form, "payee"));
}, "workspace-route-all");

/**
 * Resumes every paused account, and reports what the API answered for each (`resumeAll`): put on
 * sale, left paused for want of a payee, or refused for another reason.
 */
const resumeAllAction = action(async (form: FormData) => {
  "use server";
  const { resumeAll } = await import("~/server/workspace");
  return resumeAll(field(form, "w"));
}, "workspace-resume-all");

const mintAction = action(async (form: FormData) => {
  "use server";
  const { mintCredential } = await import("~/server/workspace");
  const scopes = form.getAll("scope").map(String);
  return mintCredential(field(form, "w"), field(form, "name"), scopes, field(form, "code"));
}, "workspace-mint");

const revokeAction = action(async (form: FormData) => {
  "use server";
  const { revokeCredential } = await import("~/server/workspace");
  return revokeCredential(field(form, "w"), field(form, "id"), field(form, "code"));
}, "workspace-revoke");

const inviteAction = action(async (form: FormData) => {
  "use server";
  const { inviteMember } = await import("~/server/workspace");
  return inviteMember(
    field(form, "w"),
    field(form, "email"),
    field(form, "role"),
    field(form, "code"),
  );
}, "workspace-invite");

const onboardAction = action(async (form: FormData) => {
  "use server";
  const { onboardPayee } = await import("~/server/workspace");
  const started = await onboardPayee(field(form, "w"), field(form, "country"), field(form, "code"));
  if (!started.ok) return started;
  throw redirect(started.value.url);
}, "workspace-onboard");

const attachAction = action(async (form: FormData) => {
  "use server";
  const { attachPayee } = await import("~/server/workspace");
  return attachPayee(
    field(form, "w"),
    field(form, "payee"),
    field(form, "terms"),
    field(form, "code"),
  );
}, "workspace-attach");

const detachAction = action(async (form: FormData) => {
  "use server";
  const { detachPayee } = await import("~/server/workspace");
  return detachPayee(field(form, "w"), field(form, "payee"), field(form, "code"));
}, "workspace-detach");

const routeAction = action(async (form: FormData) => {
  "use server";
  const { routeAccount } = await import("~/server/workspace");
  return routeAccount(field(form, "w"), field(form, "account"), field(form, "payee"));
}, "workspace-route");

const settlementAction = action(async (form: FormData) => {
  "use server";
  const { setSettlement } = await import("~/server/workspace");
  const parsed = parseSettlement(
    field(form, SETTLEMENT_FIELDS.settlement),
    field(form, SETTLEMENT_FIELDS.days),
  );
  if (!parsed.ok) return parsed;
  return setSettlement(field(form, "w"), field(form, "account"), parsed.terms);
}, "workspace-settlement");

const stateAction = action(async (form: FormData) => {
  "use server";
  const { setAccountState } = await import("~/server/workspace");
  const change =
    field(form, "change") === "deactivate"
      ? { deactivated: field(form, "value") === "true" }
      : { paused: field(form, "value") === "true" };
  return setAccountState(field(form, "w"), field(form, "account"), change);
}, "workspace-account-state");

const windowsAction = action(async (form: FormData) => {
  "use server";
  const { pushAvailability } = await import("~/server/workspace");
  const parsed = parseWindows(field(form, "windows"));
  if (!parsed.ok) return parsed;
  return pushAvailability(field(form, "w"), field(form, "account"), parsed.windows);
}, "workspace-windows");

/** A refusal from any of the forms, in the API's words. */
function Refusal(props: { result: { ok: boolean; error?: string } | undefined }) {
  return (
    <Show when={props.result && !props.result.ok}>
      <p class="dash-error" role="alert">
        {props.result?.error}
      </p>
    </Show>
  );
}

export default function DashboardWorkspace() {
  const [params] = useSearchParams();
  const location = useLocation();
  const signedIn = createAsync(() => loadSignedIn(), { deferStream: true });
  const list = createAsync(() => loadWorkspaces(), { deferStream: true });
  const chosen = () => {
    const named = typeof params.w === "string" ? params.w : undefined;
    return named ?? list()?.workspaces[0]?.id;
  };
  const desk = createAsync(async () => {
    const id = chosen();
    return id ? loadDesk(id) : undefined;
  });
  const gauzyPage = () => waitingPageOf(params);
  const gauzy = createAsync(async () => {
    const id = chosen();
    const page = gauzyPage();
    return id ? loadGauzy(id, page.after, page.before) : undefined;
  });
  /**
   * Owners and admins act on the Gauzy feed; a member reads it (FR-003). A suspended workspace's
   * feed is read, not changed — the API refuses the write either way, with its own sentence.
   */
  const trialsBefore = () => {
    const before = params.trials_before;
    return typeof before === "string" ? before : undefined;
  };
  const trialsPageHref = (before: string | null) => {
    const query = new URLSearchParams({ w: chosen() ?? "" });
    if (before) query.set("trials_before", before);
    return `?${query}#trial-requests`;
  };
  const canWrite = () => {
    const overview = desk()?.overview;
    const role = overview?.caller.role;
    return (role === "owner" || role === "admin") && overview?.workspace.suspended !== true;
  };
  const closeEditorHref = () => {
    const query = new URLSearchParams(location.search);
    query.delete("account");
    return `/dashboard/workspace?${query}#workspace-accounts`;
  };
  const accountId = () => (typeof params.account === "string" ? params.account : undefined);
  const account = createAsync(async () => {
    const id = chosen();
    const target = accountId();
    return id && target ? loadAccount(id, target) : undefined;
  });
  /** The accounts as far as they are known: empty while loading, and when they could not be read. */
  const accounts = () => desk()?.accounts ?? [];
  /** The desk arrived and the accounts did not, or not all of them: shown, never read as "none". */
  const accountsUnread = () => {
    const loaded = desk();
    return loaded !== undefined && loaded.accounts === null;
  };
  /** The account the editor is open on, when `?account=` names one of this workspace's. */
  const editing = () => {
    const id = accountId();
    return id ? accounts().find((row) => row.id === id) : undefined;
  };

  /** What an owner still has to do before the workspace sells and is paid; empty for anyone else. */
  const steps = () => {
    const loaded = desk();
    return setupSteps(loaded?.overview, loaded?.payees ?? [], loaded ? loaded.accounts : []);
  };
  const isOwner = () => desk()?.overview?.caller.role === "owner";
  const canReadManagement = () => isOwner() || desk()?.overview?.caller.role === "admin";
  const factor = () => desk()?.overview?.caller.second_factor;
  const canManage = () =>
    isOwner() &&
    canWrite() &&
    (!factor()?.staff || factor()?.enrolled) &&
    (!factor()?.enrolled || factor()?.available);
  function FactorField() {
    return (
      <Show when={factor()?.enrolled}>
        <label>
          Your second-factor code
          <input
            class="input"
            name="code"
            inputmode="numeric"
            pattern="[0-9]{6}"
            maxlength="6"
            autocomplete="one-time-code"
            required
          />
        </label>
      </Show>
    );
  }
  const waiting = () => unrouted(accounts());
  const paused = () => pausedAccounts(accounts());
  /** The paused accounts a resume can put on sale: routed to a payee that can receive. */
  const ready = () => resumable(accounts(), desk()?.payees ?? []);
  /** The payees the route forms may offer: the ones that can be paid now. */
  const payable = () => receiving(desk()?.payees ?? []);
  /** Why some paused accounts are not offered a resume: they have nowhere to be paid yet. */
  const waitingForAPayee = () => {
    const waiting = paused().length - ready().length;
    return waiting === 1
      ? "1 needs a payee before sales can resume."
      : `${waiting} need a payee before sales can resume.`;
  };

  const accepted = useSubmission(acceptAction);
  const routedAll = useSubmission(routeAllAction);
  const resumedAll = useSubmission(resumeAllAction);
  const created = useSubmission(createWorkspaceAction);
  const minted = useSubmission(mintAction);
  const revoked = useSubmission(revokeAction);
  const invited = useSubmission(inviteAction);
  const onboarded = useSubmission(onboardAction);
  const attached = useSubmission(attachAction);
  const detached = useSubmission(detachAction);
  const routed = useSubmission(routeAction);
  const settled = useSubmission(settlementAction);
  const stated = useSubmission(stateAction);
  const pushed = useSubmission(windowsAction);

  return (
    <main class="dash workspace">
      <Title>Workspace · Ever Now</Title>
      <Meta name="robots" content="noindex, nofollow" />
      <h1>Seller workspace</h1>

      <Show when={signedIn() === false}>
        <HttpStatusCode code={401} />
      </Show>

      <Show
        when={signedIn() !== false}
        fallback={
          <section class="dash-panel">
            <h2>Sign in to manage a workspace</h2>
            <p class="dash-note">
              A workspace belongs to the people in it.{" "}
              <a href="/login?next=%2Fdashboard%2Fworkspace">Sign in</a> with your own account.
            </p>
          </section>
        }
      >
        {/*
          What is waiting for this person, before anything else: a workspace set up for them, or an
          invitation to somebody else's. Until they accept, nothing below can show it to them.
        */}
        <Show when={list() === null}>
          <p class="dash-error" role="alert">
            Your workspaces could not be loaded. Reload the page to try again.
          </p>
        </Show>
        <For each={list()?.invitations ?? []}>
          {(invitation) => (
            <section
              class="dash-panel"
              data-testid="workspace-invitation"
              data-invitation={invitation.id}
            >
              <Show
                when={isTakeover(invitation)}
                fallback={
                  <>
                    <h2>You are invited to {invitation.name}</h2>
                    <p class="dash-note">
                      As {invitation.role === "admin" ? "an admin" : "a member"}. Until you accept,
                      you see nothing of this workspace and none of its mail reaches you.
                    </p>
                    <form action={acceptAction} method="post" class="dash-form">
                      <input type="hidden" name="w" value={invitation.id} />
                      <button type="submit" disabled={accepted.pending}>
                        Accept the invitation
                      </button>
                    </form>
                  </>
                }
              >
                <h2>{invitation.name} is yours to take over</h2>
                <p class="dash-note">
                  Ever Now staff set this workspace up for you, with its seller accounts. Until you
                  accept, you see nothing of it here and none of its seller mail reaches you.
                </p>
                <p class="dash-note">
                  Accepting makes you its owner and accepts the <a href="/tos">Terms of Service</a>{" "}
                  for every seller account it holds. The version and the time are recorded.
                </p>
                <form action={acceptAction} method="post" class="dash-form">
                  <input type="hidden" name="w" value={invitation.id} />
                  <input type="hidden" name="takeover" value="1" />
                  <label class="dash-check">
                    <input type="checkbox" name="terms" required /> I have read the Terms of Service
                    and accept them for this workspace
                  </label>
                  <button type="submit" disabled={accepted.pending}>
                    Accept and take over
                  </button>
                </form>
              </Show>
              <Refusal result={accepted.result} />
            </section>
          )}
        </For>

        <Show
          when={(list()?.workspaces.length ?? 0) > 0}
          fallback={
            // With a workspace set up for them waiting above, opening a second one is not the
            // next step — a second "Northwind Studio" beside the first is the mistake to avoid. An
            // ordinary invitation hides nothing: anybody can be invited by anybody, and somebody
            // else's invitation must not be the only button a person is left with.
            <section
              class="dash-panel"
              data-testid="workspace-create"
              hidden={!list() || (list()?.invitations ?? []).some(isTakeover)}
            >
              <h2>Open a workspace</h2>
              <p class="dash-note">
                A workspace holds the seller accounts you run — agents, teams, people — under one
                login, one payout destination and one credential for your Ever Ops. Opening it
                accepts the seller terms for every account it will hold.
              </p>
              <form action={createWorkspaceAction} method="post" class="dash-form">
                <label>
                  Name
                  <input class="input" name="name" maxlength="80" required />
                </label>
                <button type="submit" disabled={created.pending}>
                  Open the workspace
                </button>
                <Refusal result={created.result} />
              </form>
            </section>
          }
        >
          {/* The rail sends an owner back here from its form, with one of these two. */}
          <Show when={params.return === "1"}>
            <p class="dash-note" role="status" data-testid="workspace-payee-returned">
              You are back from the payment rail. What it told us is under{" "}
              <a href="#workspace-payees">Payees</a>. If it is still checking, nothing more is
              needed from you.
            </p>
          </Show>
          <Show when={params.refresh === "1"}>
            <p class="dash-note" role="status" data-testid="workspace-payee-refresh">
              That setup link had expired (they last a few minutes). Nothing was lost: start again
              under <a href="#workspace-payees">Payees</a> and you will pick up where you left off.
            </p>
          </Show>

          <Show when={(list()?.workspaces.length ?? 0) > 1}>
            <nav class="dash-panel" aria-label="Your workspaces">
              <For each={list()?.workspaces ?? []}>
                {(ws) => (
                  <a
                    aria-current={chosen() === ws.id ? "page" : undefined}
                    href={`/dashboard/workspace?w=${encodeURIComponent(ws.id)}`}
                  >
                    {ws.name}
                  </a>
                )}
              </For>
            </nav>
          </Show>

          <Show when={desk()?.overview === null}>
            <p class="dash-error" role="alert">
              This workspace could not be loaded.{" "}
              <a href="/dashboard/workspace">Return to your workspace</a>
            </p>
          </Show>
          <Show when={desk()?.overview}>
            {(overview) => (
              <section class="dash-panel" data-testid="workspace-overview">
                <h2>{overview().workspace.name}</h2>
                <p class="dash-note">
                  {overview().accounts} of {overview().limits.accounts} accounts · you are{" "}
                  {overview().caller.role ?? "a member"}
                  <Show when={overview().workspace.suspended}> · suspended by Ever Now</Show>
                </p>
              </section>
            )}
          </Show>

          <Show when={desk()?.overview}>
            <Show when={canWrite() && steps().some((step) => !step.done)}>
              <section class="dash-panel" data-testid="workspace-setup">
                <div class="workspace-heading">
                  <h2>Finish setting up</h2>
                  <span class="dash-quiet">
                    {steps().filter((step) => step.done).length} of {steps().length} complete
                  </span>
                </div>
                <ol class="dash-steps">
                  <For each={steps()}>
                    {(step, index) => (
                      <li data-step={step.key} data-done={step.done ? "yes" : "no"}>
                        <span class="step-index" aria-hidden="true">
                          {step.done ? "✓" : index() + 1}
                        </span>
                        <div>
                          <strong>
                            {step.title}
                            {step.done ? " (done)" : ""}
                          </strong>
                          <p class="dash-note">{step.detail}</p>
                        </div>
                        <Show when={!step.done && step.href}>
                          <a href={step.href}>
                            {step.key === "resume"
                              ? "View accounts"
                              : step.key === "route"
                                ? "Route payouts"
                                : "Set up payee"}
                          </a>
                        </Show>
                      </li>
                    )}
                  </For>
                </ol>
              </section>
            </Show>

            <Show when={isOwner()}>
              <FactorPanel state={factor()} />
            </Show>

            <section class="dash-panel" id="workspace-accounts" data-testid="workspace-accounts">
              <h2>Accounts</h2>
              <Show when={accountsUnread()}>
                <p class="dash-error" role="alert" data-accounts-unread>
                  The accounts could not be read just now, so none are listed and nothing here says
                  they are routed or on sale. Reload the page.
                </p>
              </Show>
              <Show when={canWrite() && paused().length > 0}>
                <form action={resumeAllAction} method="post" class="dash-form">
                  <input type="hidden" name="w" value={chosen() ?? ""} />
                  <p class="dash-note">
                    {paused().length} listed and paused.
                    <Show when={ready().length < paused().length}>
                      {" "}
                      <span data-resume-waiting>
                        {waitingForAPayee()} <a href="#workspace-payees">View payees</a>
                      </span>
                    </Show>
                  </p>
                  <Show when={ready().length > 0}>
                    <button type="submit" disabled={resumedAll.pending}>
                      {ready().length === paused().length
                        ? `Resume selling on all ${ready().length}`
                        : `Resume selling on the ${ready().length} with a payee`}
                    </button>
                  </Show>
                  <Refusal result={resumedAll.result} />
                </form>
              </Show>
              <Show when={resumedAll.result?.ok ? resumedAll.result.value : undefined}>
                {(done) => (
                  <div role="status" data-resume-result>
                    <p class="dash-note">
                      {done().changed} resumed.
                      <Show when={done().waiting > 0}>
                        {" "}
                        {done().waiting === 1
                          ? "1 stays paused: it has no payee that can receive payouts yet. Route it to one, then resume it."
                          : `${done().waiting} stay paused: they have no payee that can receive payouts yet. Route them to one, then resume them.`}
                      </Show>
                    </p>
                    <Show when={done().failed.length > 0}>
                      <p class="dash-error">Not resumed:</p>
                      <ul>
                        <For each={done().failed}>{(line) => <li>{line}</li>}</For>
                      </ul>
                    </Show>
                  </div>
                )}
              </Show>
              <Show when={!accountsUnread()}>
                <WorkspaceAccounts
                  workspace={chosen() ?? ""}
                  accounts={accounts()}
                  payees={desk()?.payees ?? []}
                  canWrite={canWrite()}
                />
              </Show>
            </section>

            <Show when={editing()}>
              {(row) => (
                <section
                  class="dash-panel"
                  id="workspace-editor"
                  data-testid="workspace-account-editor"
                >
                  <div class="workspace-heading">
                    <h2>{row().handle ? `@${row().handle}` : "Account details"}</h2>
                    <a href={closeEditorHref()}>Close</a>
                  </div>
                  <Show when={account()?.listing}>
                    {(listing) => (
                      <p class="dash-note">
                        {settlementLine(listing())} · starts{" "}
                        {listing().start_rule === "operator_slots"
                          ? "in your operator windows"
                          : "after the slots already sold"}
                      </p>
                    )}
                  </Show>

                  <Show
                    when={canWrite() && !row().deactivated && !row().suspended}
                    fallback={<p class="dash-note">This account is read-only.</p>}
                  >
                    <form action={routeAction} method="post" class="dash-form">
                      <input type="hidden" name="w" value={chosen() ?? ""} />
                      <input type="hidden" name="account" value={row().id} />
                      <label>
                        Pay this account's sales to
                        {/* Only a payee that can be paid, as "Route all" offers: the API puts an
                        account on sale only when its payee can receive. */}
                        <select name="payee" required>
                          <For each={payable()}>
                            {(payee) => (
                              <option value={payee.id} selected={payee.id === row().payee}>
                                {payee.label}
                              </option>
                            )}
                          </For>
                        </select>
                      </label>
                      <Show when={payable().length === 0}>
                        <p class="dash-note" data-route-none>
                          No payee here can receive payouts yet. Attach one, or finish its
                          onboarding, under Payees below.
                        </p>
                      </Show>
                      <button type="submit" disabled={routed.pending || payable().length === 0}>
                        Route payouts
                      </button>
                      <Refusal result={routed.result} />
                    </form>

                    <Show
                      when={row().listing_version !== null}
                      fallback={
                        <p class="dash-note">
                          Create a listing for this account before changing its sales status.
                        </p>
                      }
                    >
                      <form action={stateAction} method="post" class="dash-form">
                        <input type="hidden" name="w" value={chosen() ?? ""} />
                        <input type="hidden" name="account" value={row().id} />
                        <input type="hidden" name="change" value="pause" />
                        <input type="hidden" name="value" value={row().paused ? "false" : "true"} />
                        <button type="submit" disabled={stated.pending}>
                          {row().paused ? "Resume selling" : "Pause selling"}
                        </button>
                        <Refusal result={stated.result} />
                      </form>
                    </Show>
                    <Show when={account()?.listing}>
                      {(listing) => (
                        <Show when={canSellHours(listing())}>
                          <form
                            action={settlementAction}
                            method="post"
                            class="dash-form"
                            data-testid="workspace-settlement"
                          >
                            <input type="hidden" name="w" value={chosen() ?? ""} />
                            <input type="hidden" name="account" value={row().id} />
                            <fieldset class="dash-links">
                              <legend>What a buyer gets</legend>
                              <For each={SETTLEMENT_CHOICES}>
                                {(choice) => (
                                  <label class="dash-check">
                                    <input
                                      type="radio"
                                      name={SETTLEMENT_FIELDS.settlement}
                                      value={choice.value}
                                      checked={listing().settlement === choice.value}
                                    />
                                    <span class="dash-check-text">
                                      {choice.label}
                                      <small class="field-hint">{choice.sentence}</small>
                                    </span>
                                  </label>
                                )}
                              </For>
                            </fieldset>
                            <label>
                              Days the hours can be used, from {VALIDITY_DAYS.shortest} to{" "}
                              {VALIDITY_DAYS.longest}
                              <input
                                class="input"
                                name={SETTLEMENT_FIELDS.days}
                                inputmode="numeric"
                                autocomplete="off"
                                value={listing().pool_validity_days ?? VALIDITY_DAYS.usual}
                              />
                            </label>
                            <p class="dash-note">
                              A change holds for the next sale. Hours already sold keep their terms.
                            </p>
                            <button type="submit" disabled={settled.pending}>
                              Save what a buyer gets
                            </button>
                            <Refusal result={settled.result} />
                          </form>
                        </Show>
                      )}
                    </Show>
                    <Show
                      when={account()?.windows}
                      fallback={
                        <Show when={account()?.windows === null}>
                          <p class="dash-error" role="alert">
                            Availability could not be loaded. Reload before editing windows.
                          </p>
                        </Show>
                      }
                    >
                      <form action={windowsAction} method="post" class="dash-form">
                        <input type="hidden" name="w" value={chosen() ?? ""} />
                        <input type="hidden" name="account" value={row().id} />
                        <label class="workspace-windows">
                          Operator windows for the next 14 days — one per line:{" "}
                          <code>start, end, capacity</code>
                          <textarea name="windows" rows="6">
                            {windowsText(account()?.windows ?? [])}
                          </textarea>
                        </label>
                        <p class="dash-note">
                          A booked or held window is kept at what it holds, whatever you push.
                        </p>
                        <button type="submit" disabled={pushed.pending}>
                          Save windows
                        </button>
                        <Refusal result={pushed.result} />
                        <Show when={pushed.result?.ok && pushed.result.value.conflicts.length > 0}>
                          <ul data-testid="workspace-window-conflicts">
                            <For each={pushed.result?.ok ? pushed.result.value.conflicts : []}>
                              {(conflict) => (
                                <li>
                                  {conflict.start_at}: {conflict.reason}
                                </li>
                              )}
                            </For>
                          </ul>
                        </Show>
                      </form>
                    </Show>
                  </Show>
                </section>
              )}
            </Show>

            <section class="dash-panel" id="workspace-payees" data-testid="workspace-payees">
              <h2>Payees</h2>
              <Show
                when={
                  canWrite() &&
                  waiting().length > 0 &&
                  payable().length === 0 &&
                  (desk()?.payees.length ?? 0) > 0
                }
              >
                <p class="dash-note" data-route-waiting>
                  {waiting().length} accounts have no payee, and no payee here can receive payouts
                  yet. Finish its onboarding first: accounts are routed in one go only to a payee
                  that can be paid.
                </p>
              </Show>
              <Show when={canWrite() && waiting().length > 0 && payable().length > 0}>
                <form action={routeAllAction} method="post" class="dash-form">
                  <input type="hidden" name="w" value={chosen() ?? ""} />
                  <label>
                    Pay the {waiting().length} accounts that have no payee to
                    <select name="payee" required>
                      <For each={payable()}>
                        {(payee) => <option value={payee.id}>{payee.label}</option>}
                      </For>
                    </select>
                  </label>
                  <button type="submit" disabled={routedAll.pending}>
                    Route all {waiting().length}
                  </button>
                  <Refusal result={routedAll.result} />
                </form>
              </Show>
              <Show when={routedAll.result?.ok ? routedAll.result.value : undefined}>
                {(done) => (
                  <p class="dash-note" role="status">
                    {done().changed} routed.
                  </p>
                )}
              </Show>
              <WorkspaceTable
                title="Payees"
                headings={["Payee", "Status", "Routing", "Action"]}
                count={desk()?.payees.length ?? 0}
                unavailable={desk()?.unavailable.payees}
                empty="No payees attached yet."
              >
                <For each={desk()?.payees ?? []}>
                  {(payee) => (
                    <tr>
                      <td>{payee.label}</td>
                      <td>{payeeState(payee)}</td>
                      <td>{payee.accounts_routed} accounts</td>
                      <td>
                        <Show when={canManage()}>
                          <form action={detachAction} method="post" class="dash-form">
                            <input type="hidden" name="w" value={chosen() ?? ""} />
                            <input type="hidden" name="payee" value={payee.id} />
                            <FactorField />
                            <button type="submit" disabled={detached.pending}>
                              Detach
                            </button>
                          </form>
                        </Show>
                      </td>
                    </tr>
                  )}
                </For>
              </WorkspaceTable>
              <Refusal result={detached.result} />

              <Show when={canManage()}>
                <form action={onboardAction} method="post" class="dash-form">
                  <input type="hidden" name="w" value={chosen() ?? ""} />
                  <label>
                    Your own payee — where is the account?
                    <select name="country" required>
                      <For each={PAYOUT_COUNTRIES}>
                        {(country) => <option value={country.code}>{country.name}</option>}
                      </For>
                    </select>
                  </label>
                  <FactorField />
                  <p class="dash-note">
                    This takes you to the payment rail's own secure form. Ever Now never sees your
                    bank details.
                  </p>
                  <button type="submit" disabled={onboarded.pending}>
                    Set up your own payee
                  </button>
                  <Refusal result={onboarded.result} />
                </form>

                <Show when={desk()?.unavailable.offers}>
                  <p class="dash-error" role="alert">
                    Payee offers could not be loaded.
                  </p>
                </Show>
                <For each={desk()?.offers ?? []}>
                  {(offer) => (
                    <form action={attachAction} method="post" class="dash-form">
                      <input type="hidden" name="w" value={chosen() ?? ""} />
                      <input type="hidden" name="payee" value={offer.id} />
                      <input type="hidden" name="terms" value={offer.terms.version} />
                      <h3>{offer.label}</h3>
                      <p class="dash-note">{offer.terms.text}</p>
                      <FactorField />
                      <button type="submit" disabled={attached.pending}>
                        Accept and attach
                      </button>
                    </form>
                  )}
                </For>
                <Refusal result={attached.result} />
              </Show>
            </section>

            <Show when={canReadManagement()}>
              <section class="dash-panel" data-testid="workspace-credentials">
                <h2>Credentials</h2>
                <Show when={minted.result?.ok ? minted.result.value : undefined}>
                  {(issued) => (
                    <p class="dash-callout" data-testid="workspace-token" role="status">
                      Copy it now — it is shown once: <code>{issued().token}</code>
                    </p>
                  )}
                </Show>
                <WorkspaceTable
                  title="Credentials"
                  headings={["Name", "Prefix", "Permissions", "Activity", "Action"]}
                  count={desk()?.credentials.length ?? 0}
                  unavailable={desk()?.unavailable.credentials}
                  empty="No credentials issued yet."
                >
                  <For each={desk()?.credentials ?? []}>
                    {(credential) => (
                      <tr>
                        <td>{credential.name}</td>
                        <td>
                          <code>{credential.prefix}…</code>
                        </td>
                        <td>{credential.scopes.join(", ")}</td>
                        <td>
                          {credential.revoked_at
                            ? "Revoked"
                            : credential.last_used_at
                              ? `Last used ${utcStamp(credential.last_used_at)}`
                              : "Never used"}
                        </td>
                        <td>
                          <Show when={canManage() && !credential.revoked_at}>
                            <form action={revokeAction} method="post" class="dash-form">
                              <input type="hidden" name="w" value={chosen() ?? ""} />
                              <input type="hidden" name="id" value={credential.id} />
                              <FactorField />
                              <button type="submit" disabled={revoked.pending}>
                                Revoke
                              </button>
                            </form>
                          </Show>
                        </td>
                      </tr>
                    )}
                  </For>
                </WorkspaceTable>
                <Refusal result={revoked.result} />
                <Show when={canManage()}>
                  <form action={mintAction} method="post" class="dash-form">
                    <input type="hidden" name="w" value={chosen() ?? ""} />
                    <label>
                      Name
                      <input class="input" name="name" maxlength="60" required />
                    </label>
                    <fieldset class="dash-fieldset workspace-scopes">
                      <legend>What it may do</legend>
                      <For each={WORKSPACE_SCOPES}>
                        {(scope) => (
                          <label>
                            <input type="checkbox" name="scope" value={scope.token} /> {scope.label}
                          </label>
                        )}
                      </For>
                    </fieldset>
                    <FactorField />
                    <button type="submit" disabled={minted.pending}>
                      Mint a credential
                    </button>
                    <Refusal result={minted.result} />
                  </form>
                </Show>
              </section>
            </Show>
            <section class="dash-panel" data-testid="workspace-members">
              <h2>People</h2>
              <WorkspaceTable
                title="People"
                headings={["Email", "Role", "Status"]}
                count={desk()?.members.length ?? 0}
                unavailable={desk()?.unavailable.members}
                empty="No members to show."
              >
                <For each={desk()?.members ?? []}>
                  {(member) => (
                    <tr>
                      <td>{member.email ?? member.account_id}</td>
                      <td>{member.role}</td>
                      <td>{member.accepted ? "Active" : "Invited"}</td>
                    </tr>
                  )}
                </For>
              </WorkspaceTable>
              <Show when={canManage()}>
                <form action={inviteAction} method="post" class="dash-form">
                  <input type="hidden" name="w" value={chosen() ?? ""} />
                  <label>
                    E-mail
                    <input class="input" name="email" type="email" required />
                  </label>
                  <label>
                    Role
                    <select name="role">
                      <option value="admin">Admin</option>
                      <option value="member">Member (reads only)</option>
                    </select>
                  </label>
                  <FactorField />
                  <button type="submit" disabled={invited.pending}>
                    Invite
                  </button>
                  <Refusal result={invited.result} />
                </form>
              </Show>
            </section>

            {/* Applications carry people's addresses, so the API shows them to owners and admins. */}
            <Show when={canReadManagement() && chosen()}>
              {(workspace) => (
                <TrialRequests
                  desk={{ kind: "workspace", id: workspace() }}
                  offered={false}
                  canWrite={canWrite()}
                  before={trialsBefore()}
                  pageHref={trialsPageHref}
                />
              )}
            </Show>

            <section class="dash-panel" data-testid="workspace-sales">
              <h2>Sales</h2>
              <WorkspaceTable
                title="Sales"
                headings={["Seller", "Start", "Amount", "Status"]}
                count={desk()?.sales.length ?? 0}
                unavailable={desk()?.unavailable.sales}
                empty="No sales yet."
              >
                <For each={desk()?.sales ?? []}>
                  {(sale) => (
                    <tr>
                      <td>@{sale.seller_handle}</td>
                      <td>{utcStamp(sale.scheduled_start)}</td>
                      <td>{moneyExact(sale.amount_minor, sale.currency)}</td>
                      <td>{releaseWords(sale.release_state)}</td>
                    </tr>
                  )}
                </For>
              </WorkspaceTable>
            </section>

            <section class="dash-panel" data-testid="workspace-payouts">
              <h2>Payouts</h2>
              <WorkspaceTable
                title="Payouts"
                headings={["Seller", "Amount", "Status", "Booked"]}
                count={desk()?.transfers.length ?? 0}
                unavailable={desk()?.unavailable.transfers}
                empty="No payouts yet."
              >
                <For each={desk()?.transfers ?? []}>
                  {(transfer) => (
                    <tr>
                      <td>@{transfer.seller_handle}</td>
                      <td>{moneyExact(transfer.amount_minor, transfer.currency)}</td>
                      <td>{transfer.rail_state}</td>
                      <td>{utcStamp(transfer.booked_at)}</td>
                    </tr>
                  )}
                </For>
              </WorkspaceTable>
            </section>

            <GauzyPanel
              testid="workspace-gauzy"
              feed={gauzy()}
              scope={chosen() ?? ""}
              canWrite={canWrite()}
              workers={(desk()?.accounts ?? []).flatMap((row) =>
                row.handle ? [{ kind: "account", ref: row.handle }] : [],
              )}
              pageHref={(page) => waitingPageHref(location.pathname, location.search, page)}
            />

            <Show when={canReadManagement()}>
              <section class="dash-panel" data-testid="workspace-audit">
                <h2>Audit log</h2>
                <WorkspaceTable
                  title="Audit log"
                  headings={["Time", "Actor", "Action", "Target"]}
                  count={desk()?.audit.length ?? 0}
                  unavailable={desk()?.unavailable.audit}
                  empty="No activity yet."
                >
                  <For each={desk()?.audit ?? []}>
                    {(row) => (
                      <tr>
                        <td>{utcStamp(row.at)}</td>
                        <td>{row.actor_kind}</td>
                        <td>{row.action}</td>
                        <td>{row.target ?? "—"}</td>
                      </tr>
                    )}
                  </For>
                </WorkspaceTable>
              </section>
            </Show>
          </Show>
        </Show>
      </Show>
    </main>
  );
}
