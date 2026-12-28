// SPDX-License-Identifier: Apache-2.0
import { For, Show } from "solid-js";

import type { ShareKit } from "~/server/share";

/**
 * The share panel: the ways to hand somebody an Ever Now page, and **zero requests off this origin**.
 *
 * # The constraint that shapes every line of this file
 *
 * Every mainstream share widget is a script from somebody else's domain, and every one of them is
 * a tracker: the host page's reader is identified to a third party for the crime of looking at a
 * button. This panel is the opposite by construction —
 *
 *  - the network links are plain `<a href>` to each network's own *intent* URL, which is a
 *    navigation the reader chooses and not a request the page makes;
 *  - the QR is inline SVG drawn by `crates/plugins/share/src/qr.rs`, which emits one `<path>` and
 *    nothing that can reach outward (asserted in that crate's own suite);
 *  - copy is `navigator.clipboard`, which is the browser's, not a service;
 *  - the snippet is text;
 *  - and the badge is two URLs printed as text, which the seller pastes somewhere WE never see.
 *
 * `share-panel.spec.ts` asserts the property rather than the intention: it records every request
 * the page makes and fails on any whose host is not the origin under test, with a known-good
 * control so the assertion cannot pass because nothing loaded at all.
 *
 * # One kit, three surfaces
 *
 * Nothing here is composed. Every URL, intent and snippet comes from the share kit
 * (`GET /v1/profiles/{handle}/share-kit`, composed by `crates/plugins/share/src/kit.rs`) — the
 * same value the MCP tool `get_share_kit` returns. This file does not build the intent URLs itself,
 * which would make the panel a second encoder beside the one an agent would read, and a mis-encoded
 * share link fails silently: it still opens a composer, just with the wrong words in it.
 *
 * # Why it works with no JavaScript
 *
 * Everything above is server-rendered and complete. The URL sits in a readonly input a reader can
 * select; the QR is already drawn; the anchors are anchors. The one control that needs script —
 * the copy button — is **inserted by `live/share.js`** rather than rendered here, because a button
 * that does nothing is worse than no button, and this is the page asking a reader to do something.
 */

/** What the panel renders: the seller's share kit, exactly as the API composed it. */
export type SharePanelProps = {
  readonly kit: ShareKit;
};

export function SharePanel(props: SharePanelProps) {
  return (
    <section class="share-panel" data-share-panel aria-labelledby="share-heading">
      <h2 id="share-heading">Share this page</h2>

      <div class="share-link">
        {/*
          A readonly input rather than a `<p>`: it is selectable with one click, it is what the
          copy button reads, and a reader with no script can still take the link out of it. The
          label is visually hidden rather than absent — a bare field on a page is a field a screen
          reader announces as "edit text, blank".
        */}
        <label class="sr-only" for="share-url">
          Link to this page
        </label>
        <input
          class="share-url"
          id="share-url"
          data-share-url
          type="text"
          readonly
          value={props.kit.url}
        />
      </div>
      {/*
        Empty, server-rendered, and polite. `live/share.js` writes the result of a copy into it —
        a live region that only exists once script has run is a live region screen readers never
        register, because the announcement and the element arrive together.
      */}
      <p class="share-status" data-share-status aria-live="polite" />

      <Show when={props.kit.qr}>
        {(qr) => (
          <div class="share-qr">
            {/*
              Inlined, not `<img src>`. Two reasons and both are the point of this panel: an image
              would be a second request, and an SVG the browser fetched separately could not take
              `currentColor` — so the code would be black on a dark page, which is a code nothing
              scans. The markup is our own renderer's output, one `<path>` and a `<rect>`.
            */}
            {/* biome-ignore lint/security/noDangerouslySetInnerHtml: our own renderer's SVG, asserted in crates/plugins/share/tests/qr.rs to contain no element that can reach off-origin */}
            <div class="share-qr-art" innerHTML={qr().svg} />
            <p class="share-qr-note">Point a camera at this to open the page.</p>
          </div>
        )}
      </Show>

      {/*
        `noopener noreferrer` on every one. `noopener` because a window opened with `target=_blank`
        can otherwise reach back through `window.opener`; `noreferrer` because the referrer would
        tell the network which seller's page the reader came from, which is exactly the leak this
        panel is built to avoid.
      */}
      <nav class="share-networks" aria-label="Share to a network">
        <For each={props.kit.intents}>
          {(intent) => (
            <a
              class="share-intent"
              data-network={intent.network}
              href={intent.href}
              rel="noopener noreferrer"
              target="_blank"
            >
              {intent.label}
            </a>
          )}
        </For>
      </nav>

      {/*
        The two things a seller takes AWAY from this panel, as opposed to the four they paste.

        The poster is always offered — this panel only renders where there is a seller, and a
        seller always has a name and a QR to put on a table. The moment card is offered only when
        the kit carries one: the kit asks the card route's own query before naming it, so the link
        is never a download that 404s on the page whose whole job is asking a reader to pass
        something on.

        `download` on the card and not on the poster, deliberately: the card IS a file, and the
        poster is a page the browser prints at whatever paper the reader has.
      */}
      <nav class="share-assets" aria-label="Take this away">
        <a class="share-asset" href={props.kit.poster}>
          Printable poster
        </a>
        <Show when={props.kit.moment_card}>
          {(card) => (
            <a
              class="share-asset"
              href={card()}
              download={`${props.kit.handle}-ever-now.png`}
              rel="noopener"
            >
              Download the card
            </a>
          )}
        </Show>
      </nav>

      {/*
        The badge, which is the one thing on this panel a seller puts on a page we will never load.

        Without this panel a seller has no way to find out the badge route exists unless they
        read the API reference for a product they are selling on — which is the same as it not
        existing. A feature nobody is told about is not shipped.

        Two spellings, because a README and a homepage want different things. The `.svg` is an
        `<img>` anywhere. The `.json` is a shields.io ENDPOINT payload, so a README with twelve
        shields in a row gets a thirteenth in the same style instead of one that looks like a
        stranger — and both quote the same price, from one status line, by construction.

        Printed as text in readonly fields rather than offered as a preview: this panel makes zero
        requests off this origin, and rendering the shields.io version would be a request to
        shields.io that identifies the reader of a seller's page to a third party. The thing this
        whole file exists to refuse.
      */}
      <div class="share-snippet">
        <label class="share-snippet-label" for="share-badge">
          A badge for your own site or README
        </label>
        <textarea class="share-signature" id="share-badge" data-share-badge readonly rows="2">
          {props.kit.badge.html}
        </textarea>
        {/* Fine print: the snippet is the point, the explanation is not. */}
        <p class="share-qr-note">
          An image that shows your live price and runs no script. Using shields.io? Point an{" "}
          <code>endpoint</code> badge at{" "}
          <code data-share-badge-endpoint>{props.kit.badge.json}</code>.
        </p>
      </div>

      <div class="share-snippet">
        <label class="share-snippet-label" for="share-signature">
          For an e-mail signature or a profile
        </label>
        {/*
          A textarea so it wraps and selects cleanly on a phone, readonly so it cannot be edited
          into something that no longer says what the page says.
        */}
        <textarea class="share-signature" id="share-signature" readonly rows="2">
          {props.kit.signature}
        </textarea>
      </div>
    </section>
  );
}
