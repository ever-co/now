// SPDX-License-Identifier: Apache-2.0
import { MetaContext, MetaProvider } from "@solidjs/meta";
import { type JSX, useContext } from "solid-js";
import { isServer } from "solid-js/web";

/**
 * Exactly one `<link rel="canonical">` per document, however many times SSR renders the route.
 *
 * ## The defect this closes
 *
 * Without this, a deployment serves **two** `<link rel="canonical">` elements in the head of `/`,
 * `/today`, `/tags`, `/about` and `/sell` — the five most-linked public URLs in the market —
 * while `/stats`, `/daily`, `/docs`, `/pricing` and `/manifesto` serve one. Spec 016 FR-028 is
 * unambiguous: *"Every indexable 200 response MUST emit exactly one absolute canonical"*, and its
 * checklist CHK030 asks for tests that count **exact cardinality** rather than presence.
 * `e2e/canonical.spec.ts` counts cardinality — but only on the seller profile route.
 *
 * ## Why it happens, which is not what it looks like
 *
 * It looks like two components each declaring a canonical. It is not: both elements carry the
 * *same* `data-sm` id, so it is one declaration serialized twice.
 *
 * `@solidjs/meta`'s server provider keeps a plain array of tags and pushes on every `addTag`. For
 * the two CASCADING tags — `title` and `meta` — it first splices out any previous tag with the
 * same key, so a repeat registration replaces its predecessor. `link` is not cascading, so a
 * repeat registration simply appends.
 *
 * A route component registers its head tags twice whenever it suspends, because the Suspense
 * boundary that catches it is `app.tsx`'s own (`<Suspense>{props.children}</Suspense>`) — the
 * whole route subtree re-renders once the deferred data resolves. That is why the affected set is
 * exactly "pages with a `deferStream` read whose canonical sits OUTSIDE the resolved branch":
 *
 *  - no async at all (`/docs`, `/pricing`, `/manifesto`) — rendered once, one canonical;
 *  - canonical inside the resolved `<Show>` (`/stats`, `/daily`, `/{handle}`) — registered only
 *    on the second pass, one canonical;
 *  - canonical outside it (`/`, `/today`, `/tags`, `/about`, `/sell`) — registered on both, two.
 *
 * The serialized order proves the mechanism rather than merely fitting it: the head reads
 * `link, title, meta, link`, which is exactly what the cascade produces when `Title`, `Meta`,
 * `Link` are registered in that order twice — the two cascading tags move to the end of the array
 * on their second registration and the link is left at both positions.
 *
 * ## Why the fix is here and not in the pages
 *
 * Moving each canonical inside its page's resolved branch would work — it is what `/stats` and
 * `/{handle}` do — but it makes the tag conditional on data the tag does not depend on: `/about`
 * would lose its canonical entirely whenever the counters API is down, which is the outage this
 * product is otherwise careful to render through. The canonical of every page here is a function
 * of the URL, so it must not be a function of an upstream.
 *
 * So the seam is the provider. The second registration of an id already seen is not forwarded —
 * it cannot be, the array is private — and instead REPLACES the stored tag's props, so the one
 * element that ships carries the LAST pass's values. `renderTags` reads `tag.props` lazily, after
 * the render completes, which is what makes that substitution correct rather than a stale copy.
 *
 * Scoped to `link[rel=canonical]` on the SERVER on purpose. Cascading tags already de-duplicate
 * themselves; other links (`icon`, `preload`, `stylesheet`) are legitimately repeatable; and the
 * client provider is a different implementation with different reactivity, which nothing here
 * needs to touch.
 *
 * Held by `src/single-canonical.ssr.test.tsx` (the provider, with a two-pass control) and
 * `e2e/canonical-cardinality.spec.ts` (the raw SSR bytes of every owned public route).
 */

/** The shape `@solidjs/meta` puts on the context. Structural, so no internal type is imported. */
type MetaTagDesc = {
  tag: string;
  props: Record<string, unknown>;
  id: string;
  setting?: { escape?: boolean; close?: boolean };
};

