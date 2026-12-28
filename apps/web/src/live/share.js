// SPDX-License-Identifier: Apache-2.0
/**
 * The share panel's one interactive control: copy.
 *
 * # Why this is a separate file and not three lines in shell.js
 *
 * The same arithmetic that split `toc.js` out: `shell.js` is at 1,021 B of its 1,024 B budget, so
 * there is no room, and every page on the site loads it. The share panel is on seller pages, and a
 * board should not pay for a file whose first statement finds nothing.
 *
 * # Why the panel works with this file missing
 *
 * Everything here is an ENHANCEMENT to markup that is already complete. The link is in a readonly
 * input a reader can select and copy by hand, the QR is inline SVG, the network links are plain
 * anchors and the snippet is selectable text. This file adds one button that was not rendered
 * server-side — because a button that does nothing without script is worse than no button, and a
 * reader with scripts blocked should not be shown a dead control on the page that asks them to
 * share.
 *
 * `navigator.clipboard` is absent on an insecure origin and can be refused by permission even on a
 * secure one, so the button is only inserted where the API exists, and a refusal falls back to
 * selecting the text — which is what the reader would have done anyway, and leaves them one
 * keystroke from the same result.
 */
(() => {
  const panel = document.querySelector("[data-share-panel]");
  if (!panel) return;
  const field = panel.querySelector("[data-share-url]");
  if (!field || !navigator.clipboard) return;

  const button = document.createElement("button");
  button.type = "button";
  button.className = "share-copy";
  button.textContent = "Copy";
  // The live region is the panel's own status line, rendered server-side and empty: announcing
  // the result matters more here than the visual change, because the page does not otherwise move.
  const status = panel.querySelector("[data-share-status]");

  const say = (text) => {
    if (status) status.textContent = text;
    button.textContent = text === "" ? "Copy" : "Copied";
    if (text !== "") setTimeout(() => say(""), 2000);
  };

  button.addEventListener("click", () => {
    navigator.clipboard.writeText(field.value).then(
      () => say("Link copied"),
      () => {
        field.focus();
        field.select();
        if (status) status.textContent = "Press Ctrl+C to copy";
      },
    );
  });

  field.insertAdjacentElement("afterend", button);
})();
