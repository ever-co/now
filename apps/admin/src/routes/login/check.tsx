// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { useLocation } from "@solidjs/router";
import { Show } from "solid-js";

/**
 * `/login/check` — "we sent it", and what happens next.
 *
 * The address is echoed back so a typo is visible before somebody waits ten minutes for mail that
 * was never going to arrive. It is rendered as text content, never as markup: the value came from
 * a query string, which is to say from anyone who can write a URL.
 */
export default function CheckYourMail() {
  const location = useLocation();
  const to = () => (typeof location.query.to === "string" ? location.query.to : "");
  const dev = () => location.query.dev === "1";

  return (
    <main class="narrow">
      <Title>Check your mail — Ever Now admin</Title>
      <h1>Check your mail</h1>
      <p class="lede">
        <Show when={to().length > 0} fallback="A sign-in link is on its way.">
          A sign-in link is on its way to <strong>{to()}</strong>.
        </Show>{" "}
        It works once and expires in 15 minutes. Follow it on the device you want to be signed in
        on.
      </p>

      <div class="banner plain">
        <p>
          <strong>Then the second factor.</strong> The link signs you in; it does not make your
          capabilities work. After it lands you will be asked for a six-digit code — and if you have
          never enrolled one, to enrol.
        </p>
      </div>

      <Show when={dev()}>
        <div class="banner warn">
          <p>
            <strong>No real mail was sent.</strong> This deployment runs with the dev-mail door open
            (<code>EVER_NOW_DEV_MAIL=1</code>), which is only legal on loopback. Read the link from
            the dev mailbox: <code>GET /v1/dev/mail?to={to()}</code>.
          </p>
        </div>
      </Show>

      <p>
        Wrong address? <a href="/login">Start again</a>.
      </p>
    </main>
  );
}