type MetaActions = {
  addTag(tag: MetaTagDesc): number;
  removeTag(tag: MetaTagDesc, index: number): void;
};

/** Whether a registration is the one tag this module is about. */
export function isCanonical(tag: { tag: string; props: Record<string, unknown> }): boolean {
  return tag.tag === "link" && tag.props?.rel === "canonical";
}

/**
 * Wraps a `@solidjs/meta` action pair so a canonical registered twice ships once.
 *
 * Exported for the unit test, which drives it over a fake provider rather than over a rendered
 * page: the property under test is "the same id twice yields one tag carrying the second props",
 * and a fake is the only way to assert both halves of that.
 */
export function singleCanonicalActions(inner: MetaActions): MetaActions {
  // Keyed by the tag id, which `createUniqueId()` derives from the render position — so the two
  // SSR passes of one element agree on it, and two different elements never do.
  const seen = new Map<string, MetaTagDesc>();
  return {
    addTag(tag: MetaTagDesc): number {
      if (!isCanonical(tag)) return inner.addTag(tag);
      const first = seen.get(tag.id);
      if (first) {
        // The stored object is the one `renderTags` will serialize. Handing it the newer props
        // keeps the element that ships current without adding a second element.
        first.props = tag.props;
        return -1;
      }
      seen.set(tag.id, tag);
      return inner.addTag(tag);
    },
    removeTag(tag: MetaTagDesc, index: number): void {
      inner.removeTag(tag, index);
    },
  };
}

/**
 * Re-provides the meta context with the de-duplication above. Renders nothing of its own.
 *
 * Must sit INSIDE `<MetaProvider>`: it consumes the provider's actions and wraps them.
 *
 * ## 🛑 The children are ALWAYS returned from JSX, never from an early return
 *
 * The tempting version of this component reads
 *
 * ```tsx
 * if (!inner || !isServer) return props.children;   // ← do not do this
 * ```
 *
 * …which looks like a harmless pass-through and is not. `props.children` is a memoised getter,
 * and reading it in a plain statement at component-setup time evaluates the whole subtree once,
 * eagerly, outside a tracked scope. On the server nothing shows: the render happens once anyway,
 * and every vitest file, SSR file and raw-HTML e2e assertion passes. In a BROWSER it takes the
 * reactivity of the entire app — this component wraps the shell, so "the entire app" is literal —
 * and e2e tests go red on interaction: dashboard panels that never fill, a profile that will not
 * save, a claim charge that never appears.
 *
 * A control run of the same tree without it passes. That is why it is documented here: the
 * failures name the dashboard, and nothing about them points at a canonical link.
 *
 * So the branch is on the VALUE, not on the tree. The provider always renders, and on the client
 * it provides the untouched inner actions — behaviour identical to no wrapper at all — while the
 * children stay in JSX position where Solid can evaluate them lazily, in the right owner, once.
 */
export function SingleCanonical(props: { children: JSX.Element }): JSX.Element {
  const inner = useContext(MetaContext) as unknown as MetaActions | undefined;
  // The client provider is a different implementation with its own reactivity, and this rule is
  // about a SERVER-side double render; there is nothing to wrap in a browser.
  const actions = inner && isServer ? singleCanonicalActions(inner) : inner;
  return <MetaContext.Provider value={actions as never}>{props.children}</MetaContext.Provider>;
}

/**
 * `<MetaProvider>` with the rule above applied — the shape `app.tsx` mounts.
 *
 * A composed provider rather than a second element inside `app.tsx` for a reason that is about
 * review rather than taste: the shell's provider wraps ~650 lines of JSX, and adding a wrapper
 * element there would re-indent every one of them. A diff in which the whole shell moves is a
 * diff nobody can read, and this rule is small enough that it should be legible.
 */
export function SingleCanonicalMetaProvider(props: { children: JSX.Element }): JSX.Element {
  return (
    <MetaProvider>
      <SingleCanonical>{props.children}</SingleCanonical>
    </MetaProvider>
  );
}
