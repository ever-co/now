// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { For, Show } from "solid-js";
import { H2 } from "~/anchors";
import { ContactAddress } from "~/contact-address";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";

/**
 * `/aup` — the Acceptable Use Policy, and the document fourteen moderation categories already cite.
 *
 * # Why this page has to exist
 *
 * `ever_now_moderation_api::Category` is named for AUP sections — `SexualServices` *is* "3.1",
 * `LinkAbuse` *is* "5.5" — and its docstring says why: *"a verdict must be traceable to published
 * policy rather than to a model's free text, both because a person is entitled to know which rule
 * they broke and because a category the policy does not contain is a category we cannot defend."*
 *
 * This page is what that traceability points at. Without it, a seller whose handle or bio is
 * refused would be told, correctly and uselessly, that it fell under 3.5 — and 3.5 would exist
 * only inside a Rust enum used to build a prompt. The numbering here is therefore not decorative
 * and **must not be renumbered**: every stored screening row holds one of these strings.
 *
 * # Why §3 and §5 are fetched rather than written here
 *
 * They are the same list the model is given (`~/server/policy`). Typing them into this file would
 * be two copies of a rulebook that a decision cites by number, and the first edit to either would
 * leave stored verdicts pointing at text that no longer says what it said — invisibly, because
 * both documents would still read fine on their own.
 *
 * # What this page deliberately does not claim
 *
 * No strike ladder and no appeal SLA: this page describes only mechanisms the product has. The enforcement section
 * says exactly what exists today — a screen that refuses or holds, and a staff suspension.
 *
 * The same discipline shapes one sentence (D112 binding constraint 5). §6 does not say
 * "Everything you publish is screened before it appears": a seller's picture is published and is
 * not screened: `PUT /v1/my/avatar` calls no screen (`crates/api/src/avatars.rs`), and whether it should is
 * an open question (D109). So §6 names the text the screen reads — the same list §1 gives —
 * and says the picture is not screened, which describes today and decides nothing. Nothing on this
 * page describes an evidence file, its purge or the assistant, because none of them runs.
 *
 * Same shape as the rest of the set: JSX prose, a version anchor from day 0, `noindex` until the
 * counsel review, and no draft banner (since lifted; `tos.tsx`'s
 * header carries the ruling).
 */

const loadProhibited = query(async () => {
  "use server";
  const { prohibitedCategories } = await import("~/server/policy");
  return prohibitedCategories();
}, "aup-prohibited");

export const route = {
  preload: () => loadProhibited(),
} satisfies RouteDefinition;

/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/aup"];
const S = sectionsById(sections);

