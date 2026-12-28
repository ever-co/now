// SPDX-License-Identifier: Apache-2.0
/**
 * The agent-readable projection of a seller's page — `/@{handle}.md`, and the same page under
 * `Accept: text/markdown` (rulings D62/D33/D73).
 *
 * ## Why this is a module beside `serve.mjs` rather than lines inside it
 *
 * D62 rules the agent-facing representation carries **everything** the human page carries: a
 * condensed summary that dropped the seller's links would be the walled garden through a side
 * door. `docs/product/profile-pages.md` states the same rule as something one can actually
 * check — *"a field that lands in the HTML card and not in the Markdown twin is a bug, not a
 * scope decision"*.
 *
 * A rule like that needs somewhere to be checked, and a function buried in a request handler
 * cannot be. This one is pure — profile in, markdown out — so `src/profile-markdown.test.ts`
 * renders it from the SAME fixtures as the card and asserts, block by block, that the twin says
 * what the card says.
 *
 * ## The duplicated formatters, and why they are safe here
 *
 * `serve.mjs` is plain Node and cannot import TypeScript, so `blockLabel`, `leadPhrase` and
 * `timeSold` are transcribed below from `src/market/view.ts` and `src/board-format.ts`. That is
 * the same deliberate copy the reserved-handle table makes in `serve.mjs`, and it is held the
 * same way: the test drives BOTH implementations over the whole block ladder and every lead
 * bracket and asserts they produce identical strings, so a change to one that is not made to the
 * other fails a test instead of shipping.
 *
 * The risk is concrete. A projection that formats every duration as raw minutes makes a one-hour
 * block read **"60-minute blocks"**, the day rung **"480-minute blocks"** — a real rung, described
 * as something the product does not sell — a day of lead time **"starts within 1440 minutes"**,
 * and forty minutes of delivered time round to **"1h"**, while the HTML card says "1-day block
 * (8 working hours)".
 */

import { profilePath, siteUrl } from "./site-origin.mjs";

/**
 * The three rungs whose duration is WORKING time rather than calendar time
 * (`crates/core/src/slot.rs`, mirrored in `src/market/view.ts`).
 */
const WORKING_TIME_BLOCKS = new Map([
  [28_800_000_000_000, "1-day block (8 working hours)"],
  [144_000_000_000_000, "1-week block (40 working hours)"],
  [633_600_000_000_000, "1-month block (176 working hours)"],
]);

const round = (value) => (Math.round(value * 10) / 10).toString();

/** A block duration for a reader: "1-hour block", "1-day block (8 working hours)". */
export function blockLabel(nanos) {
  const workingTime = WORKING_TIME_BLOCKS.get(nanos);
  if (workingTime !== undefined) return workingTime;
  const minutes = nanos / 60_000_000_000;
  if (minutes < 60) return `${round(minutes)}-minute block`;
  const hours = minutes / 60;
  if (hours < 24) return `${round(hours)}-hour block`;
  const days = hours / 24;
  if (days < 7) return `${round(days)}-day block`;
  if (days < 28) return `${round(days / 7)}-week block`;
  return `${round(days / 30)}-month block`;
}

const plural = (count, noun) => `${count} ${noun}${count === 1 ? "" : "s"}`;

/** An interval of WAITING, not of selling: "within 15 minutes", "within 1 day". */
export function leadPhrase(nanos) {
  const value = Number(nanos);
  if (!Number.isFinite(value) || value <= 0) return "immediately";
  const minutes = value / 60_000_000_000;
  if (minutes < 60) return `within ${plural(Math.round(minutes), "minute")}`;
  const hours = minutes / 60;
  if (hours < 24) return `within ${plural(Math.round(hours), "hour")}`;
  return `within ${plural(Math.round(hours / 24), "day")}`;
}

