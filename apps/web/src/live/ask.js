// SPDX-License-Identifier: Apache-2.0
/**
 * A page's prompt (`~/ask/ask-box`): hands what the visitor typed to Ever SI.
 *
 * The words go through this browser's storage and never through an address, which is written into
 * server logs (ruling D107). Ever SI is for signed-in people (ruling D105), so a visitor passes
 * the sign-in on the way; the question waits for them, and `app-shell.js` takes it out of storage
 * the moment it opens with it. The key is `ASK_KEY` in `src/shell/theme.ts`.
 *
 * Without this script the form still leads to the sign-in page, and carries nothing with it.
 */
(() => {
  const form = document.querySelector("[data-ask]");
  const field = form?.querySelector("textarea");
  if (!field) return;
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    const text = field.value.trim();
    if (!text) return field.focus();
    try {
      localStorage.setItem("ever-now-ask", `${Date.now()} ${text}`);
    } catch (_) {
      // Nothing can carry it over; the person still gets to the place that answers.
    }
    location.assign(document.querySelector(".who") ? "/dashboard" : form.dataset.ask);
  });
  form.addEventListener("click", (event) => {
    const chip = event.target.closest("[data-ask-say]");
    if (!chip) return;
    field.value = chip.textContent.trim();
    field.focus();
  });
  for (const chip of form.querySelectorAll("[data-ask-say]")) chip.disabled = false;
  field.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" || event.shiftKey || event.isComposing) return;
    event.preventDefault();
    form.requestSubmit();
  });
})();
