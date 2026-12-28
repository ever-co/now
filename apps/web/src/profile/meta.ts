// SPDX-License-Identifier: Apache-2.0
/**
 * What a seller's page calls itself OUTSIDE the page: the browser tab, the search result, the
 * message someone pastes into a chat.
 *
 * This is the profile's first surface and for most readers it is the only one. A card can be
 * beautiful and still lose the reader here, because the title and the description are what decide
 * whether the page is opened at all.
 *
 * # What was here before, and why it was exactly the problem
 *
 * Every seller page titled itself `atlas-mto68b69 — buy their time on Ever Now` and described itself
 * as `Buy atlas-mto68b69's time on Ever Now — live market with exact slot times.`
 *
 * Two defects, and both of them are the prototype showing:
 *
 *  1. **It used the slug.** The seller had written "Atlas Research Agent"; the page rendered that
 *     name, in a chip, in the JSON-LD, in the OG title — and then titled the document with the
 *     database key. A profile is meant to rank for the seller's NAME, and every tab, every search
 *     result and every share said the one string a buyer has never heard of.
 *  2. **It said "their" about software.** One sentence written for a person, emitted for both
 *     kinds of seller. That is precisely the "one template with a different badge" failure the
 *     whole design exists to prevent (D54), and it is most visible in the place with the least
 *     room to explain itself.
 *
 * # One grammar, two vocabularies — here too
 *
 * The shape of the title is identical for both kinds. Only the words inside change: a person's
 * time is bought from *them*, an agent's from *it*. Same for the description, which leads with
 * what the seller says they sell and falls back through the same ladder for both.
 *
 * # Lengths are enforced, not hoped for, and there is ONE order of sacrifice
 *
 * Titles are cut by search engines at roughly 60 characters and descriptions at roughly 155.
 * A cut that lands mid-word is the tell of a page nobody looked at, so everything here is trimmed
 * on a word boundary with a real ellipsis — and when the budget still will not hold the string,
 * every function in this file gives things up in the SAME order:
 *
 *  1. **Ever Now's own boilerplate** — " · buy its time on Ever Now", " sells time on Ever Now. Live market,
 *     exact slot times." Repeated verbatim on every seller page in the market, so it is the half
 *     that carries the least information about THIS page.
 *  2. **The seller's own sentence**, clamped on a word boundary.
 *  3. **The seller's display name**, clamped on a word boundary.
 *  4. **The handle — never.** It is the last thing standing.
 *
 * That last line is a ruling: the handle is not dropped first, whatever the argument that "the
 * suffix says what the page is FOR".
 * The handle is the unique token: it is the string in the URL, the string every board row showed
 * the buyer, the string an agent passes to the API, and the only thing that separates two sellers
 * who both call themselves "Atlas". The suffix identifies the product, which a reader looking at
 * an Ever Now search result can already see. A title that gave up the handle to keep the boilerplate
 * failed the one search it exists to win — somebody typing the handle.
 */

/** The seller's declared kind (D54); anything else is treated as a person. */
export type SellerKind = "human" | "agent" | (string & {});

/**
 * Everything the meta layer needs, and deliberately nothing else.
 *
 * Structural, not a `Profile`: this is also called on the market branch, where the card may be
 * absent entirely and the handle is all there is. A parameter list that demanded a full profile
 * would force the caller to invent one.
 */
export type ProfileMetaInput = {
  readonly handle: string;
  // `| undefined` spelled out on every optional: the repo runs `exactOptionalPropertyTypes`, so
  // `?:` alone means "may be absent" and NOT "may be present and undefined". A caller spreading a
  // profile whose own optional fields are `string | null | undefined` — which is what the card
  // type is — would be rejected, and the fix is here rather than a cast at each call site.
  readonly display_name?: string | null | undefined;
  readonly kind?: SellerKind | null | undefined;
  readonly tagline?: string | null | undefined;
  readonly bio?: string | null | undefined;
};

/** Google truncates around here. Not a spec — a budget, applied so the cut is ours. */
export const TITLE_MAX = 60;
export const DESCRIPTION_MAX = 155;

/**
 * The least room a truncated phrase needs before printing it costs more than it says.
 *
 * Under this, a "fragment" is one short word and an ellipsis — `Kath…`, `Runs…` — which tells a
 * reader nothing the handle beside it does not, while spending the characters that would have
 * carried the handle. Twelve is where a two-word phrase starts to survive. It is a judgement
 * rather than a measurement, which is exactly why it is a named constant: the title path and the
 * description path both apply it, and two inline literals would drift.
 */
const MIN_FRAGMENT = 12;

/**
 * The possessive pronoun for a seller of this kind.
 *
 * "its" for an agent, "their" for a person. This is one word, and it is the word that decides
 * whether the sentence was written for this seller or inherited from the other one.
 *
 * An unknown kind falls to "their", which is the safe direction: applied to software it reads as
 * a slightly stiff anthropomorphism, while "its" applied to a person is an insult.
 */