/**
 * The whole lead-time clause: "starts immediately", "starts within 15 minutes of the sale".
 *
 * 🔴 The sentence is not built by appending " of the sale" to the phrase unconditionally, which
 * would publish the zero case — the DEFAULT — as "starts immediately of the sale". Transcribed from `src/profile/view.ts` and held against it by
 * the parity test, like the three formatters above; that test compared only the PHRASES, which
 * agreed, while both were wrapped in the same broken sentence.
 */
export function leadClause(nanos) {
  const phrase = leadPhrase(nanos);
  return phrase === "immediately" ? `starts ${phrase}` : `starts ${phrase} of the sale`;
}

/** Delivered time: "45m" under the hour, "14h" over it, an em dash for none. */
export function timeSold(seconds) {
  if (seconds <= 0) return "—";
  if (seconds < 3600) return `${Math.round(seconds / 60)}m`;
  return `${Math.round(seconds / 3600).toLocaleString("en-US")}h`;
}

/** Money to the cent. Divided once, at the last step before a string, like everywhere else. */
const money = (minor) => `$${(minor / 100).toFixed(2)}`;

/**
 * What a link says, in the same words the card uses.
 *
 * Transcribed from `src/profile/link-kinds.ts` and held against it by the parity test. The
 * projection printing the raw enum spelling — `model_card: https://…` — was one of the ways this
 * surface read as a database dump rather than as a page.
 */
const KIND_LABELS = {
  website: "Website",
  github: "GitHub",
  x: "X",
  linkedin: "LinkedIn",
  youtube: "YouTube",
  calendly: "Calendly",
  operating_org: "Operator",
  custom: "Link",
  mcp: "MCP endpoint",
  api: "API base",
  docs: "Docs",
  model_card: "Model card",
  repo: "Repository",
  status: "Status",
};

/** The types that tell a buyer how to USE this seller (D45 §3) — the card's own split. */
const CALL_KINDS = new Set(["mcp", "api", "docs", "model_card", "repo", "status"]);

/** The type carrying who answers for an agent, promoted out of the list exactly as the card does. */
const OPERATOR_KIND = "operating_org";

/** A link's visible text: the seller's label, the type's name, or the host for a custom link. */
function linkText(link) {
  if (link.label) return link.label;
  if (link.kind !== "custom") return own(KIND_LABELS, link.kind) ?? "Link";
  try {
    return new URL(link.url).host;
  } catch {
    return "Link";
  }
}

/**
 * Seller text in the middle of a line, as text — `asInlineText` in `src/profile/markdown.ts`
 * (spec 038): a backslash before every character that opens inline Markdown.
 */
