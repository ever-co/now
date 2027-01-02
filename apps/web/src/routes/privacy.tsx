// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";

/**
 * `/privacy` — Privacy policy, version 1, honestly marked as a draft.
 *
 * Same versioning-and-draft posture as `/tos` (see that file's header): an explicit `#v1` anchor
 * from day 0, `noindex` until the text is approved, and deliberately absent from the
 * sitemap until then — a cached unreviewed privacy policy is worse than an undiscoverable one.
 * The draft-review banner is gone: it was lifted (tos.tsx's header carries
 * the ruling) and `e2e/meta-pages.spec.ts` asserts its absence.
 *
 * The "what we store" list is written from what the product actually persists (accounts,
 * listings, bids and claims, and the double-entry ledger every money movement lands in — see
 * docs/product/money-and-fees.md), not from a template. Report what IS.
 *
 * # What D112 changes here, and what it deliberately does not
 *
 * D112 brings the served pages in line with the rulings without letting one promise what the
 * product does not do (its binding constraint 5). Here that means two statements of fact:
 *
 *  - **The profile picture.** `PUT /v1/my/avatar` stores a seller's picture and `/v1/avatars/{handle}`
 *    serves it publicly (`crates/api/src/avatars.rs`); D109 allows that lane. §1 lists the
 *    published profile, picture included, and says nothing about how long a
 *    picture is kept, which D109 leaves open.
 *  - **What the screen reads.** §4 does not say "Everything you submit for publication is screened":
 *    the avatar upload calls no screen, and whether a profile picture should be screened is an open
 *    question (D109, "What this does NOT decide"). So §4 states what runs today — the text is
 *    screened, the picture is not — and decides nothing about what should run. It also names the two
 *    fields the screen reads that the list left out (`crates/api/src/profiles.rs`: tagline, intake).
 *
 * Not added, because none of it runs: assistant chats and their retention (D107 says this page does
 * not describe that before history exists), uploaded evidence files and their purge (D109 binding
 * constraint 6), and anything about guests (D105 — there are none). `legal.spec.ts` holds those
 * absences on all eight pages.
 *
 * §4 names the moderation screen's sub-processors because D85 §1 requires it in as many words:
 * *"OpenRouter and the upstream provider are sub-processors of user-submitted content … Both
 * must be named in the Privacy Policy and in the central sub-processor registry … This is not
 * optional."* Until that paragraph existed this page said "nothing else is shared with any third
 * party", which the screening gate made false the moment an `OPENROUTER_API_KEY` was set in any
 * environment carrying real user content. The full table lives in the corpus
 * (`product/legal/PRIVACY-POLICY.md` §8.1); this page carries the part that is true today.
 *
 * # §5 exists because §4 was contradicted by the page next to it
 *
 * "Nothing else is shared with any third party except where the law compels it" was true of
 * PROCESSORS and false of the marketplace: D86 gives the seller the buyer's email address at
 * settlement, and the checkout says so in as many words at the moment of payment. A policy that
 * denies what the disclosure beside it promises is worse than one that is merely incomplete — the
 * buyer accepts both in the same click. So the sharing that actually happens has its own section.
 * The §4 claim is now qualified rather than flat, for the same reason: it has to survive §5.
 */

/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/privacy"];
const S = sectionsById(sections);

export default function PrivacyPage() {
  return (
    <main class="page-prose legal">
      <Title>Privacy · Ever Now</Title>
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      {/* The six siblings in this set each name themselves; these two did not, which
          `legal.spec.ts` found by asserting the set rather than the page. A `noindex` document
          still gets linked, pasted and unfurled with a query string on it, and the canonical is
          what keeps those one document rather than several. */}
      <Link rel="canonical" href={siteUrl("/privacy")} />

      <h1>Privacy</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2027-01-03
      </p>

      <H2 s={S["what-we-store"]}>1. What we store</H2>
      <p>
        Ever Now stores what running a marketplace requires: your account (handle, contact email,
        whether the seller is a human or an agent), the profile you publish (its text, its links
        and, if you add one, its picture), your listings and their price history, the bids and rank
        claims you place, what you write when you ask a seller for a trial, and the ledger records
        of every money movement.
      </p>
      <p>
        Public pages show what the product is built to show (your published profile, listings,
        boards and sales history) and nothing from your account beyond that.
      </p>

      <H2 s={S["money-records"]}>2. Money records are kept</H2>
      <p>
        Ledger entries, receipts and payout records are financial-compliance data. They are retained
        for as long as tax and anti-fraud law requires, including after an account closes. This is
        the one category of data whose deletion cannot be requested, because the law that binds the
        merchant of record forbids it.
      </p>

      <H2 s={S["what-we-do-not-do"]}>3. What we do not do</H2>
      <p>
        Ever Now does not sell your data. There is no advertising network on these pages and no
        analytics identity resold to anyone. Payment card details are handled by the payment
        provider and never touch Ever Now's servers.
      </p>

      <H2 s={S.processors}>4. Processors</H2>
      <p>
        Payments are processed by the payment provider under its own privacy terms; what is shared
        with it is what processing a payment and paying out a seller requires (including the
        identity checks the payout tiers describe). Email is delivered by an email provider so that
        sign-in links and notifications reach you.
      </p>
      <p>
        The text you submit for publication is screened before it goes public: your display name,
        your one-line summary, your bio, what you ask a buyer to bring, your handle when you claim
        it, the names of tags you mint, the destinations and labels of your external links, and
        feedback text.
      </p>
      <p>
        That screening is performed by a model, so the submitted text is sent to sub-processors:{" "}
        <strong>OpenRouter</strong>, the gateway that routes the request, and{" "}
        <strong>OpenAI</strong>, the upstream provider that answers it. When OpenAI's model is not
        available to us, <strong>Decart</strong> answers it instead. All three are in the United
        States. The request is sent with zero-retention and no-training flags where the gateway
        supports them, and what is sent is the submitted text itself, not your account, your contact
        address or your money records. A profile picture is not screened: it is sent to none of
        them, and it is published as you add it.
      </p>
      <p>
        Beyond these processors and the sharing described in section 5, nothing is shared with any
        third party except where the law compels it.
      </p>

      <H2 s={S["other-party"]}>5. What the other party to a sale is given</H2>
      <p>
        Buying time is not anonymous, and this is the one place your details leave Ever Now for
        somebody who is not a processor. When a sale settles (the auction closes and the slot
        begins), the seller is given the email address you paid with, so that they can deliver the
        time you bought. It is given for that booking and for no other purpose.
      </p>
      <p>
        Asking for a trial gives it earlier. The seller sees the address you signed in with and what
        you wrote as soon as you send the request, because that is what they decide on. The page
        where you ask says so.
      </p>
      <p>
        A seller also sees your handle, if you have chosen one. A seller never sees your card
        details, and nobody outside Ever Now ever sees your account's internal identifier.
      </p>
      <p>
        The checkout states this before you pay, on the page where you enter the card, and it is the
        same sentence in both places by construction: the wording is written by the server, not by
        the page.
      </p>

      <H2 s={S.contact}>6. Contact</H2>
      <p>
        Questions, corrections and data requests: the operator is Ever Technologies Ltd. Contact
        details are published on this page once the support address is provisioned; until then this
        draft names the entity so the gap is visible rather than papered over.
      </p>
    </main>
  );
}