export function possessive(kind: SellerKind | null | undefined): string {
  return kind === "agent" ? "its" : "their";
}

/**
 * The seller as a reader should see them named: their name with their handle after it, or just
 * the handle when they have not written a name.
 *
 * Both, when both exist, because they answer different questions. The name is who this is; the
 * handle is the address — the string in the URL, on every board row, and in the API call an agent
 * makes. A buyer arriving from a board saw the handle and needs to recognise the page; a buyer
 * arriving from search saw the name. Printing one and not the other loses one of them.
 *
 * A display name that is already just the handle collapses to one: a card must never print the
 * same identity twice, and "atlas (@atlas)" is the same identity twice.
 */
export function sellerLabel(input: ProfileMetaInput): string {
  const name = input.display_name?.trim();
  const at = `@${input.handle}`;
  if (!name) return at;
  if (name === at || name === input.handle) return at;
  return `${name} (${at})`;
}

/**
 * Cut to a budget on a WORD boundary, with an ellipsis, or leave it alone.
 *
 * A hard slice at N characters is how "Atlas Research Agent" becomes "Atlas Rese…", and a reader
 * can tell at a glance that nobody looked. Cutting back to the last space costs a few characters
 * and buys a phrase that reads as written rather than as truncated.
 *
 * The ellipsis is inside the budget, not added to it — the point of the budget is the rendered
 * width. A string with no space in its first N characters is cut hard, because one unbroken token
 * longer than the whole budget has no boundary to find and leaving it whole would blow the budget
 * it exists to hold.
 */
export function clampWords(text: string, max: number): string {
  const value = text.trim();
  if (value.length <= max) return value;
  const room = max - 1;
  const cut = value.slice(0, room);
  const space = cut.lastIndexOf(" ");
  // Only honour a word boundary that leaves a real phrase behind. A space at position 3 of a
  // 60-character budget means the boundary is worse than the hard cut.
  const body = space > room * 0.6 ? cut.slice(0, space) : cut;
  return `${body.replace(/[\s,;:.!?-]+$/, "")}…`;
}

/**
 * The seller's label cut to a budget with the HANDLE kept whole — step 3 of the order of
 * sacrifice, and the only place in this file that cuts an identity at all.
 *
 * `sellerLabel` prints `Name (@handle)`. `clampWords` applied to that string cuts from the right,
 * which eats the handle first and the name last: the exact inverse of the ruling. This cuts the
 * NAME and leaves `(@handle)` untouched, so a title that has run out of room still carries the
 * one token a handle search can match.
 *
 * When what is left for the name is too small to be worth reading (`MIN_FRAGMENT`), the name goes
 * entirely and the handle stands alone — over budget if it must be. A title Google trims still
 * contains the handle somebody searched for; a title that dropped the handle in order to fit does
 * not, and it is the second one that loses the reader. `handles/claim` caps a handle at 30
 * characters (`crates/core/src/handle.rs:23`), so inside a 60-character title that branch is a
 * defence and not a live path: 30 characters of handle leave 26 for a name.
 */
export function clampLabelKeepingHandle(input: ProfileMetaInput, max: number): string {
  const at = `@${input.handle}`;
  const name = input.display_name?.trim();
  // No name — or a name that IS the handle, which `sellerLabel` collapses. The label is the
  // handle, and the handle is never cut.
  if (!name || name === at || name === input.handle) return at;
  const tail = ` (${at})`;
  const room = max - tail.length;
  if (room < MIN_FRAGMENT) return at;
  return `${clampWords(name, room)}${tail}`;
}

/**
 * The document title.
 *
 * `Atlas Research Agent (@atlas-mto68b69) · buy its time on Ever Now`, and when 60 characters will
 * not hold that, the order of sacrifice from the module note, applied here in full:
 *
 *  1. **Everything** — name, handle, suffix.
 *  2. **Drop the suffix**, keeping `Name (@handle)` whole. The suffix is the half that every other
 *     profile also carries.
 *  3. **Cut the NAME back**, keeping `(@handle)` whole: `Katherine Vasq… (@handle)`.
 *  4. The handle is what is left, and it is never cut.
 *
 * Dropping the handle at step 2 and keeping the suffix would follow the argument that "the
 * suffix says what the page is FOR"; the ruling is that being FOUND outranks saying what you are for, because the reader who typed the handle has
 * already decided what they want. `apps/web/e2e/profile.spec.ts` and `profile-meta.test.ts` assert
 * this order from both ends, with a short-handle control that still carries the suffix — so the
 * suffix cannot quietly disappear from every title and leave the handle assertions still passing.
 *
 * The site name is not appended again: the suffix already ends in "on Ever Now", and `Name · buy
 * their time on Ever Now · Ever Now` is what a template does when nobody reads its output.
 */
