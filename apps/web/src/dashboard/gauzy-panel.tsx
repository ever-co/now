// SPDX-License-Identifier: Apache-2.0
import { action, useSubmission } from "@solidjs/router";
import { createEffect, For, Match, Show, Switch } from "solid-js";

import { utcStamp } from "~/market/view";
import type { Outcome } from "~/server/workspace";
import {
  backlogLine,
  clearToken,
  connectedLine,
  connectFinished,
  connectFromForm,
  DISCONNECTED_LINE,
  employeeLabel,
  GAUZY_FIELDS,
  GAUZY_OFF,
  GAUZY_WORKER_KINDS,
  type GauzyEmployeeList,
  type GauzyFeed,
  mappedEmployee,
  mappedLine,
  mappingRows,
  partialEmployeesLine,
  recordStateLabel,
  retriedLine,
  statusWords,
  typedEmployeeLine,
  UNMAPPED_LINE,
  type WaitingPage,
  waitingListLine,
  workerLabel,
} from "./gauzy";

/**
 * The Gauzy time feed panel (spec 041 FR-014, FR-003): one component, drawn in the
 * workspace console for a workspace's feed and in the seller's settings for a seller's own.
 *
 * # What it shows
 *
 * The connection's state and why, where it writes, the last write, the backlog (with the records
 * held for a buyer's refusal window), the records waiting for a person — `needs_mapping`, `parked`
 * and `blocked_by_existing_time`, each with its reason — and the mapping table. Every value from
 * the API is rendered as TEXT (Solid escapes it): Gauzy's messages, employee names and worker refs
 * come from systems this page does not control, and none of them is ever `innerHTML`.
 *
 * # Who acts
 *
 * Owners and admins of a workspace, and a seller on its own feed, get the forms; a member reads.
 * Hiding a form is the courtesy — the API refuses a member's write (`403`) and every credential
 * (`console_only`) on its own, and its sentence is what the page prints.
 *
 * # Without JavaScript
 *
 * Every control is a `<form method="post">` on a server action, like the rest of the console:
 * with script off the browser posts it, SolidStart answers with a redirect back to the page and a
 * `flash` cookie, and the page renders the result. That cookie holds every posted field, which is
 * why the connect action's whole body is `connectFromForm`, whose first act takes the refresh token
 * out of the form.
 *
 * # Off
 *
 * A deployment without the plugin answers the read with the router's `404`; the panel then says
 * so in one sentence and draws no form — not an error, because nothing is wrong.
 *
 * # Picking an employee, paging, removing
 *
 * The mapping forms pick the employee from the organisation's list (`GET …/gauzy/employees`, read
 * through the stored connection); only when that list cannot be read do they take a typed id, with
 * the API's sentence saying why. The waiting records come a page at a time, and "Previous" / "Next"
 * are plain links to the same page with the cursor in its query, so they page with script off. A
 * mapped worker's row carries "Remove", a form like the others.
 */

/** Connect, or reconnect: the API runs the test call, then stores the token sealed. */
export const gauzyConnectAction = action(async (form: FormData) => {
  "use server";
  // ONE statement, and it must stay one: `connectFromForm` takes the token out of this very object
  // before it loads or runs anything, because the no-JS path copies the posted fields into its
  // `flash` cookie from here even when the import or the connect throws. Anything placed above
  // this line runs while the token is still in the form (`gauzy-console.ssr.test.tsx` holds it).
  return connectFromForm(form, async () => (await import("~/server/gauzy")).connectGauzy);
}, "gauzy-connect");

export const gauzyMapAction = action(async (form: FormData) => {
  "use server";
  const { mapGauzyWorker } = await import("~/server/gauzy");
  return mapGauzyWorker(form);
}, "gauzy-map");

export const gauzyRetryAction = action(async (form: FormData) => {
  "use server";
  const { retryGauzy } = await import("~/server/gauzy");
  return retryGauzy(form);
}, "gauzy-retry");

export const gauzyRemoveAction = action(async (form: FormData) => {
  "use server";
  const { removeGauzyMapping } = await import("~/server/gauzy");
  return removeGauzyMapping(form);
}, "gauzy-remove");

export const gauzyDisconnectAction = action(async (form: FormData) => {
  "use server";
  const { disconnectGauzy } = await import("~/server/gauzy");
  return disconnectGauzy(form);
}, "gauzy-disconnect");

