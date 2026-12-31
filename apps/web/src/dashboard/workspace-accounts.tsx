// SPDX-License-Identifier: Apache-2.0
import { useSearchParams } from "@solidjs/router";
import { createMemo, For, Show } from "solid-js";

import {
  type AccountFilter,
  accountStatus,
  filterAccounts,
  type PayeeRow,
  type WorkspaceAccount,
} from "./workspace";
import { WorkspaceTable } from "./workspace-table";

const kinds = { human: "Human", agent: "Agent", team: "Team" };
const statuses = {
  yes: "Paused",
  no: "Selling",
  suspended: "Suspended",
  deactivated: "Deactivated",
  unlisted: "Unlisted",
} as const;
const pageSize = 15;

/** GET filters work without hydration. Keep the same view when opening an editor. */
export function WorkspaceAccounts(props: {
  workspace: string;
  accounts: readonly WorkspaceAccount[];
  payees: readonly PayeeRow[];
  canWrite: boolean;
}) {
  const [params] = useSearchParams();
  const payees = createMemo(() => new Map(props.payees.map((row) => [row.id, row.label])));
  const filter = createMemo<AccountFilter>(() => ({
    kind:
      typeof params.kind === "string" && Object.hasOwn(kinds, params.kind)
        ? params.kind
        : undefined,
    paused:
      typeof params.paused === "string" && Object.hasOwn(statuses, params.paused)
        ? (params.paused as keyof typeof statuses)
        : undefined,
    payee:
      typeof params.payee === "string" && (params.payee === "none" || payees().has(params.payee))
        ? params.payee
        : undefined,
    handle: typeof params.handle === "string" ? params.handle.trim().replace(/^@/, "") : undefined,
  }));
  const filtered = createMemo(() => filterAccounts(props.accounts, filter()));
  const active = () => Object.values(filter()).some(Boolean);
  const pages = () => Math.max(1, Math.ceil(filtered().length / pageSize));
  const page = () => Math.min(pages(), Math.max(1, Math.floor(Number(params.page)) || 1));
  const start = () => (page() - 1) * pageSize;
  const rows = createMemo(() => filtered().slice(start(), start() + pageSize));
  const actionLabel = (row: WorkspaceAccount) =>
    props.canWrite && !row.deactivated && !row.suspended ? "Edit" : "View";
  const href = (target: number, account?: string) => {
    const query = new URLSearchParams({ w: props.workspace });
    for (const [key, value] of Object.entries(filter())) {
      if (value) query.set(key, value);
    }
    if (target > 1) query.set("page", String(target));
    if (account) query.set("account", account);
    return `/dashboard/workspace?${query}#workspace-${account ? "editor" : "accounts"}`;
  };
  return (
    <>
      <form
        method="get"
        action="/dashboard/workspace#workspace-accounts"
        class="dash-form dash-filters"
      >
        <input type="hidden" name="w" value={props.workspace} />
        <label>
          Handle
          <input
            type="search"
            class="input"
            name="handle"
            placeholder="Search handles"
            value={filter().handle ?? ""}
          />
        </label>
        <label>
          Kind
          <select name="kind">
            <option value="" selected={!filter().kind}>
              All kinds
            </option>
            <For each={Object.entries(kinds)}>
              {([key, name]) => (
                <option value={key} selected={filter().kind === key}>
                  {name}
                </option>
              )}
            </For>
          </select>
        </label>
        <label>
          Status
          <select name="paused">
            <option value="" selected={!filter().paused}>
              All statuses
            </option>
            <For each={Object.entries(statuses)}>
              {([key, name]) => (
                <option value={key} selected={filter().paused === key}>
                  {name}
                </option>
              )}
            </For>
          </select>
        </label>
        <label>
          Payee
          <select name="payee">
            <option value="" selected={!filter().payee}>
              All payees
            </option>
            <option value="none" selected={filter().payee === "none"}>
              No payee
            </option>
            <For each={props.payees}>
              {(payee) => (
                <option value={payee.id} selected={filter().payee === payee.id}>
                  {payee.label}
                </option>
              )}
            </For>
          </select>
        </label>
        <button type="submit">Filter</button>
      </form>
      <div class="workspace-results">
        <span role="status">
          {filtered().length === 0 ? 0 : `${start() + 1}–${start() + rows().length}`} of{" "}
          {filtered().length} {filtered().length === 1 ? "account" : "accounts"}
        </span>
        <Show when={active()}>
          <a
            href={`/dashboard/workspace?w=${encodeURIComponent(props.workspace)}#workspace-accounts`}
          >
            Clear filters
          </a>
        </Show>
      </div>
      <WorkspaceTable
        title="Accounts"
        headings={["Handle", "Kind", "Status", "Payee", "Action"]}
        count={rows().length}
        empty={
          props.accounts.length
            ? "No accounts match these filters."
            : "This workspace has no seller accounts yet."
        }
      >
        <For each={rows()}>
          {(row) => (
            <tr data-account={row.id} data-selected={params.account === row.id ? "yes" : undefined}>
              <td>
                <strong>{row.handle ? `@${row.handle}` : "No handle"}</strong>
              </td>
              <td>{row.kind ? row.kind[0]?.toUpperCase() + row.kind.slice(1) : "Unspecified"}</td>
              <td>
                <span class="workspace-status" data-state={accountStatus(row)}>
                  {accountStatus(row)}
                </span>
              </td>
              <td>
                {row.payee ? (
                  (payees().get(row.payee) ?? row.payee)
                ) : (
                  <span class="dash-quiet">No payee</span>
                )}
              </td>
              <td>
                <a
                  class="workspace-edit"
                  href={href(page(), row.id)}
                  aria-label={`${actionLabel(row)} ${row.handle ?? row.id}`}
                >
                  {actionLabel(row)}
                </a>
              </td>
            </tr>
          )}
        </For>
      </WorkspaceTable>
      <Show when={pages() > 1}>
        <nav class="workspace-pages" aria-label="Account pages">
          <Show when={page() > 1}>
            <a href={href(page() - 1)}>Previous</a>
          </Show>
          <span>
            Page {page()} of {pages()}
          </span>
          <Show when={page() < pages()}>
            <a href={href(page() + 1)}>Next</a>
          </Show>
        </nav>
      </Show>
    </>
  );
}
