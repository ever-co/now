// SPDX-License-Identifier: Apache-2.0 AND ISC AND MIT
// The icon path data below is derived from Lucide (https://lucide.dev, ISC licence, Copyright (c)
// Lucide Icons and Contributors), some of whose icons derive from Feather (MIT, Copyright (c)
// 2013-present Cole Bemis). Both notices: ./LICENSE-Lucide.txt, and NOTICE at the repository root.
/**
 * A 24px line icon for the marketing pages' blocks (`/pricing`, `/sell`), drawn here so those
 * pages need no icon set and no runtime. Decoration only: always `aria-hidden`, and every place
 * that draws one says the same thing in words beside it.
 *
 * The strokes follow the Lucide set's 24px grid (ISC licence), merged into one path per icon.
 * Colour is `currentColor`, sized and tinted by `.blocks .line-icon` in `routes/pricing.css`, so
 * both themes follow the tokens.
 */
export function LineIcon(props: { name: keyof typeof ICONS }) {
  return (
    <svg
      class="line-icon"
      viewBox="0 0 24 24"
      width="24"
      height="24"
      fill="none"
      stroke="currentColor"
      stroke-width="2"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
    >
      <path d={ICONS[props.name]} />
    </svg>
  );
}

const ICONS = {
  buyer: "M3 4h2l2.4 10.2a1 1 0 0 0 1 .8h8.9a1 1 0 0 0 1-.8L20 8H6.2M9 19.5h.01M17 19.5h.01",
  seller: "M3 8a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM3 11h18M16 15h2",
  ever_now:
    "M19 5 5 19M7 9.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5M17 19.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5",
  now: "M13 2 4 14h7l-1 8 9-12h-7z",
  bid: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18M12 16V8M8.5 11.5 12 8l3.5 3.5",
  tag: "M20.6 13.4l-7.2 7.2a2 2 0 0 1-2.8 0L3 13V3h10l7.6 7.6a2 2 0 0 1 0 2.8zM7.5 7.5h.01",
  card: "M3 7a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2zM3 10h18M7 15h3",
  rank: "M8 21h8M12 17v4M7 4h10v5a5 5 0 0 1-10 0zM17 6h3v1a4 4 0 0 1-3 4M7 6H4v1a4 4 0 0 0 3 4",
  // Four fingers and a thumb: /pricing's "we like five".
  hand: "M18 11V6a2 2 0 0 0-4 0M14 10V4a2 2 0 0 0-4 0v2M10 10.5V6a2 2 0 0 0-4 0v8M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15",
  clock: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20M12 6v6l4 2",
  done: "M12 22a10 10 0 1 0 0-20 10 10 0 0 0 0 20M9 12l2 2 4-4",
  paid: "M4 6h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2M12 14a2 2 0 1 0 0-4 2 2 0 0 0 0 4M6 12h.01M18 12h.01",
  agent:
    "M12 8V4H8M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2M2 14h2M20 14h2M15 13v2M9 13v2",
  page: "M12 13a5 5 0 1 0 0-10 5 5 0 0 0 0 10M20 21a8 8 0 0 0-16 0",
} as const;

export type LineIconName = keyof typeof ICONS;