/** An action's answer: the success line, or the refusal in the API's words. */
function Said<T>(props: { result: Outcome<T> | undefined; line: (value: T) => string }) {
  return (
    <Show when={props.result} keyed>
      {(result) =>
        result.ok ? (
          <p class="dash-note" role="status">
            {props.line(result.value)}
          </p>
        ) : (
          <p class="dash-error" role="alert">
            {result.error}
          </p>
        )
      }
    </Show>
  );
}

/**
 * The employee field of a mapping form: a picker over the organisation's employees, with "Or
 * another employee id" beside it for anyone the list does not hold (a partial list, an employee
 * added since), or the typed id alone when the list could not be read. A mapped employee the list
 * no longer names stays selectable, so saving the row's project does not silently move its worker.
 * The picker is not `required`: the other id may be the answer, and the API refuses a mapping with
 * neither.
 */
function EmployeeField(props: {
  readonly list: GauzyEmployeeList | undefined;
  readonly current: string | null;
}) {
  const listed = () => (props.list?.kind === "listed" ? props.list.employees : undefined);
  const unknown = () => {
    const current = props.current;
    return current && !listed()?.some((employee) => employee.id === current) ? current : undefined;
  };
  return (
    <Show
      when={listed()}
      fallback={
        <label>
          Employee id
          <input
            name={GAUZY_FIELDS.employee}
            value={props.current ?? ""}
            maxlength="100"
            autocomplete="off"
            spellcheck="false"
            required
          />
        </label>
      }
    >
      {(employees) => (
        <>
          <label>
            Employee
            <select name={GAUZY_FIELDS.employee} data-gauzy-employee-picker>
              <option value="" selected={!props.current}>
                Pick an employee
              </option>
              <Show when={unknown()}>
                {(id) => (
                  <option value={id()} selected>
                    {id()} (not in Gauzy's list now)
                  </option>
                )}
              </Show>
              <For each={employees()}>
                {(employee) => (
                  <option value={employee.id} selected={employee.id === props.current}>
                    {employeeLabel(employee)}
                  </option>
                )}
              </For>
            </select>
          </label>
          <label>
            Or another employee id
            <input
              name={GAUZY_FIELDS.employeeOther}
              maxlength="100"
              autocomplete="off"
              spellcheck="false"
              data-gauzy-employee-other
            />
          </label>
        </>
      )}
    </Show>
  );
}

export type GauzyPanelProps = {
  /** The read; `undefined` while there is none to show (no workspace chosen). */
  readonly feed: GauzyFeed | undefined;
  /** The workspace id, or `""` for the signed-in seller's own feed. */
  readonly scope: string;
  /** Whether the forms are drawn: a workspace's owner or admin, or the seller itself. */
  readonly canWrite: boolean;
  /** The workers the mapping table lists before any mapping exists. */
  readonly workers: readonly { kind: string; ref: string }[];
  /** The section's `data-testid`, so each page names its own. */
  readonly testid?: string;
  /** The page's own URL showing another page of the waiting list (its query kept). */
  readonly pageHref?: (page: WaitingPage) => string;
};

export function GauzyPanel(props: GauzyPanelProps) {
  const connecting = useSubmission(gauzyConnectAction);
  const mapping = useSubmission(gauzyMapAction);
  const retrying = useSubmission(gauzyRetryAction);
  const disconnecting = useSubmission(gauzyDisconnectAction);
  const removing = useSubmission(gauzyRemoveAction);

  let connectForm: HTMLFormElement | undefined;
  // With script on, the page does not reload after a connect, so the typed token would stay in
  // the field. Every answer (accepted, refused or thrown: a refused test may have spent it too)
  // empties the token field and only that one, so the URL, tenant and organisation the person
  // typed stay. (Without script the browser reloads the page, and the field is drawn empty: it
  // never carries a `value`.)
  createEffect(() => {
    if (connectFinished(connecting)) clearToken(connectForm);
  });

  const read = () => (props.feed?.kind === "connected" ? props.feed.read : undefined);
  const employees = () => (props.feed?.kind === "connected" ? props.feed.employees : undefined);
  const typedReason = () => {
    const list = employees();
    return list?.kind === "typed" ? list.reason : undefined;
  };
  const partial = () => {
    const list = employees();
    return list?.kind === "listed" && !list.complete ? list : undefined;
  };
  const unread = () => (props.feed?.kind === "unread" ? props.feed.error : undefined);
  const pages = () => {
    const page = read()?.attention_page;
    return page && (page.previous || page.next) ? page : undefined;
  };
  const state = () => {
    const feed = props.feed;
    if (!feed) return "";
    return feed.kind === "connected" ? feed.read.connection.status : feed.kind;
  };
  const whose = () => (props.scope ? "this workspace's" : "your");
  const rows = () => mappingRows(props.workers, read()?.mappings ?? [], read()?.attention ?? []);
  const retryable = () => (read()?.parked ?? 0) + (read()?.blocked_by_existing_time ?? 0);

  return (
    <Show when={props.feed}>
      {(feed) => (
        <section
          class="dash-panel"
          id="gauzy"
          data-testid={props.testid}
          data-gauzy-feed
          data-gauzy-state={state()}
        >
          <h2>Gauzy time feed</h2>
          <Switch>
            <Match when={feed().kind === "off"}>
              <p class="dash-note" data-gauzy-off>
                {GAUZY_OFF}
              </p>
            </Match>
            <Match when={unread()}>
              {(error) => (
                <p class="dash-error" role="alert" data-gauzy-unread>
                  The Gauzy feed could not be read: {error()}
                </p>
              )}
            </Match>
            <Match when={feed().kind === "none" || feed().kind === "connected"}>
              <p class="dash-note">
                Each block {props.scope ? "this workspace's accounts sell" : "you sell"}, and each
                usage report a buyer accepts, becomes one time log in {whose()} Gauzy, written once.
                A later correction updates that log instead of adding another.
              </p>

              <Show when={read()}>
                {(loaded) => (
                  <>
                    <dl class="dash-facts" data-gauzy-facts>
                      <div class="fact">
                        <dt>State</dt>
                        <dd data-gauzy-status={loaded().connection.status}>
                          {statusWords(loaded().connection.status).label}
                          <Show when={statusWords(loaded().connection.status).sentence}>
                            {(sentence) => <>. {sentence()}</>}
                          </Show>
                        </dd>
                      </div>
                      <Show when={loaded().connection.status_reason}>
                        {(reason) => (
                          <div class="fact">
                            <dt>Why</dt>
                            <dd data-gauzy-status-reason>{reason()}</dd>
                          </div>
                        )}
                      </Show>
                      <div class="fact">
                        <dt>Since</dt>
                        <dd>{utcStamp(loaded().connection.status_since)}</dd>
                      </div>
                      <div class="fact">
                        <dt>Gauzy</dt>
                        <dd>
                          {loaded().connection.api_url} · organisation{" "}
                          {loaded().connection.organization_id} · tenant{" "}
                          {loaded().connection.tenant_id}
                        </dd>
                      </div>
                      <div class="fact">
                        <dt>Default project</dt>
                        <dd>{loaded().connection.default_project_id ?? "None"}</dd>
                      </div>
                      <div class="fact">
                        <dt>Token</dt>
                        <dd>Stored encrypted. Ever Now never shows it again.</dd>
                      </div>
                      <div class="fact">
                        <dt>Last write</dt>
                        <dd data-gauzy-last-write>
                          {loaded().connection.last_write_at
                            ? utcStamp(loaded().connection.last_write_at as string)
                            : "Nothing written yet"}
                        </dd>
                      </div>
                      <div class="fact">
                        <dt>Backlog</dt>
                        <dd data-gauzy-backlog>{backlogLine(loaded())}</dd>
                      </div>
                      <div class="fact">
                        <dt>Written</dt>
                        <dd>
                          {loaded().written} in Gauzy · {loaded().corrected_to_zero} corrected to
                          zero
                        </dd>
                      </div>
                      <div class="fact">
                        <dt>Waiting</dt>
                        <dd data-gauzy-waiting>
                          {loaded().needs_mapping} for a mapping · {loaded().parked} parked ·{" "}
                          {loaded().blocked_by_existing_time} blocked by time already in Gauzy
                        </dd>
                      </div>
                    </dl>

                    <Show when={loaded().attention.length > 0}>
                      <h3>Records waiting for a person</h3>
                      <p class="dash-quiet">
                        {waitingListLine(loaded())} A record waiting for a mapping is written once
                        its worker is mapped; a parked or blocked one goes back to the writer when
                        it is retried.
                      </p>
                      <div class="dash-scroll" tabindex="0">
                        <table class="dash-table">
                          <thead>
                            <tr>
                              <th scope="col">State</th>
                              <th scope="col">Worker</th>
                              <th scope="col">Day</th>
                              <th scope="col">Minutes</th>
                              <th scope="col">Why</th>
                            </tr>
                          </thead>
                          <tbody>
                            <For each={loaded().attention}>
                              {(record) => (
                                <tr data-gauzy-attention={record.state}>
                                  <td>{recordStateLabel(record.state)}</td>
                                  <td>{workerLabel(record.worker_kind, record.worker_ref)}</td>
                                  <td>{record.billing_day}</td>
                                  <td>{record.minutes}</td>
                                  <td data-gauzy-reason>{record.reason ?? ""}</td>
                                </tr>
                              )}
                            </For>
                          </tbody>
                        </table>
                      </div>
                    </Show>
                    <Show when={pages()}>
                      {(page) => (
                        <p class="dash-note" data-gauzy-pages>
                          <Show when={page().previous}>
                            {(cursor) => (
                              <a
                                href={props.pageHref?.({ before: cursor() }) ?? "#gauzy"}
                                rel="prev"
                                data-gauzy-previous
                              >
                                Previous
                              </a>
                            )}
                          </Show>
                          <Show when={page().previous && page().next}> · </Show>
                          <Show when={page().next}>
                            {(cursor) => (
                              <a
                                href={props.pageHref?.({ after: cursor() }) ?? "#gauzy"}
                                rel="next"
                                data-gauzy-next
                              >
                                Next
                              </a>
                            )}
                          </Show>
                        </p>
                      )}
                    </Show>

                    <Show when={props.canWrite && retryable() > 0}>
                      <form
                        action={gauzyRetryAction}
                        method="post"
                        class="dash-inline-form"
                        data-gauzy-retry
                      >
                        <input type="hidden" name={GAUZY_FIELDS.scope} value={props.scope} />
                        <button type="submit" disabled={retrying.pending}>
                          Retry parked records
                        </button>
                      </form>
                    </Show>
                    <Said result={retrying.result} line={(value) => retriedLine(value.retried)} />

                    <h3>Who is who in Gauzy</h3>
                    <p class="dash-quiet">
                      Each worker's time goes to the Gauzy employee mapped here, under the mapping's
                      project or the default one. A worker with no mapping keeps its records
                      waiting; they are written once it is mapped.
                    </p>
                    <Show when={props.canWrite && typedReason()}>
                      {(reason) => (
                        <p class="dash-quiet" data-gauzy-typed-employee>
                          {typedEmployeeLine(reason())}
                        </p>
                      )}
                    </Show>
                    <Show when={props.canWrite && partial()}>
                      {(list) => (
                        <p class="dash-quiet" data-gauzy-partial-employees>
                          {partialEmployeesLine(list())}
                        </p>
                      )}
                    </Show>
                    <div class="dash-scroll" tabindex="0">
                      <table class="dash-table" data-gauzy-mappings>
                        <thead>
                          <tr>
                            <th scope="col">Worker</th>
                            <th scope="col">Gauzy employee</th>
                            <th scope="col">Project</th>
                            <Show when={props.canWrite}>
                              <th scope="col">Change</th>
                            </Show>
                          </tr>
                        </thead>
                        <tbody>
                          <For each={rows()}>
                            {(row) => (
                              <tr data-gauzy-mapping-row={`${row.kind}:${row.ref}`}>
                                <td>
                                  {workerLabel(row.kind, row.ref)}
                                  <Show when={row.waiting > 0}> · {row.waiting} waiting</Show>
                                </td>
                                <td>
                                  {row.employee_id
                                    ? mappedEmployee(row.employee_id, employees())
                                    : "Not mapped"}
                                </td>
                                <td>
                                  {row.project_id ?? (row.employee_id ? "Default project" : "")}
                                </td>
                                <Show when={props.canWrite}>
                                  <td>
                                    <form
                                      action={gauzyMapAction}
                                      method="post"
                                      class="dash-inline-form"
                                      aria-label={`Map ${workerLabel(row.kind, row.ref)}`}
                                      data-gauzy-map
                                    >
                                      <input
                                        type="hidden"
                                        name={GAUZY_FIELDS.scope}
                                        value={props.scope}
                                      />
                                      <input
                                        type="hidden"
                                        name={GAUZY_FIELDS.workerKind}
                                        value={row.kind}
                                      />
                                      <input
                                        type="hidden"
                                        name={GAUZY_FIELDS.workerRef}
                                        value={row.ref}
                                      />
                                      <EmployeeField list={employees()} current={row.employee_id} />
                                      <label>
                                        Project id
                                        <input
                                          name={GAUZY_FIELDS.project}
                                          value={row.project_id ?? ""}
                                          maxlength="100"
                                          autocomplete="off"
                                          spellcheck="false"
                                        />
                                      </label>
                                      <button type="submit" disabled={mapping.pending}>
                                        Save
                                      </button>
                                    </form>
                                    <Show when={row.employee_id}>
                                      <form
                                        action={gauzyRemoveAction}
                                        method="post"
                                        class="dash-inline-form"
                                        aria-label={`Remove the mapping of ${workerLabel(row.kind, row.ref)}`}
                                        data-gauzy-unmap
                                      >
                                        <input
                                          type="hidden"
                                          name={GAUZY_FIELDS.scope}
                                          value={props.scope}
                                        />
                                        <input
                                          type="hidden"
                                          name={GAUZY_FIELDS.workerKind}
                                          value={row.kind}
                                        />
                                        <input
                                          type="hidden"
                                          name={GAUZY_FIELDS.workerRef}
                                          value={row.ref}
                                        />
                                        <button type="submit" disabled={removing.pending}>
                                          Remove
                                        </button>
                                      </form>
                                    </Show>
                                  </td>
                                </Show>
                              </tr>
                            )}
                          </For>
                        </tbody>
                      </table>
                    </div>
                    <Said result={mapping.result} line={(value) => mappedLine(value.released)} />
                    <Said result={removing.result} line={() => UNMAPPED_LINE} />

                    <Show when={props.canWrite}>
                      <form
                        action={gauzyMapAction}
                        method="post"
                        class="dash-form"
                        data-gauzy-map-other
                      >
                        <input type="hidden" name={GAUZY_FIELDS.scope} value={props.scope} />
                        <label>
                          Map another worker
                          <select name={GAUZY_FIELDS.workerKind}>
                            <For each={GAUZY_WORKER_KINDS}>
                              {(kind) => (
                                <option value={kind.token} selected={kind.token === "member"}>
                                  {kind.label}
                                </option>
                              )}
                            </For>
                          </select>
                        </label>
                        <label>
                          Name or ref
                          <input
                            name={GAUZY_FIELDS.workerRef}
                            maxlength="200"
                            autocomplete="off"
                            spellcheck="false"
                            required
                          />
                        </label>
                        <EmployeeField list={employees()} current={null} />
                        <label>
                          Project id (optional)
                          <input
                            name={GAUZY_FIELDS.project}
                            maxlength="100"
                            autocomplete="off"
                            spellcheck="false"
                          />
                        </label>
                        <button type="submit" disabled={mapping.pending}>
                          Map
                        </button>
                        <p class="dash-quiet">
                          A team member is named by their handle, or by their position when they
                          have none; an agent instance by the ref its usage reports carry.
                        </p>
                      </form>
                    </Show>
                  </>
                )}
              </Show>

              <Show when={props.canWrite}>
                <h3>{read() ? "Reconnect Gauzy" : "Connect Gauzy"}</h3>
                <form
                  ref={connectForm}
                  action={gauzyConnectAction}
                  method="post"
                  class="dash-form"
                  autocomplete="off"
                  data-gauzy-connect
                >
                  <input type="hidden" name={GAUZY_FIELDS.scope} value={props.scope} />
                  <label>
                    Gauzy API URL
                    <input
                      name={GAUZY_FIELDS.apiUrl}
                      type="url"
                      maxlength="300"
                      placeholder="https://api.gauzy.example"
                      value={read()?.connection.api_url ?? ""}
                      required
                    />
                  </label>
                  <label>
                    Tenant id
                    <input
                      name={GAUZY_FIELDS.tenant}
                      maxlength="100"
                      spellcheck="false"
                      value={read()?.connection.tenant_id ?? ""}
                      required
                    />
                  </label>
                  <label>
                    Organisation id
                    <input
                      name={GAUZY_FIELDS.organization}
                      maxlength="100"
                      spellcheck="false"
                      value={read()?.connection.organization_id ?? ""}
                      required
                    />
                  </label>
                  <label>
                    Default project id (optional)
                    <input
                      name={GAUZY_FIELDS.defaultProject}
                      maxlength="100"
                      spellcheck="false"
                      value={read()?.connection.default_project_id ?? ""}
                    />
                  </label>
                  <label>
                    The connector user's refresh token
                    {/* Never given a `value`: the token goes in, and nothing puts it back. */}
                    {/* `new-password`, not `off`: Chrome ignores `off` on a password field and
                        offers to save it. The three `data-*` ask 1Password, LastPass and Bitwarden
                        to leave it alone too — a refresh token is spent on use, never a login. */}
                    <input
                      name={GAUZY_FIELDS.token}
                      type="password"
                      maxlength="4096"
                      autocomplete="new-password"
                      spellcheck="false"
                      data-1p-ignore
                      data-lpignore="true"
                      data-bwignore
                      required
                    />
                  </label>
                  <p class="dash-quiet" data-gauzy-token-note>
                    Connecting tests this token at once. Gauzy replaces a refresh token every time
                    it is used, so the one you paste is spent by the test: if the connection is
                    refused, sign in to Gauzy as the connector user again and paste a fresh one.
                    Ever Now keeps the token encrypted and never shows it again.
                  </p>
                  <p class="dash-quiet">
                    The connector user's role needs Gauzy's ALLOW_MANUAL_TIME, ALLOW_MODIFY_TIME,
                    ALLOW_DELETE_TIME and CHANGE_SELECTED_EMPLOYEE permissions.
                  </p>
                  <button type="submit" disabled={connecting.pending}>
                    {read() ? "Reconnect" : "Connect Gauzy"}
                  </button>
                </form>
                <Show when={connecting.result} keyed>
                  {(result) =>
                    result.ok ? (
                      <div data-gauzy-connected>
                        <p class="dash-note" role="status">
                          {connectedLine(result.value)}
                        </p>
                        <Show when={result.value.employees.length > 0}>
                          <div class="dash-scroll" tabindex="0">
                            <table class="dash-table">
                              <thead>
                                <tr>
                                  <th scope="col">Employee</th>
                                  <th scope="col">Employee id</th>
                                </tr>
                              </thead>
                              <tbody>
                                <For each={result.value.employees}>
                                  {(employee) => (
                                    <tr data-gauzy-employee>
                                      <td>{employee.name ?? "No name in Gauzy"}</td>
                                      <td>{employee.id}</td>
                                    </tr>
                                  )}
                                </For>
                              </tbody>
                            </table>
                          </div>
                        </Show>
                      </div>
                    ) : (
                      <p class="dash-error" role="alert">
                        {result.error}
                      </p>
                    )
                  }
                </Show>

                <Show when={read() && read()?.connection.status !== "disabled"}>
                  <form
                    action={gauzyDisconnectAction}
                    method="post"
                    class="dash-inline-form"
                    data-gauzy-disconnect
                  >
                    <input type="hidden" name={GAUZY_FIELDS.scope} value={props.scope} />
                    <button type="submit" disabled={disconnecting.pending}>
                      Disconnect Gauzy
                    </button>
                  </form>
                  <p class="dash-quiet">
                    New writes stop. The map and every record are kept, so reconnecting continues
                    without duplicates.
                  </p>
                </Show>
                <Said result={disconnecting.result} line={() => DISCONNECTED_LINE} />
              </Show>

              <Show when={!props.canWrite}>
                <p class="dash-quiet" data-gauzy-readonly>
                  <Show when={!read()}>Gauzy is not connected yet. </Show>
                  {props.scope
                    ? "You can read this feed. The workspace's owners and admins connect Gauzy, map workers to employees and retry parked records."
                    : "You can read this feed."}
                </p>
              </Show>
            </Match>
          </Switch>
        </section>
      )}
    </Show>
  );
}
