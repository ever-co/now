// SPDX-License-Identifier: Apache-2.0
import { EVER_MARK, EVER_WORDMARK, FIGURE, NOW_WORD, WORDMARK_BOX } from "~/shell/ever-logo-paths";

/*
 * The Ever logo, drawn the way every Ever product draws it (docs/brand/ever-logo-lockup.md):
 *
 *   header   the turning figure, 8 px, "ever®" and the product word "now"; its figure is the app
 *            launcher's button (`~/shell/launcher`), in the product's own colours
 *   footer   the turning figure, 8 px, "ever®" alone, linked to Ever's home
 *   poster   the still figure, 8 px, "ever® now"
 *
 * One unit of a drawing is one CSS pixel, so the "ever" letters are 15.72 px tall here as on
 * ever.co, ever.works, ever.team and ever.tech. Every piece is decoration (`aria-hidden`): the
 * link around it carries the name. Server HTML with no handlers, like the rest of the shell.
 */

/** The `id` of the star the footer's figure defines; the footer's product tiles draw that path. */
export const FOOTER_FIGURE_ID = "ever-star";

/**
 * The Ever figure in its 32 px box: the seven-pointed star in white, then the same star in the
 * mark's gradient. The white copy is not decoration: the strokes are under a pixel wide at this
 * size, and without it they read darker than on the other Ever sites.
 *
 * `id` makes the figure carry its own path and gradient, under that id. `from` draws another
 * figure's instead, so a page that shows the figure twice ships the 1.7 KB path once; the figure
 * it names must be drawn on the same page and never `display: none`, which is why the poster
 * (whose page hides the header in print) carries its own.
 *
 * `turn` adds the 9 s turn (`.ever-turn`, app.css). It stands still under
 * `prefers-reduced-motion: reduce`, and in every still form.
 */
export function EverFigure(
  props: { readonly turn?: boolean; readonly class?: string } & (
    | { readonly id: string; readonly from?: undefined }
    | { readonly from: string; readonly id?: undefined }
  ),
) {
  const shape = () => props.id ?? props.from;
  const { gradient } = FIGURE;
  return (
    <svg
      class={`ever-figure${props.turn ? " ever-turn" : ""}${props.class ? ` ${props.class}` : ""}`}
      viewBox={`0 0 ${FIGURE.width} ${FIGURE.height}`}
      width={FIGURE.size}
      height={FIGURE.size}
      fill="none"
      aria-hidden="true"
      data-logo="ever-figure"
    >
      {props.id ? (
        <defs>
          <path id={props.id} fill-rule="evenodd" clip-rule="evenodd" d={FIGURE.d} />
          <linearGradient
            id={`${props.id}-g`}
            x1={gradient.x1}
            y1={gradient.y1}
            x2={gradient.x2}
            y2={gradient.y2}
            gradientUnits="userSpaceOnUse"
          >
            <stop stop-color={gradient.from} />
            <stop offset="1" stop-color={gradient.to} />
          </linearGradient>
        </defs>
      ) : null}
      <use href={`#${shape()}`} fill="#fff" />
      <use href={`#${shape()}`} fill={`url(#${shape()}-g)`} />
    </svg>
  );
}

/**
 * "ever®" and the word "now" in one drawing, in the text colour. Its size is fixed: a longer word
 * makes a product's logo wider, never smaller. The word is its own path so a narrow bar can crop
 * the drawing after the registered ring (`.brand-word`, app.css) and still show "ever®" whole.
 */
export function EverNowWordmark(props: { readonly class?: string }) {
  return (
    <svg
      class={props.class ?? "ever-wordmark"}
      viewBox={`0 ${WORDMARK_BOX.top} ${NOW_WORD.width} ${WORDMARK_BOX.height}`}
      width={NOW_WORD.width}
      height={WORDMARK_BOX.height}
      fill="currentColor"
      aria-hidden="true"
      data-logo="ever-now"
    >
      <path fill-rule="evenodd" clip-rule="evenodd" d={EVER_MARK} />
      <path d={NOW_WORD.d} />
    </svg>
  );
}

/** "ever®" alone, ever.co's own drawing, 18 px high: the wordmark of the footer's brand row. */
export function EverWordmark(props: { readonly class?: string }) {
  const { width, height, drawnHeight, d, registered } = EVER_WORDMARK;
  return (
    <svg
      class={props.class ?? "ever-wordmark"}
      viewBox={`0 0 ${width} ${height}`}
      width={(width * drawnHeight) / height}
      height={drawnHeight}
      fill="currentColor"
      aria-hidden="true"
      data-logo="ever"
    >
      <path d={d} />
      <path transform={`translate(${registered.x} ${registered.y})`} d={registered.d} />
    </svg>
  );
}
