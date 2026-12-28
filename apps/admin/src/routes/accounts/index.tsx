// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { createAsync, query, redirect, useLocation } from "@solidjs/router";

import { Gate } from "~/gate";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/accounts` — the lookup.
 *
 * # There is no list of accounts here, on purpose
 *
 * `account.suspend` is a capability over ONE account at a time, exercised because something
 * happened. A browsable directory of everybody who has ever signed in is a different thing
 * entirely — it is a customer list, and nothing in D26 or D78 grants staff one. So the way in is a
 * name you already have: from a queue row, a ledger reference, or a mail thread.
 *
 * # The form works without JavaScript
 *
 * A GET form cannot put its value into the PATH, so a plain submit lands here as `?id=…` and this
 * route redirects it to `/accounts/{id}`. With JavaScript the submit handler composes the path
 * directly and skips the bounce. Both routes end at the same URL, which is the point: the result
 * is an address somebody can paste into a ticket, not a piece of client state.
 */

/** Turns the no-JS `?id=` submit into the canonical path. */
const bounceToAccount = query(async (id: string) => {
  "use server";
  if (id.trim().length > 0) throw redirect(`/accounts/${encodeURIComponent(id.trim())}`);
  return null;
}, "account-lookup-bounce");

export default function AccountLookup() {
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const location = useLocation();
  const typed = () => (typeof location.query.id === "string" ? location.query.id : "");
  // Runs on the server during SSR of the bounced GET, so the redirect is a real 30x rather than a
  // page that then moves.
  createAsync(() => bounceToAccount(typed()));

  return (
    <main class="narrow">
      <Title>Accounts — Ever Now admin</Title>
      <Gate session={session()} scope="account.suspend" title="Accounts">
        <h1>Find an account</h1>
        <p class="lede">
          By account id, e-mail address, or handle — whichever you have. There is deliberately no
          browsable list: this capability acts on one account because something happened, not on a
          directory.
        </p>
        <form
          method="get"
          action="/accounts"
          onSubmit={(event) => {
            const input = event.currentTarget.elements.namedItem("id");
            if (input instanceof HTMLInputElement && input.value.trim().length > 0) {
              event.preventDefault();
              window.location.assign(`/accounts/${encodeURIComponent(input.value.trim())}`);
            }
          }}
        >
          <label class="field" for="account-id">
            <span>Account id, address, or handle</span>
            <input id="account-id" name="id" type="text" required autocomplete="off" />
          </label>
          <div class="actions">
            <button class="primary" type="submit">
              Open
            </button>
          </div>
        </form>
      </Gate>
    </main>
  );
}
