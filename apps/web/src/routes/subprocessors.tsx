// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";

/**
 * `/subprocessors` — who processes personal data on the market's behalf, version 1, honestly
 * marked as a draft (Feature 025). Same posture as `/tos`: `noindex` and out of the sitemap until
 * the text is approved, and no draft-review banner since it was lifted
 * (tos.tsx's header carries the ruling).
 *
 * The list is read from the code, not assumed — a sub-processor page that names a vendor the
 * product does not use is exactly as wrong as one that omits a vendor it does:
 *
 *  - Stripe: the payment processor and merchant-of-record rail — card charges, seller payouts,
 *    KYC (crates/contracts/payments; D66, D3).
 *  - Resend: the transactional mail provider — sign-in links and order mail
 *    (crates/plugins/mail-resend; crates/contracts/notifier names it "the provider today").
 *  - Cloudflare: DNS, TLS termination and the edge in front of now.ever.co.
 *  - OpenRouter and OpenAI: the moderation screen. Text submitted for publication goes through the
 *    gateway (crates/plugins/model-openrouter) to the model `openai/gpt-5.6-luna`
 *    (crates/plugins/moderation-ai), with zero-retention and no-training filters on every request.
 *    When the account has no credit for it, the free model `z-ai/glm-5.3:free` answers, and the one
 *    provider that serves it under those filters is Decart.
 *    `/privacy` names them because D85 requires it, and this page — which calls itself the whole
 *    list — names them too. `legal.spec.ts` holds every processor `/privacy` names
 *    to a row here. The upstream is named as `/privacy` and D85's disclosure name it; D104 binding
 *    constraint 6 records that under the zero-retention filter the request was served from Azure,
 *    and leaves reconciling that name to the ruling on the assistant's hosts. Nothing for the
 *    assistant is listed: it sends nothing anywhere yet.
 *  - Ever Now's own infrastructure: the application, the database and the ledger run on servers Ever Now
 *    operates itself, not on a hyperscaler (self-host is a constitution principle).
 *
 * Regions and the operating entity's name are open gates (OG-025-04): they are shown as
 * placeholders to be confirmed, never guessed.
 */
/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/subprocessors"];
const S = sectionsById(sections);

export default function SubprocessorsPage() {
  return (
    <main class="page-prose legal">
      <Title>Sub-processors · Ever Now</Title>
      <Meta
        name="description"
        content="The third parties that process personal data on behalf of the Ever Now market, what each one does, and where."
      />
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/subprocessors")} />

      <h1>Sub-processors</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2026-12-31
      </p>

      <p>
        Ever Now runs the market on its own servers. The third parties below process personal data
        on Ever Now's behalf for one named purpose each. This list is the whole list; when it
        changes, a new version of this page says what changed.
      </p>

      <H2 s={S["sub-processors"]}>1. Sub-processors</H2>
      <section class="table-scroll" aria-label="Sub-processors" tabindex="0">
        <table class="legal-table">
          <thead>
            <tr>
              <th>Provider</th>
              <th>Purpose</th>
              <th>Data</th>
              <th>Location</th>
            </tr>
          </thead>
          <tbody>
            <tr>
              <td>Stripe</td>
              <td>Payment processing, seller payouts, identity verification for payouts</td>
              <td>
                Name, e-mail, card (held by Stripe, never by Ever Now), payout account, KYC
                documents
              </td>
              <td>
                United States and the EU <em>(contracted region to be confirmed)</em>
              </td>
            </tr>
            <tr>
              <td>Resend</td>
              <td>Transactional e-mail: sign-in links, purchase and sale notices</td>
              <td>E-mail address, the message</td>
              <td>
                United States <em>(to be confirmed)</em>
              </td>
            </tr>
            <tr>
              <td>Cloudflare</td>
              <td>DNS, TLS and the edge network in front of now.ever.co</td>
              <td>IP address, request metadata, in transit</td>
              <td>Global edge; nearest point of presence</td>
            </tr>
            <tr>
              <td>OpenRouter</td>
              <td>
                Routing the screening of text submitted for publication to the model that answers it
              </td>
              <td>
                The submitted text only: display names, summaries, bios, what a buyer should bring,
                handles, tag names, link destinations and labels, feedback
              </td>
              <td>United States</td>
            </tr>
            <tr>
              <td>OpenAI</td>
              <td>The model that screens text submitted for publication</td>
              <td>The submitted text only, as above</td>
              <td>United States</td>
            </tr>
            <tr>
              <td>Decart</td>
              <td>
                The model that screens text submitted for publication when OpenAI's is not available
              </td>
              <td>The submitted text only, as above</td>
              <td>United States</td>
            </tr>
            <tr>
              <td>Ever Now's own infrastructure</td>
              <td>Hosting the application, the database and the ledger</td>
              <td>Everything the market stores</td>
              <td>
                <em>Region to be stated</em>
              </td>
            </tr>
          </tbody>
        </table>
      </section>

      <H2 s={S["not-on-this-list"]}>2. What is not on this list</H2>
      <p>
        No analytics vendor, no advertising network and no customer-support platform processes data
        for the market today. If one is added, it appears here before it starts.
      </p>

      <H2 s={S.changes}>3. Changes</H2>
      <p>
        Each version carries its own anchor (<a href="#v1">#v1</a> for this one) and date. Buyers
        and sellers who have accepted the <a href="/dpa">Data Processing Addendum</a> are notified
        of a new sub-processor before it processes their data.
      </p>

      <p>
        <a class="chip" href="/dpa">
          Data Processing Addendum
        </a>{" "}
        <a class="chip" href="/privacy">
          Privacy Policy
        </a>{" "}
        <a class="chip" href="/security">
          Security
        </a>
      </p>
    </main>
  );
}