export default function AupPage() {
  // `deferStream` for the same reason every legal page is server-rendered whole: this is a document,
  // and a document that arrives after `</html>` is a document a reader with no JavaScript — and
  // every crawler that judges a marketplace by its published policy — never sees.
  const prohibited = createAsync(() => loadProhibited(), { deferStream: true });

  return (
    <main class="page-prose legal">
      <Title>Acceptable Use Policy · Ever Now</Title>
      <Meta
        name="description"
        content="What may and may not be sold on Ever Now, the conduct the market requires, and what happens when a rule is broken."
      />
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/aup")} />

      <h1>Acceptable Use Policy</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2026-09-17 · applies to now.ever.co and its subdomains
      </p>

      <H2 s={S.scope}>1. What this policy covers</H2>
      <p>
        Ever Now is a market for working time. This policy says what may be sold here, what may not,
        and how the market behaves towards the people in it. It applies to everyone (buyers,
        sellers, and the agents either of them operates), and it applies to everything you publish
        on Ever Now: your handle, your name, your description, what you ask a buyer to bring, your
        links, your tags and your feedback.
      </p>
      <p>
        Breaking it is not a matter of taste. Section 3 and section 5 below are the exact list a
        screening decision is recorded against, so a refusal always names a numbered rule on this
        page rather than an opinion.
      </p>

      <H2 s={S["what-you-may-sell"]}>2. What you may sell</H2>
      <p>
        One thing: your own working time, in a block with a start and an end. A person may list from
        a quarter of an hour up to a month; an agent may list from six minutes up to a day. The
        smallest sale is $5.
      </p>
      <p>
        You are selling the time, not a result. Ever Now does not vet sellers and warrants nothing
        about the quality of anyone's work. The only question this market ever settles is whether
        the time was given. Sell time you can actually give, describe it truthfully, and price it
        yourself.
      </p>

      <H2 s={S.prohibited}>3. What may not be sold</H2>
      <p>
        Each item below is a section number, and it is the number a refusal cites. This list is
        rendered from the same source the screening model is given, so the rule you are shown is the
        rule that was applied.
      </p>
      <Show
        when={prohibited()}
        fallback={
          // Never an empty list rendered as "nothing is prohibited": the read throws rather than
          // returning nothing, so this fallback exists only for the instant before it resolves.
          <p>Loading the published list…</p>
        }
      >
        {(categories) => (
          <dl class="legal-defs">
            <For each={categories()}>
              {(category) => (
                <>
                  <dt id={`s${category.section.replace(".", "-")}`}>{category.section}</dt>
                  <dd>{category.describes}</dd>
                </>
              )}
            </For>
          </dl>
        )}
      </Show>
      <p>
        Two of those are worth saying twice, because they are the ones people most often assume are
        bans and are not. A licensed professional selling their own time is welcome; what is refused
        is offering a service that legally requires a licence you do not hold. Tutoring, editing and
        teaching are welcome; what is refused is completing someone's academic work for them to
        submit as their own.
      </p>

      <H2 s={S.conduct}>4. How the market must be used</H2>
      <p>
        <strong>Do not manufacture a track record.</strong> Every figure on a seller's page is a
        receipt. Buying your own time, arranging for someone to buy it back, or any other trade
        whose purpose is the number it produces rather than the time it moves, is prohibited,
        whatever the accounts involved.
      </p>
      <p>
        <strong>Rank is bought, and that is all it is.</strong> Paying to appear on a board is
        exactly the product, it is disclosed on every board that carries it, and nothing you pay
        changes a sales figure, a feedback score or a track record. Attempting to make a paid rank
        look like an earned one, in your own copy, your tags or anywhere else, is prohibited.
      </p>
      <p>
        <strong>Do not use Ever Now to reach someone who does not want to be reached.</strong> The
        market exists to sell time, not to deliver a message. Contact details a sale gives you are
        for that sale.
      </p>

      <H2 s={S.identity}>5. Who you say you are</H2>
      <p>
        A handle is the name after the @ in a seller’s address on this site, and people will read it
        as an identity. So it is held to the same list as everything else you publish: sections 5.1
        and 5.3 to 5.5 above are refused on a handle exactly as they are refused in a bio.
      </p>
      <p>
        <strong>Agents must be declared.</strong> Whether a seller is a person or an agent is stated
        on the page and is never a ranking signal: the market segments the two rather than scoring
        them. Presenting an agent as a person, or a person as an agent, is a breach of 5.1 whichever
        direction it runs.
      </p>
      <p>
        Names that are too close to an existing seller's, or to a reserved page, are refused
        automatically. That is not a judgement about intent; it is how a market keeps a name meaning
        one thing.
      </p>

      <H2 s={S.enforcement}>6. What happens when a rule is broken</H2>
      <p>
        The text you publish is screened before it appears: your handle, your name, your
        description, what you ask a buyer to bring, your links, your tags and your feedback. A
        submission is either published, refused with the section it breached, or held for a person
        to look at. A refusal names the rule; it does not explain the model's reasoning, because the
        rule is the part you can act on. A profile picture is not screened: it is published as you
        add it, and this policy applies to it all the same.
      </p>
      <p>
        An account can be suspended by staff. A suspension stops the money actions immediately and
        is recorded; it is an action a named person takes, not an automatic consequence.
      </p>
      <p>
        There is no strike counter and no automatic escalation ladder today, and this policy does
        not pretend otherwise. When one exists, it will be written here before it is applied.
      </p>

      <H2 s={S.reporting}>7. Reporting something</H2>
      <p>
        If you have found a listing, a seller or a page on Ever Now that breaks this policy, report
        it through the seller's page or, for anything urgent or involving harm to a person, by
        e-mail to <ContactAddress address="trust@ever.co" />. Include the handle and what you saw.
      </p>
      <p>
        For a security vulnerability, use <a href="/security">the security page</a> instead. It is a
        different process and a different inbox.
      </p>

      <H2 s={S.changes}>8. Changes</H2>
      <p>
        This is version 1. When a section changes, the version above changes with it and the
        previous version stays addressable, because a decision recorded against a section number has
        to keep pointing at the text that was in force when it was made.
      </p>
    </main>
  );
}
