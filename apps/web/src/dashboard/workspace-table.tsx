// SPDX-License-Identifier: Apache-2.0
import { For, type JSX, Show } from "solid-js";

export function WorkspaceTable(props: {
  title: string;
  headings: string[];
  empty: string;
  count: number;
  unavailable?: boolean | undefined;
  children: JSX.Element;
}) {
  return (
    <Show
      when={!props.unavailable}
      fallback={
        <p class="dash-error" role="alert">
          {props.title} could not be loaded. Reload the page to try again.
        </p>
      }
    >
      <Show when={props.count > 0} fallback={<p class="workspace-empty">{props.empty}</p>}>
        <section class="dash-scroll" tabindex="0" aria-label={props.title}>
          <table class="dash-table" aria-label={props.title}>
            <thead>
              <tr>
                <For each={props.headings}>{(title) => <th scope="col">{title}</th>}</For>
              </tr>
            </thead>
            <tbody>{props.children}</tbody>
          </table>
        </section>
      </Show>
    </Show>
  );
}
