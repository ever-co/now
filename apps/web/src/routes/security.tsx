// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { H2 } from "~/anchors";
import { ContactAddress } from "~/contact-address";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

/**
 * `/security` — how the market protects money and identity, in plain words, version 1, honestly
 * marked as a draft (Feature 025). Same posture as `/tos`: `noindex` and out of the sitemap until
 * the text is approved, and no draft-review banner since it was lifted
 * (tos.tsx's header carries the ruling).
 *
 * Every statement is read out of the running code, in the same discipline as `/docs/how-it-works`:
 *
 *  - No passwords: sign-in is a one-time e-mailed link, 15 minutes, single use (crates/auth; D12).
 *  - The session cookie is HttpOnly, SameSite=Lax, Secure over HTTPS, 30 days (`~/server/session`).
 *  - A per-address limit on sign-in links that holds under concurrency
 *    (crates/auth/tests/login_rate_limit_race.rs).
 *  - Card data never touches Ever Now: Stripe hosts the payment page and holds the card
 *    (crates/contracts/payments; D66 merchant of record).
 *  - Money is an append-only ledger whose whole chain is verified (ever-now-ledger integrity tests).
 *  - Nothing on the main origin may be framed: X-Frame-Options DENY and frame-ancestors 'none'
 *    (serve.mjs, vite.config.ts).
 *  - Idempotent money effects: repeated submissions do not repeat charges (Feature 010,
 *    e2e/idempotent-retry.spec.ts).
 *
 * The disclosure mailbox is an open gate (OG-025-05): `security@ever.co` is shown as proposed.
 */
/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/security"];
const S = sectionsById(sections);

export default function SecurityPage() {
  return (
    <main class="page-prose legal">
      <Title>Security · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="How the Ever Now market protects your money and your identity: no passwords, no card data on our servers, a verified ledger, and how to report a vulnerability."
      />
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/security")} />

      <h1>Security</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2026-12-13
      </p>

      <p>
        What Ever Now does to protect your money and your identity, in words a buyer or seller can
        check. This page describes what we do. It does not promise that nothing can go wrong: the{" "}
        <a href="/tos">Terms of Service</a> say what we answer for.
      </p>

      <H2 s={S.identity}>1. Identity</H2>
      <p>
        There are no passwords on Ever Now, so there is none to steal or reuse. You sign in with a
        link sent to your e-mail address; the link works once and expires after 15 minutes. Whoever
        reads your e-mail can use it, so keep that account safe. The number of links one address can
        request is limited, and the limit holds even when many requests arrive at the same moment.
        Your session lives in one cookie that scripts cannot read, is sent only to now.ever.co, and
        expires after 30 days or when you sign out.
      </p>

      <H2 s={S.money}>2. Money</H2>
      <p>
        Your card never touches Ever Now's servers. The card fields are served by Stripe inside our
        page (or on Stripe's own page as a fallback), and Stripe holds the card and processes the
        charge; Ever Now receives a confirmation, not a number.
      </p>
      <p>
        Every bid and every rank claim is written to an append-only ledger whose entire chain is
        verified: a changed entry breaks the chain and is refused, not overlooked. Sending the same
        payment twice cannot charge you twice: every money effect is idempotent.
      </p>

      <H2 s={S.pages}>3. The pages</H2>
      <p>
        No page on now.ever.co can be framed by another site, so a button you press here is the
        button you see. Every public page is complete HTML from our server, and the only third party
        any page talks to is the payment processor, on the payment page, when you pay.
      </p>

      <H2 s={S.reporting}>4. Reporting a vulnerability</H2>
      <p>
        If you find a way to take money or identity that should not be possible, tell us before you
        tell anyone else: <ContactAddress address="security@ever.co" />{" "}
        <em>(proposed; to be confirmed)</em>. Describe what you found and how to reproduce it. We do
        not pursue researchers who report in good faith, and we will tell you what we did about it.
      </p>

      <H2 s={S.changes}>5. Changes</H2>
      <p>
        Each version carries its own anchor (<a href="#v1">#v1</a> for this one) and date.
      </p>

      <p>
        <a class="chip" href="/privacy">
          Privacy Policy
        </a>{" "}
        <a class="chip" href="/subprocessors">
          Sub-processors
        </a>{" "}
        <a class="chip" href="/tos">
          Terms of Service
        </a>
      </p>
    </main>
  );
}
