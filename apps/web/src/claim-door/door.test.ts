// SPDX-License-Identifier: Apache-2.0
/**
 * The claim door (`src/claim-door/door.ts`), and the rule that stops it being bypassed.
 *
 * Two halves, and the second is the one that would have caught the defect this module was written
 * for. The first pins the helpers: which address a door leads to, and under which parameter names,
 * for each of the two deployment postures. The second reads the ROUTE SOURCES and asserts that no
 * claim door writes those answers out as a literal — which is exactly what `/sell`, `/sell/tags`
 * and `/tag/{slug}` were doing while the home board's identical widget computed them, so on a
 * checkout deployment a signed-out buyer checked out and a signed-out seller met a 401.
 *
 * A source-shaped assertion is a blunt instrument and it is used here deliberately, because the
 * failure it guards is invisible to every other level: the divergence renders correctly, types
 * correctly, and is only wrong relative to a posture the default e2e stack does not have. It is
 * written with the control an absence assertion needs — the same scan must also FIND the doors it
 * is judging, so a renamed file or a moved block turns this red rather than quietly vacuous.
 */
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import {
  claimAction,
  claimDoorCopy,
  claimField,
  claimHref,
  MINT_FIELD,
  mintDoorCopy,
} from "./door";

const ELEMENT = { element: true } as const;
const DIRECT = { element: false } as const;

describe("claimAction", () => {
  it("sends a claim to the checkout where a rail is installed", () => {
    expect(claimAction(ELEMENT)).toBe("/claim");
  });

  it("sends it to the dashboard's rank panel where payment is taken the direct way", () => {
    expect(claimAction(DIRECT)).toBe("/dashboard");
  });

  /**
   * The unresolved case, which is a real one: `createAsync` hands `undefined` until the query
   * settles. It must read as the DIRECT door, because `/dashboard` exists on every deployment
   * while `/claim` answers 503 where no rail is installed — briefly conservative costs a step,
   * briefly optimistic costs an error page.
   */
  it("treats an unresolved posture as the direct door, never as the checkout", () => {
    expect(claimAction(undefined)).toBe("/dashboard");
  });
});

describe("claimField", () => {
  /**
   * The names travel WITH the address. `/claim` reads `tag`/`amount`/`market` (`claimPrefill`,
   * `~/checkout/view`); the dashboard reads `claim_tag`/`claim_amount`/`claim_market`, because its
   * form shares a page with four others. Handing one door the other's names is not an error
   * anywhere — the receiving form simply renders empty and the visitor retypes what they had
   * already decided on, which is the failure mode this pairing exists to make impossible.
   */
  it("names a checkout field after the thing itself", () => {
    expect(claimField(ELEMENT, "tag")).toBe("tag");
    expect(claimField(ELEMENT, "amount")).toBe("amount");
    expect(claimField(ELEMENT, "market")).toBe("market");
  });

  it("prefixes a dashboard field, because that form shares its page", () => {
    expect(claimField(DIRECT, "tag")).toBe("claim_tag");
    expect(claimField(DIRECT, "amount")).toBe("claim_amount");
    expect(claimField(DIRECT, "market")).toBe("claim_market");
  });

  it("prefixes while the posture is unresolved, matching the door it pairs with", () => {
    expect(claimField(undefined, "tag")).toBe("claim_tag");
  });
});

describe("MINT_FIELD", () => {
  /**
   * The one name that does NOT change with the door, and the test exists to say that is a fact
   * about both receivers rather than a shortcut. `claimPrefill` reads a bare `tag`; the dashboard
   * reads a bare `tag` too, through the `props.prefill` arm that exists for this hand-off.
   */
  it("is the bare tag, which is what both doors read a minted tag under", () => {
    expect(MINT_FIELD).toBe("tag");
  });
});

describe("claimHref", () => {
  it("carries the tag to the checkout under the checkout's name", () => {
    expect(claimHref(ELEMENT, "rust")).toBe("/claim?tag=rust");
  });

  it("carries it to the dashboard under the dashboard's name", () => {
    expect(claimHref(DIRECT, "rust")).toBe("/dashboard?claim_tag=rust");
  });

  /**
   * A tag is a slug, but the board serves whatever the URL held — and a door that pasted it in
   * raw would break the query string on the first tag with an ampersand in it.
   */
  it("encodes the slug on both doors", () => {
    expect(claimHref(ELEMENT, "a b&c")).toBe("/claim?tag=a%20b%26c");
    expect(claimHref(DIRECT, "a b&c")).toBe("/dashboard?claim_tag=a%20b%26c");
  });

  /**
   * A door on the Agents or Teams board opens a claim on that board (spec 032), under the name
   * each form reads it by and in the API's word. The Humans door — the forms' default — stays
   * exactly the URL it always was, which is the control: nothing was added to every door.
   */
  it("carries the board when it is not the Humans board", () => {
    expect(claimHref(ELEMENT, "rust", "team")).toBe("/claim?tag=rust&market=team");
    expect(claimHref(DIRECT, "rust", "team")).toBe("/dashboard?claim_tag=rust&claim_market=team");
    expect(claimHref(DIRECT, "rust", "agent")).toBe("/dashboard?claim_tag=rust&claim_market=agent");
    expect(claimHref(ELEMENT, "rust", "human")).toBe(claimHref(ELEMENT, "rust"));
    expect(claimHref(DIRECT, "rust", "human")).toBe("/dashboard?claim_tag=rust");
  });
});

