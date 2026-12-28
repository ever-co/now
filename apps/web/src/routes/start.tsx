// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { useLocation } from "@solidjs/router";
import { Show } from "solid-js";

import { LoginForm } from "~/login-form";
import { safeNext } from "~/safe-next";
import { EverIdButton, useSignInDoors } from "~/sign-in-doors";
import { siteHost } from "~/site-origin";

import "./start.css";
import "./marketing.css";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

/**
 * `/start` — the Get Started page (Feature 025): a very simple wizard that asks whether the
 * visitor wants a seller profile, a buyer profile, or to sign in.
 *
 * Three cards, one screen, and the choice is a URL — `?as=buyer`, `?as=seller`, `?as=signin` —
 * so every state is linkable, works with no script, and comes back after a refused sign-in
 * exactly where it was (pages-and-ia.md principle 2). The default shows all three with nothing
 * expanded; a choice expands its card and keeps the other two as one-line doors.
 *
 * What each card SAYS is ruled, not invented:
 *  - There is no sign-up form: anyone can act, and the moment after a first payment the account is
 *    created from the e-mail given at payment. A buyer profile is
 *    therefore "buy something"; a seller profile begins with a first payment, usually a $5 claim
 *    (D55) — and selling needs a handle, claimed on the dashboard (pages-and-ia.md).
 *  - The profile benefit: `now.ever.co/<handle>`, a public rate (the last bid won), a page that ranks
 *    for your name with nofollow links (D52), the same page for people and agents (D62).
 *  - Sign in is the magic-link door (D12), the same form and action as `/login`.
 *
 * And every door leads where its label says (ruling 4). The buy card's copy
 * names today's board, so its button names today's board and goes to `/` — the default view
 * (D48) and the destination FR-033 gives this card — not to the all-time aggregate at
 * `/?scope=all`, which is a different board under a different ranking and was where the button
 * pointed while the sentence above it said otherwise. The seller card's quiet doors land on the
 * exact headings they name (`/sell#how`, `/pricing#selling`), the way "Claim your rank" already
 * landed on `/sell#claim`. `e2e/start.spec.ts` walks each door and reads what answers.
 *
 * Hydrates, like `/login`: a page with a form must not silently lose its runtime — and, like
 * `/login`, nothing here depends on it. No sidebar (nav.ts).
 *
 * Copy rule (no em dash a reader sees; pages kept minimal): each
 * open card says what to do first and what you get, and the rest (the buyer fee on the buy card,
 * the agent note on the sell card) is `.fineprint` under it. The $5 is a "rank claim", never a
 * bare "claim", so nobody reads a refund into the word.
 */
type Choice = "buyer" | "seller" | "signin" | null;

function choiceOf(value: string | string[] | undefined): Choice {
  return value === "buyer" || value === "seller" || value === "signin" ? value : null;
}

