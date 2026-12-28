// SPDX-License-Identifier: Apache-2.0
/**
 * Which section of a long page the reader is currently inside, marked in the page's "On this page"
 * list (ruling 3, part 2 — position), and closing that list once a section has been chosen.
 *
 * ## The page works without this file, and that is the contract, not a concession
 *
 * Every page that loads this one is runtime-free (`routes-runtime.ts`): the rail is server HTML,
 * every row is a real `<a href="#id">`, and the browser's own fragment navigation does the
 * scrolling. With no script — or before this file arrives, since it is deferred — a reader gets a
 * complete, working table of contents that is simply not marked. Nothing here creates a link,
 * moves one, or changes where one goes; it adds `aria-current="location"` and takes it away.
 *
 * `location` rather than `page` because ARIA reserves `page` for the current document and
 * `location` for the current place within one, which is exactly the distinction the two zones of
 * the rail draw. On `/docs/api` both marks are on screen at once — which page you are on, and
 * which of its eleven sections you are in — and they must not be the same word.
 *
 * ## Why a scroll listener and NOT an IntersectionObserver
 *
 * An observer is tempting, on the reasoning that the answer can only change when a heading
 * crosses the reading line, so that crossing is the only event worth listening for. The reasoning
 * is right and the mechanism is wrong: a heading that moves from BELOW the line to ABOVE it in one
 * frame never intersects the band, so no callback fires and the mark never moves. Measured on
 * `/dpa`: scrolling 878px takes `#instructions` from 807px below the line to 71px above it, an
 * observer stays silent, and the mark sits on the first section while the reader is six sections
 * down. Any jump — a fragment click, a Page Down, a flicked trackpad — has the same shape, so the
 * failure is the normal case, not an edge one.
 *
 * Making the band taller only moves the jump length at which it lies. So the trigger is `scroll`,
 * coalesced to one animation frame: the listener itself does nothing but schedule, and the frame
 * that runs reads at most a dozen rects, which is less layout work than one row of a board.
 *
 * ## The reading line is where the browser actually parks a heading, measured
 *
 * If this file drew its line anywhere else, clicking a row in the rail would scroll that section
 * into place and then mark the section ABOVE it — the mark contradicting the click that caused it.
 * The number is easy to get wrong: TWO rules stack here. `app.css` sets `scroll-padding-top` on the scrolling element
 * (80px) and `anchors.css` sets `scroll-margin-top` on the heading (80px again), so a linked
 * heading comes to rest at 160px and a line drawn at 80 marks the section above every time.
 *
 * So both are read, from the elements that carry them, rather than either being assumed or a
 * pixel value being copied here to drift. The floor is the bar's own height, for the anchors that
 * are `<section>` ids and carry no scroll margin at all (`/sell`).
 */
(() => {
  const rows = document.querySelectorAll("a[data-toc]");
  // No table of contents is no work. This file is only served to a page that has one, but a page
  // that does not must be inert rather than throw on load.
  if (rows.length === 0) return;

  // Each row paired with the heading it addresses. A row whose target is missing is dropped here
  // rather than guarded at every use — and `sections.ssr.test.tsx` is what makes that rare: it
  // holds every id in the registry against the headings the page really renders.
  const pairs = [];
  for (const row of rows) {
    const target = document.getElementById(decodeURIComponent(row.hash.slice(1)));
    if (target) pairs.push({ row, target });
  }
  if (pairs.length === 0) return;

  let marked = null;
  const mark = (row) => {
    if (row === marked) return;
    if (marked) marked.removeAttribute("aria-current");
    if (row) row.setAttribute("aria-current", "location");
    marked = row;
  };

  // Where a linked heading comes to rest, which is therefore where "you are in this section"
  // begins. Re-read rather than cached: the bar is shorter on a phone, the tokens are in rem, and
  // the phone stylesheet sets a different scroll padding.
  const bar = document.querySelector("header.site-head .site-bar");
  const root = document.scrollingElement || document.documentElement;
  const line = () => {
    const pad = Number.parseFloat(getComputedStyle(root).scrollPaddingTop) || 0;
    const margin = Number.parseFloat(getComputedStyle(pairs[0].target).scrollMarginTop) || 0;
    return Math.max(pad + margin, (bar ? bar.getBoundingClientRect().height : 56) + 8);
  };

  // The last heading at or above the line, and the first one otherwise — a reader above the first
  // heading is still reading the first section, and a table of contents with nothing marked at the
  // top of a page reads as broken rather than as accurate.
  //
  // `pairs` is in document order because `querySelectorAll` is, so this is a walk rather than a
  // sort, and it stops at the first heading below the line rather than measuring the rest.
  const settle = () => {
    const y = line() + 1;
    let found = pairs[0].row;
    for (const pair of pairs) {
      if (pair.target.getBoundingClientRect().top > y) break;
      found = pair.row;
    }
    mark(found);
  };

  // One frame per burst, whatever the burst is. A scroll fires this dozens of times a second and a
  // resize can fire it per pixel dragged; both collapse to a single measurement before the next
  // paint, which is the only moment the mark could be seen to be wrong.
  let queued = 0;
  const soon = () => {
    cancelAnimationFrame(queued);
    queued = requestAnimationFrame(settle);
  };

  settle();
  addEventListener("scroll", soon, { passive: true });
  addEventListener("resize", soon, { passive: true });
  // Fonts land after first paint and move every heading below the first swap. One recheck when
  // they are ready costs nothing and stops the mark being wrong for the reader who never scrolls.
  document.fonts?.ready?.then(settle);

  // The list is a `<details>` over the page: it opens and closes by itself with no script, but it
  // would stay over the very section it led to. A press on a row, or anywhere else, puts it away.
  const list = rows[0].closest("details");
  document.addEventListener("click", (event) => {
    if (list?.open && (event.target.closest("[data-toc]") || !list.contains(event.target))) {
      list.open = false;
    }
  });
})();
