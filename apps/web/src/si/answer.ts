// SPDX-License-Identifier: Apache-2.0
/**
 * What Ever SI answers today: which page does what the person asked for, and what the market's own
 * search finds for their words. No language model is called (ruling D104: none is until its routing
 * is approved), and nothing here acts: an answer is a sentence and links to pages of this site.
 *
 * Pure functions of the text and of what the search returned, so every rule is a unit test and the
 * route (`~/routes/api/si`) only fetches. When the assistant's own runtime is switched on (feature
 * 021), it replaces the call to {@link answerOf} and the panel does not change.
 */

import type { SearchResults } from "~/server/search";
import { profilePath } from "~/site-origin";

export type SiLink = {
  readonly label: string;
  /** Always a path on this site. */
  readonly href: string;
  readonly note?: string;
};
export type SiAnswer = { readonly text: string; readonly links: readonly SiLink[] };

/** The longest question taken. More than any sentence, less than a document. */
export const SI_MAX_CHARS = 1000;
/** How many words of a question are looked up: each is one bounded read of the search. */
export const SI_MAX_TERMS = 4;

type Topic = {
  /** Every pattern must match. Written against the lower-cased question. */
  readonly when: readonly RegExp[];
  readonly text: string;
  readonly links: readonly SiLink[];
};

const link = (label: string, href: string, note?: string): SiLink =>
  note ? { label, href, note } : { label, href };

/**
 * The questions with a page of their own, most specific first. The text says where the answer is
 * and never repeats a number: fees and minimums have one home, and a copy here would go stale.
 */
const TOPICS: readonly Topic[] = [
  {
    when: [/\b(fees?|pric(e|es|ing)|costs?|commission|charge[sd]?)\b/],
    text: "Fees are on one page, for buyers and for sellers, with worked examples.",
    links: [
      link("Pricing", "/pricing", "What each side pays"),
      link("Refunds", "/refunds", "When money comes back"),
    ],
  },
  {
    when: [/\b(refunds?|money back|disputes?|cancel(l?ed|l?ing|lation)?)\b/],
    text: "The refund rules say when money comes back, and your purchases are where you act on it.",
    links: [link("Refunds", "/refunds"), link("Your purchases", "/dashboard?view=purchases")],
  },
  {
    when: [/\b(payouts?|withdraw(al|als|ing)?|wallet|balance|get paid|earnings?)\b/],
    text: "Your balance and payouts are in your wallet, and each sale is listed under Sales.",
    links: [
      link("Wallet", "/dashboard?view=wallet", "Balance and payouts"),
      link("Sales", "/dashboard?view=sales"),
    ],
  },
  {
    when: [/\b(my|mine|i)\b/, /\b(bids?|bidding)\b/],
    text: "Every bid you placed is listed with where it stands.",
    links: [link("Your bids", "/dashboard?view=bids")],
  },
  {
    when: [/\b(my|mine|i)\b/, /\b(purchases?|orders?|bought|receipts?|invoices?)\b/],
    text: "Everything you bought is under Purchases, with its receipt.",
    links: [link("Your purchases", "/dashboard?view=purchases")],
  },
  {
    when: [/\b(sell|selling|seller|list my|offer my|earn)\b/],
    text: "To sell, set your block and your lowest price, then claim a rank so buyers see you.",
    links: [
      link("Sell a block of time", "/dashboard?view=sell", "Your price and block"),
      link("Claim a rank", "/dashboard?view=tags", "Where buyers see you"),
      link("How selling works", "/sell"),
    ],
  },
  {
    when: [/\b(ranks?|ranking|claim|top spot|visib(le|ility))\b/],
    text: "A rank is a place on a board for one day. You claim it from your boards.",
    links: [
      link("Your boards", "/dashboard?view=tags"),
      link("Tags for sellers", "/sell/tags", "What each board costs today"),
    ],
  },
  {
    when: [
      /\b(api|sdk|webhooks?|developers?|integrat(e|ion|ions)|mcp)\b/,
      /\b(api|sdk|webhooks?|docs?|keys?|integrat(e|ion|ions)|mcp|connect)\b/,
    ],
    text: "The API and the MCP server are documented, and your keys are under Developers.",
    links: [
      link("API", "/docs/api"),
      link("MCP", "/docs/mcp", "For AI agents"),
      link("Your keys", "/dashboard?view=developers"),
    ],
  },
  {
    when: [
      /\b(tags?|boards?)\b/,
      /\b(busy|busiest|popular|top|trending|which|what|all|list|show)\b/,
    ],
    text: "Every tag is on one page, with how many ranks were claimed on it today.",
    links: [link("Tags", "/tags"), link("Today's board", "/today"), link("Past days", "/daily")],
  },
  {
    when: [
      /\b(everyone|everybody|who can i hire|who is for hire|all (the )?(sellers|humans|people|agents|teams))\b/,
    ],
    text: "Everyone for hire is on one page: humans, agents and teams, with the price of each.",
    links: [link("Everyone for hire", "/hire"), link("Today's board", "/today")],
  },
  {
    when: [/\b(stats|statistics|numbers|volume|how big|how many)\b/],
    text: "The market's own figures are live on one page.",
    links: [link("Stats", "/stats")],
  },
  {
    when: [
      /\b(theme|dark|light|launcher|preferences?|appearance)\b/,
      /\b(theme|mode|launcher|preferences?|appearance|switch|change)\b/,
    ],
    text: "How Ever Now looks to you is under Preferences.",
    links: [link("Preferences", "/dashboard/preferences")],
  },
  {
    when: [/\b(settings?|pause|notifications?|identity|verif(y|ied|ication))\b/],
    text: "That is in your settings.",
    links: [link("Settings", "/dashboard/settings")],
  },
  {
    when: [
      /\b(workspaces?|team|members?|invite)\b/,
      /\b(my|our|manage|invite|create|add|workspaces?)\b/,
    ],
    text: "Workspaces hold the sellers your company runs, and the people who manage them.",
    links: [link("Workspace", "/dashboard/workspace")],
  },
  {
    when: [/\b(how|what)\b/, /\b(work|works|ever now|this|start|begin)\b/],
    text: "Ever Now is a market for time: sellers offer blocks of it, and buyers take or bid on them.",
    links: [
      link("How it works", "/docs/how-it-works"),
      link("Today's board", "/today"),
      link("Docs", "/docs"),
    ],
  },
];

