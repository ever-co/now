// SPDX-License-Identifier: Apache-2.0
import type { JSX } from "solid-js";

import type { Section } from "./sections";

import "./anchors.css";

/**
 * A heading that can be linked to, and the link that says so (ruling 3, part 1 — anchors).
 *
 * `<H2 s={S.fees}>2. Fees</H2>` renders `<h2 id="fees">2. Fees <a href="#fees">#</a></h2>`: the
 * id comes from the section object and nowhere else, so the heading, the permalink and the
 * registry in `sections.ts` cannot disagree about it. Children are the heading's text when it
 * differs from the label — the legal pages number their headings — and the label itself
 * otherwise.
 *
 * ## The permalink
 *
 * A `#` after the heading, in the mono face, hidden until the heading is hovered or the link is
 * focused — the affordance the shared Ever design's documents carry (stable heading ids, a `:target` that
 * stops below the sticky bar, `--hl` on hover), with the one addition of a visible handle to
 * copy, because a rail that lists sections teaches a reader that sections have addresses and the
 * heading should then offer one. It is a real link, in the tab order, with an accessible name
 * that names the section — a permalink that is `aria-hidden` (GitHub's) leaves a keyboard user
 * with no way to copy the address, and a dozen links all named "#" is a dozen links with no name.
 *
 * It sits INSIDE the heading, so the heading's accessible name ends with the link's — "Fees,
 * Permalink: Fees" to a screen reader walking headings. That is the trade every documentation
 * site that offers a visible permalink makes (Docusaurus, MkDocs), and it is made here on purpose
 * rather than by wrapping the heading text itself in the link: a heading that is entirely a link
 * has to be styled so as not to look like one, which is the opposite of what a link is for.
 *
 * On a touch screen there is no hover, so the handle is simply shown, faintly: a control that
 * appears only on hover is a control a phone cannot reach.
 */
type HeadingProps = {
  /** The section this heading opens — its id and the label the rail shows. */
  readonly s: Section;
  /** The heading's text, when it is not exactly the label (an ordinal in front, usually). */
  readonly children?: JSX.Element;
};

/** The `#` link to a section, named after it. */
export function Permalink(props: { readonly s: Section }) {
  return (
    <a class="anchor" href={`#${props.s.id}`} aria-label={`Permalink: ${props.s.label}`}>
      #
    </a>
  );
}

export function H2(props: HeadingProps) {
  return (
    <h2 id={props.s.id} class="anchored">
      {props.children ?? props.s.label}
      <Permalink s={props.s} />
    </h2>
  );
}

export function H3(props: HeadingProps) {
  return (
    <h3 id={props.s.id} class="anchored">
      {props.children ?? props.s.label}
      <Permalink s={props.s} />
    </h3>
  );
}
