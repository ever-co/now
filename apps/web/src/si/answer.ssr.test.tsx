// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import type { SearchResults } from "~/server/search";

import { answerOf, SI_MAX_TERMS, termsOf, topicOf } from "./answer";

const hrefs = (question: string) => answerOf(question, []).links.map((link) => link.href);
const results = (over: Partial<SearchResults>): SearchResults =>
  ({ sellers: [], tags: [], ...over }) as SearchResults;

describe("topicOf", () => {
  it("sends a question to the page that answers it", () => {
    expect(hrefs("What are the fees?")).toContain("/pricing");
    expect(hrefs("How do payouts work?")).toContain("/dashboard?view=wallet");
    expect(hrefs("Can I get a refund?")).toContain("/refunds");
    expect(hrefs("Sell two hours a week")).toContain("/dashboard?view=sell");
    expect(hrefs("Which tags are busy today?")).toContain("/tags");
    expect(hrefs("show my bids")).toContain("/dashboard?view=bids");
    expect(hrefs("Where are the API docs?")).toContain("/docs/api");
  });

  it("leaves a request for somebody's time to the search", () => {
    for (const text of [
      "Two hours with a Rust engineer",
      "An AI agent for research",
      "A designer to review my site",
      "Find someone who writes Rust",
    ]) {
      expect(topicOf(text), text).toBeNull();
    }
  });

  it("links only to paths on this site", () => {
    for (const text of ["fees", "refund", "payout", "sell my time", "rank", "stats", "dark mode"]) {
      for (const link of answerOf(text, []).links) expect(link.href, text).toMatch(/^\/(?!\/)/);
    }
  });
});

describe("termsOf", () => {
  it("keeps the words that say what for, once each, in order", () => {
    expect(termsOf("Find someone who writes Rust, good Rust!")).toEqual(["rust"]);
    expect(termsOf("An AI agent for research")).toEqual(["ai", "agent", "research"]);
    expect(termsOf("a C++ or C# person")).toEqual(["c++", "c#"]);
  });

  it("is bounded, whatever is pasted in", () => {
    const many = Array.from({ length: 200 }, (_, i) => `skill${i}`).join(" ");
    expect(termsOf(many)).toHaveLength(SI_MAX_TERMS);
    expect(termsOf("x".repeat(500))).toEqual([]);
  });
});

describe("answerOf", () => {
  const maya = { handle: "maya-chen", display_name: "Maya Chen", tagline: "Rust" };

  it("lists people first, then tags, each once", () => {
    const answer = answerOf("rust databases", [
      results({ sellers: [maya], tags: [{ tag: "rust", claims_today: 1 }] } as never),
      results({ sellers: [maya], tags: [{ tag: "databases", claims_today: 2 }] } as never),
    ]);
    expect(answer.links.map((link) => [link.label, link.note])).toEqual([
      ["Maya Chen", "Rust"],
      ["rust", "1 rank claimed today"],
      ["databases", "2 ranks claimed today"],
    ]);
  });

  it("tells nobody sells it apart from we could not look", () => {
    expect(answerOf("quantum plumbing", [results({})]).text).toContain(
      "Nobody on Ever Now matches",
    );
    expect(answerOf("quantum plumbing", null).text).toContain("Search is not answering");
  });

  it("asks for a few words when there is nothing to look up", () => {
    expect(answerOf("hello?", []).text).toContain("Say what you need");
  });
});
