// SPDX-License-Identifier: Apache-2.0
import { For } from "solid-js";

import { Icon, type IconName } from "~/shell/icons";
import { SI_MAX_PX, SI_MIN_PX } from "~/shell/theme";

/**
 * Ever SI: the panel between the sidebar and the page where a signed-in person asks for what they
 * want (rulings D105 and D128). The same panel every Ever app has: docked, resizable, collapsible,
 * and able to take the whole page.
 *
 * What answers today is this site's own search and its pages (`~/si/answer`), not a language
 * model: ruling D104 keeps every model call off until its routing is approved. The panel says so
 * in its own words, because a person must not be left to guess what they are talking to.
 *
 * All of it is server HTML; `app-shell.js` gives it its behaviour. Without a script it is not
 * shown at all, since there would be nobody to answer: search does the same work by itself.
 */

const SUGGESTIONS = [
  "Find someone who writes Rust",
  "Which tags are busy today?",
  "How do I sell my time?",
  "What are the fees?",
] as const;

const CARDS: readonly { readonly icon: IconName; readonly title: string; readonly text: string }[] =
  [
    { icon: "search", title: "Find time to buy", text: "People, agents and teams by what they do" },
    { icon: "tags", title: "Look at the market", text: "Tags, ranks and past days" },
    { icon: "sell", title: "Sell your time", text: "Where to set a price and claim a rank" },
    { icon: "wallet", title: "Follow your money", text: "Sales, payouts and purchases" },
  ];

export function EverSi(props: {
  /** Whose conversation this is: `app-shell.js` keeps it for that person and nobody else. */
  readonly of: string;
}) {
  return (
    <>
      <aside class="si" id="ever-si" aria-label="Ever SI" data-of={props.of}>
        <div class="si-head">
          <Icon name="si" />
          <h2 class="si-name">Ever SI</h2>
          <button type="button" class="si-tool" data-si-new aria-label="New chat" title="New chat">
            <Icon name="plus" size={18} />
          </button>
          <button
            type="button"
            class="si-tool desk-only"
            data-si-full
            aria-pressed="false"
            aria-label="Use the whole page"
            title="Use the whole page"
          >
            <Icon name="expand" size={16} class="si-expand" />
            <Icon name="shrink" size={16} class="si-shrink" />
          </button>
          <button
            type="button"
            class="si-tool"
            data-si-close
            aria-label="Close Ever SI"
            title="Close Ever SI"
          >
            <Icon name="close" size={18} />
          </button>
        </div>
        <section class="si-scroll" data-si-scroll tabindex={0} aria-label="Conversation">
          <div class="si-welcome">
            <h3>What do you want to get done?</h3>
            <p class="si-lede">Ask for time, a tag or a page, in your own words.</p>
            <p class="si-note">
              Ever SI is new here. It finds sellers, tags and pages, and it cannot buy, bid or
              change anything for you.
            </p>
            <div class="si-chips">
              <For each={SUGGESTIONS}>
                {(text) => (
                  <button type="button" class="si-chip" data-si-say>
                    {text}
                  </button>
                )}
              </For>
            </div>
            <ul class="si-cards">
              <For each={CARDS}>
                {(card) => (
                  <li>
                    <span class="si-card-icon">
                      <Icon name={card.icon} size={14} />
                    </span>
                    <span class="si-card-title">{card.title}</span>
                    <span class="si-card-text">{card.text}</span>
                  </li>
                )}
              </For>
            </ul>
          </div>
          {/* The conversation, written by the script. Polite: an answer waits for the reader. */}
          <div class="si-log" data-si-log role="log" aria-live="polite" />
        </section>
        <form class="si-form" data-si-form>
          <label class="sr-only" for="si-text">
            Message Ever SI
          </label>
          <textarea
            id="si-text"
            rows="2"
            maxlength="1000"
            placeholder="Ask Ever SI"
            autocomplete="off"
            enterkeyhint="send"
          />
          <button type="submit" class="ask-send" aria-label="Send">
            <Icon name="send" size={16} />
          </button>
        </form>
        <hr
          class="si-resize"
          data-si-resize
          aria-orientation="vertical"
          aria-label="Resize Ever SI"
          aria-valuemin={SI_MIN_PX}
          aria-valuemax={SI_MAX_PX}
          aria-valuenow="384"
          tabIndex={0}
        />
      </aside>
      {/* On the edge between the sidebar and the page while the panel is closed. */}
      <button type="button" class="si-tab" data-si-open aria-label="Open Ever SI" title="Ever SI">
        <Icon name="si" size={18} />
      </button>
    </>
  );
}
