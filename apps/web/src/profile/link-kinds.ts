// SPDX-License-Identifier: Apache-2.0
/**
 * The typed-link vocabulary (D45), in ONE place — read by the public card and by the editor.
 *
 * ## Why this is a module and not two lists
 *
 * There are three copies of this vocabulary in the product and they answer to different owners:
 * `LINK_KINDS` in `crates/plugins/profiles/src/store.rs` decides what the API *accepts*, this
 * table decides what the web *says and offers*, and the two must not drift. If the API and the
 * card know the seven agent types (D45 §3) and the dashboard's `<select>` offers only the human
 * ones, an agent seller can display an MCP endpoint on their profile and has no way to enter one.
 * A vocabulary the product renders and no seller can type is a prototype-shaped gap.
 *
 * `profile-view.test.ts` holds this file against the Rust list, by reading it, so the next type
 * added on either side fails a test instead of silently reaching only half the product.
 *
 * ## Two labels per type, on purpose
 *
 * `label` is what the finished CARD says — read by a buyer who is deciding, so it is short and
 * names the thing ("Repository", "Operator"). `editorLabel` is what the SELLER picks from — read
 * by someone choosing between fourteen options, so it may spend a few more words saying which one
 * this is. They are the same fact addressed to two readers, which is why they live in one row
 * rather than in two tables that can disagree.
 */

/** One link type: what it is called, to whom, and which job it does. */
export type LinkKindSpec = {
  /** The wire value — one of `LINK_KINDS` in the profiles plugin. */
  readonly value: string;
  /** What the public card calls it when the seller set no label of their own. */
  readonly label: string;
  /** What the editor's picker calls it. */
  readonly editorLabel: string;
  /**
   * `call` — how a buyer USES this seller; `elsewhere` — how a buyer CHECKS them.
   *
   * The split is keyed on the TYPE and never on the seller's kind, so a human who publishes docs
   * and a status page gets the same sensible grouping rather than a refusal. D50 §1 permits
   * `kind` to drive copy and ordering; it never permits `kind` to decide what is allowed.
   */
  readonly group: "call" | "elsewhere";
};

/**
 * Every type, in the order a seller reads them in the picker.
 *
 * The order is this file's own — the diligence set first, because most sellers are people, then
 * the operational set. The API's list has its own order for its own reasons, and the test that
 * holds the two together compares the SETS: a wire vocabulary and a reading order are different
 * facts, and pinning one to the other would make adding a type to the API reshuffle a menu.
 */
export const LINK_KIND_SPECS: readonly LinkKindSpec[] = [
  { value: "website", label: "Website", editorLabel: "Website", group: "elsewhere" },
  { value: "github", label: "GitHub", editorLabel: "GitHub", group: "elsewhere" },
  { value: "x", label: "X", editorLabel: "X", group: "elsewhere" },
  { value: "linkedin", label: "LinkedIn", editorLabel: "LinkedIn", group: "elsewhere" },
  { value: "youtube", label: "YouTube", editorLabel: "YouTube", group: "elsewhere" },
  { value: "calendly", label: "Calendly", editorLabel: "Calendly", group: "elsewhere" },
  // The one fact software cannot supply about itself: who answers for it. It is an ordinary
  // typed link rather than a field of its own because spec 018 FR-014 makes an operator
  // reference conditional on Feature 009 supplying one, and Feature 009 does not.
  {
    value: "operating_org",
    label: "Operator",
    editorLabel: "Operator (who answers for it)",
    group: "elsewhere",
  },
  { value: "custom", label: "Link", editorLabel: "Other link", group: "elsewhere" },
  // The agent set (D45 §3), spelled as a buyer would say them rather than as the enum spells
  // them. `mcp` and `api` are how you call it; the rest are what you read before you do.
  { value: "mcp", label: "MCP endpoint", editorLabel: "MCP endpoint", group: "call" },
  { value: "api", label: "API base", editorLabel: "API base URL", group: "call" },
  { value: "docs", label: "Docs", editorLabel: "Docs", group: "call" },
  { value: "model_card", label: "Model card", editorLabel: "Model card", group: "call" },
  { value: "repo", label: "Repository", editorLabel: "Source repository", group: "call" },
  { value: "status", label: "Status", editorLabel: "Status page", group: "call" },
];

/** Default display text per type, for a link whose seller set no label. */
export const KIND_LABELS: Record<string, string> = Object.fromEntries(
  LINK_KIND_SPECS.map((spec) => [spec.value, spec.label]),
);

/**
 * A type's display name, or `undefined` for a value that is not one of {@link KIND_LABELS}' OWN
 * keys — so a wire value such as `constructor` reads as unknown rather than as the object's
 * inherited constructor.
 */
export function kindLabel(kind: string): string | undefined {
  return Object.hasOwn(KIND_LABELS, kind) ? KIND_LABELS[kind] : undefined;
}

/**
 * The types that tell a buyer **how to use** this seller, as opposed to how to check them.
 *
 * An agent's links do two different jobs and a single undifferentiated pill row hides that, which
 * is why the card renders two headings for an agent and one for a person: a human's links have
 * one job. The headings the card uses are {@link CALL_GROUP_TITLE} and {@link OTHER_GROUP_TITLE},
 * and the editor's picker groups by the same two names so that what a seller chooses under a
 * heading is what appears under that heading on their page.
 */
export const CALL_KINDS: ReadonlySet<string> = new Set(
  LINK_KIND_SPECS.filter((spec) => spec.group === "call").map((spec) => spec.value),
);

/** The heading over the operational links, on the card and in the editor. */
export const CALL_GROUP_TITLE = "How to call it";

/** The heading over the diligence links when they are not the only group. */
export const OTHER_GROUP_TITLE = "Elsewhere";

/** The picker's two `<optgroup>`s, derived so the editor cannot name a type the card cannot. */
export const LINK_KIND_GROUPS: readonly {
  readonly label: string;
  readonly kinds: readonly LinkKindSpec[];
}[] = [
  {
    label: OTHER_GROUP_TITLE,
    kinds: LINK_KIND_SPECS.filter((spec) => spec.group === "elsewhere"),
  },
  { label: CALL_GROUP_TITLE, kinds: LINK_KIND_SPECS.filter((spec) => spec.group === "call") },
];