describe("the copy beside a door", () => {
  /**
   * The sentence and the address are one decision. Under a checkout the page must NOT say a
   * seller will be asked to sign in, because they will not be — paying is what creates the
   * account — and saying so was the 401 written down as a feature.
   */
  it("stops promising a sign-in step on a deployment that has none", () => {
    expect(claimDoorCopy(ELEMENT)).not.toMatch(/sign(ed)? in/i);
    expect(mintDoorCopy(ELEMENT)).not.toMatch(/sign(ed)? in/i);
  });

  it("still describes the sign-in door where that is genuinely what happens", () => {
    expect(claimDoorCopy(DIRECT)).toMatch(/signed in/i);
    expect(mintDoorCopy(DIRECT)).toMatch(/sign in/i);
  });

  it("says payment creates the account only where a stranger can actually pay", () => {
    expect(claimDoorCopy(ELEMENT)).toMatch(/paying is what creates/i);
    expect(claimDoorCopy(DIRECT)).not.toMatch(/paying is what creates/i);
  });
});

/**
 * Every claim door in the product goes through this module.
 *
 * The five that did not are named individually rather than globbed, because the point is not "no
 * file matches a pattern" — it is "THESE surfaces, the ones a seller actually meets, ask the same
 * question the buyer's surface asks". A glob would go quietly green the day one of them is
 * renamed, which is the failure mode that lets a divergence live.
 */
const ROUTES = path.join(path.dirname(fileURLToPath(import.meta.url)), "..", "routes");

/** The surfaces that render a claim door, and how many doors each one owns. */
const DOOR_FILES: readonly { readonly file: string; readonly doors: number }[] = [
  // The buyer's: the home board's claim widget.
  { file: "index.tsx", doors: 1 },
  // The seller explainer: "Claim your rank" and "Start a new tag".
  { file: path.join("sell", "index.tsx"), doors: 2 },
  // The seller's tag index, which owns five: the mint block that leads the page, the "Add" door
  // on each of your own standings, the two arms of the per-row door in the `You` column — a row
  // you hold and a row you do not are the same destination said in two vocabularies, and they are
  // two call sites because they are two pieces of markup — and the starter-tag
  // list, where each of D100's thirty is a link into the same door with its tag filled in.
  //
  // The fifth is one call site rendering thirty links, and that is the point of counting CALLS
  // rather than anchors: this test is asking how many places compose a destination, because each
  // one is a place that could compose it wrongly.
  //
  // None of them lives in `routes/tags.tsx`, the buyer's page, so `tags.tsx` is deliberately
  // absent from this list — and the test below keeps that absence honest rather than leaving it
  // to this comment.
  { file: path.join("sell", "tags.tsx"), doors: 5 },
  // A tag board's sell-side link, on both the claimed and the unclaimed branch. Rows show their
  // details always, so there is no "Claim a rank on this tag" link inside a See details
  // expansion: the page's own door above the boards is the one way in.
  { file: path.join("tag", "[slug].tsx"), doors: 2 },
];

/**
 * A hardcoded door, in the two shapes the defect actually took: a form whose action names a claim
 * destination outright, and a link whose href writes the dashboard's prefill parameter out by
 * hand. Both are legal, both render, and both are wrong on exactly one of the two postures.
 */
const HARDCODED = [
  /action="\/(dashboard|claim)"/,
  /href={?`?\/dashboard\?claim_tag=/,
  /href={?`?\/claim\?tag=/,
];

/**
 * The buyer's tag index owns no door, and this is why the line above may drop it from the list.
 *
 * `/tags` and `/sell/tags` render one component, and `routes/tags.tsx` holds no mint block, so
 * that file is not on the list — and a list that does not name a file does not watch it. So the
 * property is asserted directly: the buyer's index does not import the door module and does not
 * compute a door — and the control is the same scan reading a file it can prove it found, since
 * "contains no door" is satisfied by a path that does not exist.
 *
 * If a door is ever wanted on `/tags` — a buyer is not offered one today —
 * this test is the deliberate step: delete it, and add the file to `DOOR_FILES`.
 */
describe("the buyer's tag index", () => {
  it("carries no claim door of its own", () => {
    const source = readFileSync(path.join(ROUTES, "tags.tsx"), "utf8");
    // The control: this is the file it is supposed to be, not an empty read.
    expect(source, "routes/tags.tsx is not the tag index any more").toContain(
      "export function TagsIndex",
    );
    expect(source).not.toContain('from "~/claim-door"');
    expect(source).not.toMatch(/\bclaim(Action|Href)\(/);
  });
});

describe("no claim door hardcodes its destination", () => {
  for (const { file, doors } of DOOR_FILES) {
    it(`${file} asks ~/claim-door instead of writing the address out`, () => {
      const source = readFileSync(path.join(ROUTES, file), "utf8");

      // The CONTROL first. An assertion that a file does not contain something is satisfied by a
      // file that contains nothing at all — a moved block, a renamed route, a bad path — so the
      // scan has to prove it is looking at a page that still owns the doors being judged.
      expect(source, `${file} no longer imports the shared door`).toContain('from "~/claim-door"');
      const asked = source.match(/\bclaim(Action|Href)\(/g)?.length ?? 0;
      expect(asked, `${file} should compute ${doors} door(s), computes ${asked}`).toBe(doors);

      for (const shape of HARDCODED) {
        expect(shape.test(source), `${file} hardcodes a claim door: ${shape}`).toBe(false);
      }
    });
  }
});