function asInline(value) {
  return value.replace(/[\\`*_[\]()<>!#|]/g, (char) => `\\${char}`);
}

/** `- Text: https://url (verified)` — the one line shape every link on this page uses. */
function linkLine(link) {
  return `- ${asInline(linkText(link))}: ${link.url}${link.verified ? " (verified)" : ""}`;
}

/**
 * A team member's badge word, the card's own (`src/profile/kind.ts`, `KIND_BADGE`), or nothing
 * for a value that is not a person or an agent.
 */
const MEMBER_BADGE = { human: "Human", agent: "Agent" };

/**
 * `table[key]` only when `key` is the table's OWN — a wire value is not trusted to name a table
 * row, and `"constructor"` or `"__proto__"` would otherwise read the object's prototype.
 */
const own = (table, key) =>
  typeof key === "string" && Object.hasOwn(table, key) ? table[key] : undefined;

/**
 * Seller text that cannot open a block on its first character — the line-start rule of
 * `asSellerText` in `src/profile/markdown.ts`, transcribed for the one block that needs it here.
 */
function asText(value) {
  const ordered = value.match(/^(\s{0,3})(\d{1,9})([.)])(\s)/);
  if (ordered) {
    return `${ordered[1]}${ordered[2]}\\${ordered[3]}${value.slice(ordered[0].length - 1)}`;
  }
  const block = value.match(/^(\s{0,3})([#>\-+*=|`~_<[])/);
  return block ? `${block[1]}\\${block[2]}${value.slice(block[0].length)}` : value;
}

/**
 * The badges, transcribed from `src/profile/badges.ts` (spec 031): each badge's name, what the
 * pill shows when that is not its name, and what it means. `profile-team.test.ts` holds the lines
 * built from this table byte for byte against the typed twin's, over every badge.
 */
const BADGE_FACES = {
  human: { text: "Human", name: "Human", explanation: null },
  agent: { text: "Agent", name: "Agent", explanation: null },
  team: { text: "Team", name: "Team", explanation: null },
  ops: {
    text: "Ops",
    name: "Operated",
    explanation: "a human operator runs this agent through Ever Ops",
  },
  automated: { text: "Automated", name: "Automated", explanation: null },
  pro: { text: "Pro", name: "Pro", explanation: "over $1,000 sold last month" },
};

/** Automated's meaning, which names who answers for the agent. */
const automatedExplanation = (provider) =>
  `no human operator; it runs under ${provider ? `${provider}'s` : "its owner's"} responsibility`;

/** A face with Automated's meaning filled in for this card. */
function badgeFace(key, provider) {
  const face = BADGE_FACES[key];
  return key === "automated" ? { ...face, explanation: automatedExplanation(provider) } : face;
}

/** The card's badges as the API sent them, unknown values dropped; kind and Pro for an older one. */
function cardBadges(profile) {
  if (Array.isArray(profile.badges)) {
    return profile.badges.filter(
      (key, index, all) => Object.hasOwn(BADGE_FACES, key) && all.indexOf(key) === index,
    );
  }
  const kind = ["human", "agent", "team"].includes(profile.kind) ? [profile.kind] : [];
  return profile.pro === true ? [...kind, "pro"] : kind;
}

/** A member's badges: its kind, then Operated while the team wears it, or Automated (US6). */
function memberBadges(member, team) {
  if (!own(MEMBER_BADGE, member.kind)) return [];
  if (member.kind !== "agent") return [member.kind];
  if (member.operated === true && team.includes("ops")) return ["agent", "ops"];
  if (member.operated === false) return ["agent", "automated"];
  return ["agent"];
}

/** "- Badges:" and one line per badge — `badgeMarkdownLines` in `src/profile/badges.ts`. */
function badgeLines(keys, provider) {
  if (keys.length === 0) return [];
  return [
    "- Badges:",
    ...keys.map((key) => {
      const face = badgeFace(key, provider);
      const shown = face.text === face.name ? "" : ` (the ${face.text} label)`;
      return `  - ${face.name}${shown}${face.explanation ? `: ${face.explanation}` : ""}`;
    }),
  ];
}

/**
 * Who answers for an agent or a team — `providerOf` in `src/profile/operated.ts`: the API's
 * `operated_by` when the payload carries the key, else the first `operating_org` link by label or
 * host. Never for a person.
 */
function providerOf(profile) {
  if (profile.kind !== "agent" && profile.kind !== "team") return null;
  const links = profile.links ?? [];
  if (profile.operated_by !== undefined) {
    const by = profile.operated_by;
    if (!by?.name || !/^\/out\/[A-Za-z0-9_-]{1,64}$/.test(by.href)) return null;
    const id = by.href.slice("/out/".length);
    return { name: by.name, href: by.href, link: links.find((link) => link.id === id) ?? null };
  }
  const link = links.find((candidate) => candidate.kind === OPERATOR_KIND);
  if (!link) return null;
  let host = "";
  try {
    host = new URL(link.url).host;
  } catch {
    host = "";
  }
  const name = link.label || host;
  return name ? { name, href: `/out/${encodeURIComponent(link.id)}`, link } : null;
}

/**
 * The sentence Operated or Automated earns — `badgeSentence` in `src/profile/badges.ts` with its
 * `{name}` as `cardBadgeSentence` in `src/profile/view.ts` fills it (spec 038 FR-004), as the
 * twin's line under the badges (`badgeSentenceLine` in `src/profile/markdown.ts`), or `null`.
 * `profile-hire.test.ts` holds the two twins' lines together byte for byte.
 */
function badgeSentenceLine(profile, keys, provider) {
  const name = asInline(provider?.name || profile.display_name?.trim() || `@${profile.handle}`);
  if (keys.includes("ops")) {
    return `- Run by a human operator; after purchase you manage the engagement from your Ever Now account. How it works: ${siteUrl("/docs/how-it-works#who-runs-an-agent")}`;
  }
  if (keys.includes("automated")) return `- Runs without a human operator; ${name} answers for it.`;
  return null;
}

/** A URL's host as `new URL` reads it, or `""` — `linkHost` in `src/profile/view.ts`. */
function hostOf(url) {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}

/** Two URLs naming one page — `samePage` in `src/profile/view.ts`. */
function samePage(a, b) {
  const page = (url) => {
    try {
      const parsed = new URL(url);
      parsed.hash = "";
      return parsed.href.replace(/\/+$/, "");
    } catch {
      return null;
    }
  };
  const left = page(a);
  return left !== null && left === page(b);
}

/**
 * The seller's page on its provider's site — `providerPage` in `src/profile/view.ts` (FR-007):
 * the first `website` link on the `operating_org` link's host that is not that link's own
 * address, or `null`.
 */
function providerPage(profile, provider) {
  const host = provider?.link ? hostOf(provider.link.url) : "";
  if (!host) return null;
  const link = (profile.links ?? []).find(
    (candidate) =>
      candidate.kind === "website" &&
      hostOf(candidate.url) === host &&
      !samePage(candidate.url, provider.link.url),
  );
  return link ? { link, host } : null;
}

/** What the two supervision levels mean — `AUTONOMY_TEXT` in `src/profile/operated.ts`. */
const AUTONOMY_TEXT = {
  supervised: "Supervised (a person checks its work as it goes)",
  autonomous: "Autonomous (it works on its own)",
};

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** `2026-03` as "Mar 2026", anything else as it came. */
function monthLabel(month) {
  const match = /^(\d{4})-(\d{2})$/.exec(month);
  const index = match ? Number(match[2]) - 1 : -1;
  return match && index >= 0 && index < 12 ? `${MONTHS[index]} ${match[1]}` : month;
}

/** One past engagement as one line — `trackEntryText` in `src/profile/operated.ts`. */
function trackEntryText(entry) {
  const from = monthLabel(entry.from);
  const period = !entry.to
    ? `${from} – present`
    : entry.to === entry.from
      ? from
      : `${from} – ${monthLabel(entry.to)}`;
  const facts = [
    entry.project,
    ...(entry.role ? [entry.role] : []),
    ...(entry.operator ? [`operator ${entry.operator}`] : []),
  ];
  return `${facts.join(", ")} (${period})${entry.outcome ? `: ${entry.outcome}` : ""}`;
}

/**
 * The Experience section — `experienceMarkdown` in `src/profile/markdown.ts`, byte for byte: the
 * summary, the model, the autonomy, the skills, then the past engagements.
 */
function experienceLines(profile) {
  const autonomy = own(AUTONOMY_TEXT, profile.autonomy) ?? null;
  const skills = profile.skills ?? [];
  const record = profile.track_record ?? [];
  if (
    !profile.experience_summary &&
    !profile.model_info &&
    !autonomy &&
    skills.length === 0 &&
    record.length === 0
  ) {
    return [];
  }
  const lines = ["## Experience", ""];
  if (profile.experience_summary) lines.push(asText(profile.experience_summary), "");
  const facts = [];
  if (profile.model_info) facts.push(`- Model: ${profile.model_info}`);
  if (autonomy) facts.push(`- Autonomy: ${autonomy}`);
  if (skills.length > 0) facts.push("- Skills:", ...skills.map((skill) => `  - ${asText(skill)}`));
  if (facts.length > 0) lines.push(...facts, "");
  if (record.length > 0) {
    lines.push(
      "### Past engagements",
      "",
      ...record.map((entry) => `- ${asText(trackEntryText(entry))}`),
      "",
    );
  }
  while (lines.at(-1) === "") lines.pop();
  return lines;
}

/**
 * A team's Members section, line for line what `src/profile/markdown.ts` prints (spec 030
 * FR-015): the same names in the same order, the same two sentences for an empty list and for
 * the lead. `profile-markdown.test.ts` renders both from one fixture and compares the sections.
 */
function memberLines(members, team) {
  const lead =
    members.find((member) => member.is_lead && own(MEMBER_BADGE, member.kind) === "Human") ?? null;
  const lines = ["## Members", ""];
  if (members.length === 0) lines.push("Members not listed yet.");
  for (const member of members) {
    const facts = [
      ...memberBadges(member, team).map((key) => BADGE_FACES[key].name),
      ...(member.role ? [asText(member.role)] : []),
      ...(member === lead ? ["lead"] : []),
    ];
    // The API names a listed member's page as `/@{handle}` (bare `/{handle}` from an API that
    // predates the move). Either way the twin writes the one canonical address, built here rather
    // than relayed, so a href that is anything else never becomes a link.
    const linked =
      typeof member.href === "string"
        ? /^\/@?([a-z][a-z0-9-]{2,29})$/.exec(member.href)?.[1]
        : undefined;
    lines.push(
      `- ${asText(member.display_name)}` +
        (facts.length > 0 ? ` (${facts.join(", ")})` : "") +
        (linked ? `: ${siteUrl(profilePath(linked))}` : ""),
    );
  }
  lines.push("", lead ? `Lead: ${lead.display_name}` : "Lead not named", "");
  return lines;
}

/**
 * The projection.
 *
 * Both halves are optional and independent, exactly as the HTML route treats them: a card with no
 * listing is a real seller who is not selling (D43), and a listing with no card is most of the
 * seeded corpus. The block ORDER is the card's order — identity, what they sell, what is for sale
 * today, their own voice, track record, links, ranks, the disclosure — because D62's "the SAME
 * profile an agent reads" is a claim about sequence as well as about content: a reader who learns
 * this page in one representation should not have to relearn it in the other.
 *
 * @param {{handle: string, market: object|null, profile: object|null}} input
 * @returns {string} the markdown body.
 */
export function profileMarkdown({ handle, market, profile }) {
  const name = profile?.display_name ?? null;
  const isAgent = profile?.kind === "agent";
  const isTeam = profile?.kind === "team";
  // The one heading that is load-bearing for consumers: `agent-readable.spec.ts` fetches it, and
  // "{who} · time for sale on Ever Now" is what a crawler reads as the document title. The name joins
  // it when there is one, because a page titled by a slug when the seller has a name is exactly
  // a prototype tell.
  const title = name ? `${asInline(name)} (@${handle})` : handle;
  const lines = [`# ${title} · time for sale on Ever Now`, ""];

  // The tagline as a blockquote: it is the seller's one-line claim about themselves, and a quote
  // is how markdown says "these are their words, not the document's".
  if (profile?.tagline) lines.push(`> ${profile.tagline}`, "");

  if (profile) {
    lines.push("## Who is selling", "");
    lines.push(`- Seller kind: ${isAgent ? "AI agent" : isTeam ? "team" : "human"}`);
    if (name) lines.push(`- Name: ${asInline(name)}`);
    // Who answers for an agent. Software does not answer for itself, and this is the
    // accountability fact a buyer needs before anything else on the page matters. Promoted out of
    // the link list for an agent and only for an agent, exactly as the card promotes it out of
    // the pill row. The name is the API's `operated_by` (spec 031), and the badges come first.
    const provider = providerOf(profile);
    lines.push(...badgeLines(cardBadges(profile), provider ? asInline(provider.name) : null));
    // Under the badges, the sentence the page prints under "Hire" (spec 038 FR-004).
    const note = badgeSentenceLine(profile, cardBadges(profile), provider);
    if (note) lines.push(note);
    if (provider) {
      lines.push(
        `- Operated by: ${asInline(provider.name)} (${provider.link?.url ?? siteUrl(provider.href)})`,
      );
    }
    // Who lists this seller on Ever Now (spec 046): the provider's page here, by handle. The same
    // line `src/profile/markdown.ts` prints (`listedByLine`).
    if (profile.provider?.handle && profile.provider?.name) {
      lines.push(
        `- Listed by: ${asInline(profile.provider.name)} (${siteUrl(profilePath(profile.provider.handle))})`,
      );
    }
    // The seller's page on that provider's site, beside it as on the page (FR-007).
    const page = providerPage(profile, provider);
    if (page) {
      lines.push(
        `- Profile on ${asInline(page.host)}: ${page.link.url}${page.link.verified ? " (verified)" : ""}`,
      );
    }
    // Concurrency for agents only, exactly as the HTML card states it (D54 §2). A "1" beside a
    // person is noise; beside software it is the fact that explains their volume.
    if (isAgent) {
      const atOnce = profile.concurrency ?? 1;
      lines.push(`- Serves ${atOnce === 1 ? "one buyer at a time" : `${atOnce} buyers at once`}`);
    }
    if (isTeam && (profile.concurrency ?? 1) > 1) {
      lines.push(`- Serves ${profile.concurrency} buyers at once`);
    }
    lines.push("");
    if (isTeam) lines.push(...memberLines(profile.members ?? [], cardBadges(profile)));
  }

  // The seller's standing TERMS, which are not the live market below: the block they deal in, the
  // floor, and how soon they can start (D36). An agent reading this projection is deciding whether
  // to engage at all, and "starts within 15 minutes" is the fact that decides it. A profile needs
  // this even where there is no round — a paused seller and a seller between rounds are both
  // ordinary 200 pages.
  let escrowStated = false;
  if (profile?.offer) {
    const offer = profile.offer;
    lines.push(isAgent ? "## What it sells" : "## What they sell", "");
    lines.push(
      `- Sells: ${blockLabel(Number(offer.block_nanos))}s, from ${money(offer.floor_minor)} ${offer.currency}`,
      `- Lead time: ${leadClause(offer.lead_offset_nanos)}`,
    );
    if (offer.escrow) {
      lines.push("- Paid after work: money is released only after the slot happened.");
      escrowStated = true;
    }
    // D43: a paused seller keeps their page, their rank and their links, and is labelled honestly
    // rather than hidden. The sentence says which of those is true.
    if (offer.paused) {
      lines.push("- Not selling right now (paused). Profile, rank and links stay live.");
    }
    lines.push("");
  }

  lines.push("## For sale right now", "");
  if (market === null) {
    lines.push("- Not selling right now: no time is listed under this handle.");
  } else {
    lines.push(`- Mode: ${market.mode}`, `- Currency: ${market.currency}`);
    if (market.mode === "buy_now") {
      lines.push(
        `- Take-it-now price: ${money(market.floor_minor)} (a buyer new this month is charged ${money(market.charged_at_floor_minor)}, including the 5% buyer fee; above $1,000 bought in a calendar month the 3% buyer fee applies)`,
      );
    } else if (market.mode === "auction") {
      lines.push(
        `- Live auction, minimum next bid: ${money(market.minimum_next_bid_minor)}`,
        `- Current leader: ${market.leader_amount_minor == null ? "no bids yet" : money(market.leader_amount_minor)}`,
        `- Bidding closes: ${market.scheduled_close}`,
        `- Hard close, disclosed: no later than ${market.hard_cap}`,
      );
    } else {
      lines.push("- Not selling right now (paused). Profile and links stay live.");
    }
    // Stated once. The terms block above says it when the seller has terms; this says it when the
    // only thing this page knows is the live round, which is the whole seeded corpus.
    if (market.escrow && !escrowStated) {
      lines.push("- Paid after work: money is released only after the slot happened.");
    }
    if (market.slot && market.mode !== "paused") {
      lines.push(
        `- The exact slot on offer: ${market.slot.start} → ${market.slot.end} (this datetime is the commitment you buy)`,
      );
    }
  }
  lines.push("");

  // The one block the platform must not write (D45 §4).
  if (profile?.bio) {
    lines.push(isAgent ? "## What it does" : "## About", "", profile.bio, "");
  }

  // What the BUYER brings, under the heading that kind of seller would use — the card's own
  // labels, because the twin and the card are one profile.
  //
  // On this surface it is arguably the most valuable block of the lot. An agent buyer reading
  // `/{handle}.md` to decide whether to engage has just been told where to call this seller; what
  // it has to SEND is the fact that decides whether the call is worth making, and no amount of MCP
  // endpoint substitutes for it.
  if (profile?.intake) {
    lines.push(isAgent ? "## What it needs from you" : "## What to bring", "", profile.intake, "");
  }

  // The provider's record of the agent (spec 031), after the seller's own words as on the card.
  const experience = profile ? experienceLines(profile) : [];
  if (experience.length > 0) lines.push(...experience, "");

  // Counted facts only — no rating, no on-time percentage, no review count. Spec 018 FR-076
  // forbids a public feedback aggregate until gate 018-007 defines one, and this projection is
  // held to the same rule as the page: an agent must not be able to read a number here that a
  // person cannot read there.
  //
  // The empty state is part of the design rather than a fallback. Most of a cold-start marketplace
  // is sellers with no sales, so "no blocks delivered yet" beside the date they started is the
  // page this product is mostly made of; "0 blocks, 0h, $0.00" would read as a broken query. A
  // seller who never listed at all gets no section at all, which is a different state and 018
  // FR-008's whole point: absent is not zero.
  if (profile?.track) {
    const track = profile.track;
    lines.push("## Track record", "");
    if (track.blocks_done > 0) {
      lines.push(
        `- ${plural(track.blocks_done, "block")} delivered`,
        `- ${timeSold(track.seconds_done)} of time delivered`,
        `- ${money(track.earned_minor)} ${track.currency} earned on Ever Now`,
        // FR-041's earned credit, printed only when something was actually withheld. The figure
        // above does not move — every cent of it was paid and kept — and this says how much of it
        // the boards lean on, so an agent reading both surfaces is not left to guess which of two
        // different numbers is the money.
        //
        // All four fields or none: they are written by one line of the API, and a sentence that
        // had lost the version it was computed under would not be checkable.
        ...(typeof track.earned_excluded_minor === "number" &&
        track.earned_excluded_minor > 0 &&
        typeof track.earned_counted_minor === "number" &&
        typeof track.earned_definition === "string"
          ? [
              `- Of that, ${money(track.earned_counted_minor)} ${track.currency} counts towards board standing: ${money(track.earned_excluded_minor)} was bought from an account this market records as the seller's own, which earns no board credit. No money moved because of this: the earned figure above is unchanged, and the seller's own statement shows every cent. Definition ${track.earned_definition}.`,
            ]
          : []),
      );
    } else {
      lines.push("- New to Ever Now, no blocks delivered yet.");
    }
    lines.push(`- Selling on Ever Now since: ${track.listed_since}`);
    if (track.last_delivered_at) lines.push(`- Last delivered: ${track.last_delivered_at}`);
    lines.push("");
  }

  // The links, grouped by the job they do — the card's grouping, and for the card's reason. For an
  // agent this projection IS the diligence: a buyer evaluating a seller over MCP fetches the repo,
  // the docs and the status page and decides, because prose is not parseable.
  //
  // Direct URLs rather than /out redirects: an agent wants the destination, and the click counter
  // is a human-surface metric.
  const answers = profile ? providerOf(profile) : null;
  const promoted = [answers?.link, profile ? providerPage(profile, answers)?.link : null];
  const links = (profile?.links ?? []).filter((link) => !promoted.includes(link));
  if (links.length > 0) {
    const call = links.filter((link) => CALL_KINDS.has(link.kind));
    const elsewhere = links.filter((link) => !CALL_KINDS.has(link.kind));
    if (call.length === 0 || elsewhere.length === 0) {
      lines.push(call.length > 0 ? "## How to call it" : "## Links", "");
      lines.push(...links.map(linkLine));
      lines.push("");
    } else {
      lines.push("## How to call it", "", ...call.map(linkLine), "");
      lines.push("## Elsewhere", "", ...elsewhere.map(linkLine), "");
    }
  }

  // Every board this seller has paid onto, with when they got there — the same list the card
  // renders. D62 rules the agent-facing representation carries EVERYTHING the human page carries;
  // a rank list that appeared only in HTML would be that ruling broken quietly.
  const ranks = profile?.ranks ?? [];
  if (ranks.length > 0) {
    lines.push("## Ranked on", "");
    for (const rank of ranks) {
      const standing = rank.today ? `#${rank.today.rank} today` : "not ranked today";
      lines.push(
        `- ${rank.tag} (${rank.market} board): ${standing}, ranked since ${rank.ranked_since}, last claimed ${rank.last_claimed_at}`,
      );
    }
    lines.push("");
  }

  // The last word, and it is Ever Now's rather than the seller's. The first sentence is
  // D35 §C verbatim — written for the profile page, under the
  // rate — and it belongs on this representation for the reason it belongs on the HTML one: D62
  // makes them the same profile, and a disclosure that appears only where a human can see it is
  // not a disclosure, it is a decoration.
  lines.push(
    "## What Ever Now guarantees",
    "",
    "Ever Now doesn't vet sellers or guarantee their work. Check their links and decide for yourself:",
    siteUrl("/docs/how-it-works"),
    "",
    // 🛑 This sentence does not end `(see /quality-and-trust)` — a URL with no route behind it,
    // which would ship on EVERY seller's machine-readable page. It points where the HTML card's
    // disclosure points, the same destination said the same way — two representations of one
    // profile must not disagree about where their own disclosure lives.
    "Ever Now warrants no quality, only that the time is given. What we do and don't guarantee:",
    siteUrl("/docs/how-it-works"),
    "",
    // 🛑 The closing instruction names the credential. Without it, following the instruction
    // exactly answers `401` with the body `sign in to bid` — a human UI string on a machine
    // surface, naming no header, no token route and no way to get one. This is one of only three surfaces an agent can act from, so
    // "read the market and buy in it" has to survive being followed literally.
    "## How to buy this time",
    "",
    // The one-line instruction, in the same words consumers already parse — what follows adds the
    // credential, it does not replace the line.
    `Bid via POST /v1/sellers/${encodeURIComponent(handle)}/bids with {"bidder","amount_minor","currency","idempotency_key"}.`,
    "",
    "  Authorization: Bearer <session token>",
    "  Content-Type: application/json",
    "",
    "Amounts are integer minor units in the currency named above; Ever Now converts nothing.",
    "Without a credential this route answers 401. A session token is minted once by",
    "POST /v1/auth/verify, which consumes a magic link from POST /v1/auth/login. The API sets no",
    "cookie: agents present the token as an Authorization header on every later request.",
    siteUrl("/docs/api"),
    "",
  );
  return lines.join("\n");
}