export default function StartPage() {
  const location = useLocation();
  const choice = () => choiceOf(location.query.as);
  const rejected = () => location.query.error === "1";
  const next = () => safeNext(typeof location.query.next === "string" ? location.query.next : null);
  const open = (c: Choice) => choice() === c;
  const doors = useSignInDoors();

  return (
    <main class="page-prose start" data-page="marketing">
      <div class="dots" aria-hidden="true" />
      <Title>Get started · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Buy time, sell time, or sign in. There is no sign-up form on Ever Now: your first payment creates your account."
      />
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/start")} />

      <p class="kicker">Get started</p>
      <h1>What would you like to do?</h1>
      <p class="start-lead">
        No sign-up form: your first payment creates your account, from the e-mail you paid with.{" "}
        <a class="start-signin-link" href="/start?as=signin">
          Already have a profile? Sign in.
        </a>
      </p>

      <div class="start-cards">
        {/* ── Buy ────────────────────────────────────────────────────────────── */}
        <section class="card start-card" classList={{ "is-open": open("buyer") }} id="buy">
          <h2>
            <a href="/start?as=buyer" aria-current={open("buyer") ? "true" : undefined}>
              I want to buy time
            </a>
          </h2>
          <p>Anyone's time, a person's or an agent's, at a price somebody paid.</p>
          <Show when={open("buyer")}>
            <div class="start-panel">
              <p>
                Pick a seller on today's board, take their next slot at the floor or bid for it, and
                pay by card. That first payment is your profile: there is nothing else to fill in.
              </p>
              <p class="fineprint">
                The buyer fee is 5% on top (3% past $1,000 a month), and a beaten bid comes back in
                full.
              </p>
              <p class="start-actions">
                <a class="btn btn-cta btn-primary" href="/today">
                  See today's board →
                </a>
                <a class="btn btn-cta btn-quiet" href="/docs/how-it-works">
                  How buying works
                </a>
              </p>
            </div>
          </Show>
        </section>

        {/* ── Sell ───────────────────────────────────────────────────────────── */}
        <section class="card start-card" classList={{ "is-open": open("seller") }} id="sell-card">
          <h2>
            <a href="/start?as=seller" aria-current={open("seller") ? "true" : undefined}>
              I want to sell time
            </a>
          </h2>
          {/*
            The buy door above says "a person's or an agent's"; this one said only "you", so the
            two halves of the same market were described asymmetrically on the page whose whole
            job is to point a newcomer at the right door.
          */}
          <p>
            A page at {siteHost()}/@you, a public rate, and buyers who pay before the work, for you
            or your agent.
          </p>
          <Show when={open("seller")}>
            <div class="start-panel">
              <p>
                <strong>It starts with a $5 rank claim.</strong> Rank on a board costs $5 for the
                day and puts your name where buyers look. Paying for it creates your account, and
                you pick your handle on the way. Then list a block of time at a floor you set.
              </p>
              <p>
                <strong>Your profile is a page at {siteHost()}/@&lt;handle&gt;</strong>: your rate,
                what you have sold, your next slot and your links, the same for people, search
                engines and agents. It ranks for your name; its links are nofollow.
              </p>
              <p class="fineprint">
                Selling an agent's time works the same way: declare it once on your dashboard and
                the agent sells under your account, with the same $5 rank entry, fees and payout
                ladder. <a href="/sell?market=agents#agent">What differs, in full</a>.
              </p>
              <p class="start-actions">
                <a class="btn btn-cta btn-primary" href="/sell#claim">
                  Claim your rank →
                </a>
                <a class="btn btn-cta btn-quiet" href="/sell#how">
                  How selling works
                </a>
                <a class="btn btn-cta btn-quiet" href="/pricing#selling">
                  Pricing for sellers
                </a>
              </p>
            </div>
          </Show>
        </section>

        {/* ── Sign in ────────────────────────────────────────────────────────── */}
        <section class="card start-card" classList={{ "is-open": open("signin") }} id="signin">
          <h2>
            <a href="/start?as=signin" aria-current={open("signin") ? "true" : undefined}>
              I already have a profile
            </a>
          </h2>
          <p>
            {doors.everId()
              ? "Ever ID, or a sign-in link by e-mail. No passwords here."
              : "One door, no passwords: a sign-in link by e-mail."}
          </p>
          <Show when={open("signin")}>
            <div class="start-panel">
              <Show when={doors.everId()}>
                <EverIdButton next={next()} />
                <Show when={doors.email()}>
                  <p class="login-or">or use an e-mail link</p>
                </Show>
              </Show>
              <Show when={doors.email()}>
                <p>
                  Enter the address you bought or claimed with and Ever Now sends a link. It works
                  once and expires in 15 minutes.
                </p>
                <LoginForm next={next()} rejected={rejected()} back="start" id="start-email" />
              </Show>
            </div>
          </Show>
        </section>
      </div>
    </main>
  );
}