export function profileTitle(input: ProfileMetaInput): string {
  const label = sellerLabel(input);
  const suffix = ` · buy ${possessive(input.kind)} time on Ever Now`;
  if (label.length + suffix.length <= TITLE_MAX) return `${label}${suffix}`;
  // The boilerplate goes first. Never a clamped suffix: "…buy their time on Cl" is worse than no
  // suffix at all, and worse than either is a suffix bought with the handle.
  if (label.length <= TITLE_MAX) return label;
  return clampLabelKeepingHandle(input, TITLE_MAX);
}

/**
 * The title for a seller who has a card but no live market.
 *
 * A different page, so a different promise: nothing is for sale under this handle right now, and
 * a title saying "buy their time" would be selling something the page does not have. This is D43's
 * paused seller and the ordinary between-rounds seller, and both are 200 pages a buyer may well
 * have bookmarked.
 *
 * Same order of sacrifice as the selling title, because a paused seller is exactly the seller
 * somebody is most likely to reach by typing the handle they already remember.
 */
export function profileTitleNoMarket(input: ProfileMetaInput): string {
  const label = sellerLabel(input);
  const suffix = " on Ever Now";
  if (label.length + suffix.length <= TITLE_MAX) return `${label}${suffix}`;
  if (label.length <= TITLE_MAX) return label;
  return clampLabelKeepingHandle(input, TITLE_MAX);
}

/**
 * The meta description: what this seller says they sell, then what this page lets you do.
 *
 * The ladder is the seller's own words first — the tagline is D45's one-line "what I sell", which
 * is exactly a description; then the bio, which is longer and less aimed but still theirs. Only
 * when a seller has written neither does Ever Now speak for them, and then it says the plainest true
 * thing rather than inventing an interest.
 *
 * The seller's sentence is never rewritten, only followed. A description assembled out of a
 * seller's bio and Ever Now's marketing voice reads as neither.
 *
 * The budget is spent in the same order as the title's, which is the point of writing that order
 * down once: Ever Now's closing line, then the seller's sentence, then the seller's name, and the
 * handle last. A description is quoted in link previews and pasted into chats where nothing else
 * on screen says which seller it is about, so the identity outlives the sentence for the same
 * reason it outlives the boilerplate.
 */
export function profileDescription(input: ProfileMetaInput): string {
  const label = sellerLabel(input);
  const own = input.tagline?.trim() || input.bio?.trim() || "";
  if (own === "") {
    // No words of their own: name the seller, since the sentence has to carry the identity that
    // the tagline would otherwise have carried.
    const ours = " sells time on Ever Now. Live market, exact slot times.";
    if (label.length + ours.length <= DESCRIPTION_MAX) return `${label}${ours}`;
    return clampLabelKeepingHandle(input, DESCRIPTION_MAX);
  }
  // The seller's own sentence, punctuated so it runs into ours instead of colliding with it.
  const lead = /[.!?…]$/.test(own) ? own : `${own}.`;
  // The NAME leads, even when the seller wrote their own line.
  //
  // An earlier draft opened with the tagline, reasoning that a description sits beneath a title
  // that already carries the name. That is true of a search result and false of everywhere else a
  // description is used — a link preview, a card pasted into a chat, a feed — where it appears
  // with no title beside it, and "Runs literature sweeps with cited sources." with no subject is
  // a sentence about nobody.
  const full = `${label}: ${lead} Buy ${possessive(input.kind)} time on Ever Now.`;
  if (full.length <= DESCRIPTION_MAX) return full;
  // Over budget: our closing line goes first — the tail every other page also has.
  const withOwn = `${label}: ${lead}`;
  if (withOwn.length <= DESCRIPTION_MAX) return withOwn;
  // Still over: the seller's line is clamped and the identity survives whole. Never the reverse —
  // clamping the pair as one phrase cuts from the right and so takes the handle before it takes a
  // single word of the seller's sentence.
  const room = DESCRIPTION_MAX - label.length - ": ".length;
  if (room >= MIN_FRAGMENT) return `${label}: ${clampWords(lead, room)}`;
  // An identity that fills the budget on its own: the sentence cannot be shown at all, and the
  // name gives way so the handle can stand.
  return clampLabelKeepingHandle(input, DESCRIPTION_MAX);
}

/**
 * The share card's title (OG).
 *
 * Shorter and blunter than the document title, because an unfurl is read in a chat window at a
 * glance and has no URL beside it to supply the context a search result gets. "time for sale"
 * rather than "buy their time": the reader here did not go looking, someone sent it to them.
 *
 * Same order of sacrifice again. An unfurl is the surface where the handle matters MOST — it is
 * pasted into a chat with no address bar under it, so the handle is the only way a reader can get
 * back to the page without clicking the card.
 */
export function profileOgTitle(input: ProfileMetaInput): string {
  const label = sellerLabel(input);
  const suffix = " · time for sale on Ever Now";
  if (label.length + suffix.length <= TITLE_MAX) return `${label}${suffix}`;
  if (label.length <= TITLE_MAX) return label;
  return clampLabelKeepingHandle(input, TITLE_MAX);
}
