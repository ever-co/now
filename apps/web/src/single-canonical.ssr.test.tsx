// SPDX-License-Identifier: Apache-2.0
/**
 * One canonical per document, even when SSR renders the route twice.
 *
 * ## The failure
 *
 * A route that suspends — `/`, `/today`, `/tags`, `/about`, `/sell` — can serve **two**
 * `<link rel="canonical">` elements, carrying the same `data-sm` id and the same href. Spec 016
 * FR-028 requires exactly one; CHK030 requires a test that counts cardinality rather than
 * presence, because presence cannot see the duplicate — `docs.spec.ts::canonicalHref` returns the
 * FIRST match and stays green with two.
 *
 * The mechanism is documented in `single-canonical.tsx`. The short version: a route that suspends
 * re-renders under `app.tsx`'s Suspense boundary, `@solidjs/meta` de-duplicates `title` and `meta`
 * on re-registration but appends `link`, so the canonical ships twice.
 *
 * ## Why this file asserts over the actions rather than over a rendered page
 *
 * The double render needs the streaming server pipeline, a suspended `deferStream` resource and
 * the real app shell; `renderToString` and `renderToStringAsync` both render once, so a test
 * built on either would pass against the BROKEN code — a test that cannot fail is the thing this
 * whole exercise is against. The two-pass registration is therefore driven directly, which is
 * also the only way to assert the second half of the rule: that the element which ships carries
 * the LAST pass's props, not the first's.
 *
 * The bytes a crawler receives are held instead by `e2e/canonical-cardinality.spec.ts`, over raw
 * HTTP with redirects disabled, on the real server — the only place the double render happens.
 */

import { describe, expect, it } from "vitest";

import { isCanonical, singleCanonicalActions } from "./single-canonical";

/** A stand-in for `@solidjs/meta`'s server provider: an array that only ever grows. */
function fakeProvider() {
  const tags: { tag: string; props: Record<string, unknown>; id: string }[] = [];
  const removed: string[] = [];
  return {
    tags,
    removed,
    actions: {
      addTag(tag: { tag: string; props: Record<string, unknown>; id: string }) {
        tags.push(tag);
        return tags.length;
      },
      removeTag(tag: { tag: string; props: Record<string, unknown>; id: string }) {
        removed.push(tag.id);
      },
    },
  };
}

const canonical = (id: string, href: string) => ({
  tag: "link",
  id,
  props: { rel: "canonical", href } as Record<string, unknown>,
});

describe("the canonical a route registers twice", () => {
  it("reaches the head once", () => {
    const provider = fakeProvider();
    const actions = singleCanonicalActions(provider.actions);

    // The control first: one pass, one tag. Without it, "exactly one" below would also be
    // satisfied by a wrapper that dropped every canonical on the floor.
    actions.addTag(canonical("0040", "https://now.ever.co/about"));
    expect(provider.tags).toHaveLength(1);

    // The second SSR pass of the same element — same id, because `createUniqueId()` is derived
    // from the render position and both passes render at the same position.
    actions.addTag(canonical("0040", "https://now.ever.co/about"));
    expect(provider.tags).toHaveLength(1);
    expect(provider.tags[0]?.props.href).toBe("https://now.ever.co/about");
  });

  it("ships the second pass's href, not the first's", () => {
    // A canonical whose value differs between passes is not hypothetical: `/` computes its own
    // from the query, and a page that resolved a redirect target during its async phase would
    // differ. Keeping the FIRST would silently publish a pre-resolution address.
    const provider = fakeProvider();
    const actions = singleCanonicalActions(provider.actions);

    actions.addTag(canonical("0050", "https://now.ever.co/"));
    actions.addTag(canonical("0050", "https://now.ever.co/?scope=all"));

    expect(provider.tags).toHaveLength(1);
    expect(provider.tags[0]?.props.href).toBe("https://now.ever.co/?scope=all");
  });

  it("leaves two DIFFERENT canonicals alone, so the cardinality gate still has something to catch", () => {
    // The rule is "one element registered twice", not "one canonical per document by force". Two
    // components each declaring their own canonical — the defect `e2e/canonical.spec.ts` was
    // written for on the seller route — must still reach the head as two, or that gate goes
    // green on a page that is genuinely wrong.
    const provider = fakeProvider();
    const actions = singleCanonicalActions(provider.actions);

    actions.addTag(canonical("0040", "https://now.ever.co/alice"));
    actions.addTag(canonical("0080", "https://now.ever.co/alice?tab=market"));

    expect(provider.tags).toHaveLength(2);
  });

  it("does not touch any other tag", () => {
    const provider = fakeProvider();
    const actions = singleCanonicalActions(provider.actions);

    const icon = { tag: "link", id: "0010", props: { rel: "icon", href: "/favicon.svg" } };
    const title = { tag: "title", id: "0020", props: { children: "Ever Now" } };
    for (const tag of [icon, title, icon, title]) actions.addTag(tag);

    // Four registrations, four forwarded: repeatable links stay repeatable, and the cascading
    // tags keep de-duplicating themselves inside the real provider rather than here.
    expect(provider.tags).toHaveLength(4);
  });

  it("recognises the tag it is about, and only that tag", () => {
    expect(isCanonical({ tag: "link", props: { rel: "canonical" } })).toBe(true);
    expect(isCanonical({ tag: "link", props: { rel: "icon" } })).toBe(false);
    expect(isCanonical({ tag: "link", props: {} })).toBe(false);
    expect(isCanonical({ tag: "meta", props: { rel: "canonical" } })).toBe(false);
  });

  it("forwards removal, so the client provider keeps its own bookkeeping", () => {
    const provider = fakeProvider();
    const actions = singleCanonicalActions(provider.actions);
    const tag = canonical("0040", "https://now.ever.co/about");
    const index = actions.addTag(tag);
    actions.removeTag(tag, index);
    expect(provider.removed).toEqual(["0040"]);
  });
});