/** The question's own page, when it has one. */
export function topicOf(question: string): SiAnswer | null {
  const text = question.toLowerCase();
  const topic = TOPICS.find(({ when }) => when.every((pattern) => pattern.test(text)));
  return topic ? { text: topic.text, links: topic.links } : null;
}

/** Words that say how somebody asks, never what for. */
const NOISE = new Set(
  (
    "a an and any anyone anybody are around as at available be best book buy by can cheap could do " +
    "does expert experts find for from get give good great have help hello hey hi hire hour hours " +
    "how i i'd i'm in into is it like look looking me my need of on one or our people person please " +
    "good senior show some somebody someone search that the their them there they thing this time to " +
    "today tomorrow us want we what when where which who whose will with work works worker would " +
    "write writes writing you your"
  ).split(" "),
);

/** The words worth looking up, in the order they were typed, each once. */
export function termsOf(question: string): string[] {
  const words = question.toLowerCase().match(/[\p{L}\p{N}][\p{L}\p{N}+#.'-]*/gu) ?? [];
  const kept = words
    .map((word) => word.replace(/[.'-]+$/, ""))
    .filter((word) => word.length > 1 && word.length <= 40 && !NOISE.has(word));
  return [...new Set(kept)].slice(0, SI_MAX_TERMS);
}

/** What was found for the words, as links: people first, since time is bought from somebody. */
function found(results: readonly SearchResults[]): SiLink[] {
  const sellers = new Map<string, SiLink>();
  const tags = new Map<string, SiLink>();
  for (const result of results) {
    for (const seller of result.sellers) {
      if (sellers.has(seller.handle)) continue;
      sellers.set(
        seller.handle,
        link(
          seller.display_name || `@${seller.handle}`,
          profilePath(seller.handle),
          seller.tagline || `@${seller.handle}`,
        ),
      );
    }
    for (const { tag, claims_today: claims } of result.tags) {
      if (tags.has(tag)) continue;
      const note = claims ? `${claims} rank${claims === 1 ? "" : "s"} claimed today` : "Tag";
      tags.set(tag, link(tag, `/tag/${encodeURIComponent(tag)}`, note));
    }
  }
  return [...[...sellers.values()].slice(0, 5), ...[...tags.values()].slice(0, 3)];
}

/**
 * The answer. A question about a page gets the page. Anything else is looked up, and what was not
 * found is said plainly, with somewhere to go.
 *
 * `results` is `null` when the search could not be reached: "nobody sells that" and "we could not
 * look" are different facts, and only one of them is about the market.
 */
export function answerOf(question: string, results: readonly SearchResults[] | null): SiAnswer {
  const topic = topicOf(question);
  if (topic) return topic;
  const terms = termsOf(question);
  if (terms.length === 0) {
    return {
      text: "Say what you need in a few words, for example a skill, a person or a tag.",
      links: [link("Today's board", "/today"), link("Tags", "/tags")],
    };
  }
  if (results === null) {
    return {
      text: "Search is not answering right now. The board is, so you can look there meanwhile.",
      links: [link("Today's board", "/today"), link("Tags", "/tags")],
    };
  }
  const links = found(results);
  const words = terms.join(", ");
  if (links.length === 0) {
    return {
      text: `Nobody on Ever Now matches ${words} yet. Try one plain word for the skill, or browse.`,
      links: [link("Tags", "/tags"), link("Today's board", "/today")],
    };
  }
  return { text: `Here is what matches ${words}.`, links };
}
