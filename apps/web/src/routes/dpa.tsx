// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";

/**
 * `/dpa` — the market's Data Processing Addendum, version 1, honestly marked as a draft
 * (Feature 025). Same posture as `/tos`: `noindex` and out of the sitemap until the text
 * is approved, and no draft-review banner since it was lifted (tos.tsx's header
 * carries the ruling).
 *
 * The shape is the one a marketplace needs: a buyer or seller who uses
 * Ever Now to transact with their OWN customers is a controller of what they bring; Ever Now processes
 * what the transaction needs. Every clause that names a fact traces to the code or a ruling —
 * the purposes (identity, payments, the boards), the sub-processors (`/subprocessors`), the
 * security measures (`/security`). The two facts the code cannot supply are open gates
 * (OG-025-03): the breach-notice window and the governing law are shown as placeholders.
 */
/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/dpa"];
const S = sectionsById(sections);

export default function DpaPage() {
  return (
    <main class="page-prose legal">
      <Title>Data Processing Addendum · Ever Now</Title>
      <Meta
        name="description"
        content="How Ever Now processes personal data on behalf of buyers and sellers who transact on the market: purposes, sub-processors, security, breach notice, and your rights as a controller."
      />
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/dpa")} />

      <h1>Data Processing Addendum</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2026-09-03 · forms part of the <a href="/tos">Terms of Service</a>
      </p>

      <H2 s={S["who-is-who"]}>1. Who is who</H2>
      <p>
        When you buy or sell time on Ever Now you may bring personal data that is yours to control,
        such as the name and address of the person you are buying for, or the details of the work
        you agree. Ever Now processes it only as far as the transaction needs. For that data you are
        the
        <strong> controller</strong> and Ever Now is the <strong>processor</strong>.
      </p>
      <p>
        For the data Ever Now needs to run the market itself (your e-mail, your handle, what you
        paid and were paid), Ever Now is the controller, and the{" "}
        <a href="/privacy">Privacy Policy</a> applies.
      </p>

      <H2 s={S["what-ever-now-processes"]}>2. What Ever Now processes, and why</H2>
      <ul>
        <li>
          <strong>Identity:</strong> an e-mail address, used to send a one-time sign-in link and to
          create the account behind a first payment.
        </li>
        <li>
          <strong>Payments:</strong> the amounts, the slot they bought, and the payout account of
          the seller, processed through Stripe; the card itself never reaches Ever Now.
        </li>
        <li>
          <strong>The boards:</strong> a seller's handle, rank claims, time sold and money earned,
          published as the seller's public page and on the boards.
        </li>
        <li>
          <strong>Delivery:</strong> the slot's start and end, whether it was honoured, and any
          dispute about that one question.
        </li>
      </ul>
      <p>Ever Now processes nothing for its own advertising, and sells no data to anyone.</p>

      <H2 s={S.instructions}>3. Instructions</H2>
      <p>
        Ever Now processes your data only on your documented instructions (the Terms, this Addendum,
        and the actions you take on the market), unless the law requires otherwise, in which case
        Ever Now tells you first if it may.
      </p>

      <H2 s={S["sub-processors"]}>4. Sub-processors</H2>
      <p>
        Ever Now uses the sub-processors listed at <a href="/subprocessors">/subprocessors</a>, each
        for one named purpose. That page is the notice: a new sub-processor appears there before it
        processes anything, and you may object in writing within the notice period, in which case
        Ever Now will not process your data with it.
      </p>

      <H2 s={S.security}>5. Security</H2>
      <p>
        The measures Ever Now applies are described at <a href="/security">/security</a>: no
        passwords, a session cookie scripts cannot read, card data held only by the payment
        processor, an append-only ledger whose whole chain is verified, and pages that cannot be
        framed. Ever Now keeps those measures current and does not weaken them without a new version
        of that page.
      </p>

      <H2 s={S["breach-notice"]}>6. Breach notice</H2>
      <p>
        If Ever Now becomes aware of a breach affecting your data, Ever Now notifies you without
        undue delay and within <em>[to be set: e.g. 72 hours]</em> of becoming aware, with what is
        known and what is being done.
      </p>

      <H2 s={S["assistance-and-rights"]}>7. Assistance and rights</H2>
      <p>
        Ever Now helps you answer a data-subject request that concerns data Ever Now processes for
        you, and deletes or returns that data at the end of the relationship, except what the law or
        the ledger's integrity requires Ever Now to keep. Money records are kept as long as the
        money rules demand, and no longer.
      </p>

      <H2 s={S.transfers}>8. Transfers</H2>
      <p>
        Where a sub-processor is outside the region the data comes from, the transfer rests on the
        mechanism that sub-processor offers <em>(to be confirmed per provider)</em>, named on the
        sub-processor page.
      </p>

      <H2 s={S["governing-law"]}>9. Governing law</H2>
      <p>
        This Addendum is governed by the law named in the <a href="/tos">Terms of Service</a>{" "}
        <em>(to be confirmed)</em>.
      </p>

      <H2 s={S.changes}>10. Changes</H2>
      <p>
        Each version carries its own anchor (<a href="#v1">#v1</a> for this one) and date.
      </p>

      <p>
        <a class="chip" href="/subprocessors">
          Sub-processors
        </a>{" "}
        <a class="chip" href="/security">
          Security
        </a>{" "}
        <a class="chip" href="/privacy">
          Privacy Policy
        </a>
      </p>
    </main>
  );
}
