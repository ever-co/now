// SPDX-License-Identifier: Apache-2.0
import { For, type JSX, Show } from "solid-js";

import { Icon } from "~/shell/icons";

import "./ask-box.css";

/**
 * The prompt at the top of a page: say what you want, and Ever SI takes it from there. The same
 * opening every Ever product's website has (ruling D128).
 *
 * Ever SI is for signed-in people (ruling D105), so this box holds no conversation and calls
 * nothing. `/ask.js` keeps the words in this browser and passes the visitor through the sign-in;
 * Ever SI opens with the question on the other side. With no script the form is a link to the
 * sign-in page, and the textarea has no `name`, so the words are not put into an address.
 *
 * It hides itself inside the app, where Ever SI is already beside the page (ask-box.css).
 */
export function AskBox(props: {
  /** What the box is for, for a reader who cannot see the headline over it. */
  readonly label: string;
  readonly placeholder: string;
  /** Three or four things people ask for here. A press puts one in the box, once `/ask.js` runs. */
  readonly examples: readonly string[];
  /** One more, last in the row and filled: the one a visitor should not miss. */
  readonly highlight?: string;
  readonly children?: JSX.Element;
}) {
  return (
    <div class="ask">
      <form class="ask-form" action="/login" method="get" data-ask="/login">
        <label class="sr-only" for="ask-text">
          {props.label}
        </label>
        <textarea
          id="ask-text"
          class="ask-text"
          rows="3"
          maxlength="1000"
          placeholder={props.placeholder}
          autocomplete="off"
          enterkeyhint="send"
        />
        <div class="ask-bar">
          <span class="ask-who">
            <Icon name="si" size={16} />
            Ever SI
          </span>
          <button type="submit" class="ask-send" aria-label="Ask Ever SI">
            <Icon name="send" size={16} />
          </button>
        </div>
        <div class="ask-chips">
          <For each={props.examples}>
            {(example) => (
              <button type="button" class="ask-chip" data-ask-say disabled>
                {example}
              </button>
            )}
          </For>
          <Show when={props.highlight}>
            {(example) => (
              <button type="button" class="ask-chip ask-chip-lead" data-ask-say disabled>
                {example()}
              </button>
            )}
          </Show>
        </div>
      </form>
      {props.children}
      <script src="/ask.js" defer />
    </div>
  );
}
