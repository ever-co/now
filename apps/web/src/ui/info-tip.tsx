// SPDX-License-Identifier: Apache-2.0
import type { JSX } from "solid-js";

/**
 * An ⓘ that holds an explanation the page does not need to say out loud (pages stay minimal
 * and to the point, and what explains them moves to smaller type or into an info icon with a
 * tooltip).
 *
 * CSS only — every page that uses it is runtime-free: the tip opens on hover and on keyboard focus
 * (the glyph is focusable), and its text is in the markup, so a screen reader reaches it and a
 * crawler reads it. `label` is the glyph's accessible name ("About the fees"); the children are
 * the explanation. Not for anything a reader MUST see before acting — a disclosure a ruling
 * requires beside a control stays as visible fine print (`.fineprint`), never only in a tip.
 */
export function InfoTip(props: { label: string; children: JSX.Element }) {
  return (
    <span class="info-tip" tabindex="0" role="note" aria-label={props.label}>
      <span class="info-tip-glyph" aria-hidden="true">
        i
      </span>
      <span class="info-tip-text">{props.children}</span>
    </span>
  );
}
