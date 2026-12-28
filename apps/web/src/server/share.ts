// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only read of a page's QR code, drawn by the share plugin.
 *
 * ## Why the QR is fetched rather than drawn here
 *
 * `crates/plugins/share/src/qr.rs` draws it, and it draws an SVG with **nothing outside itself** —
 * no `<image>`, no `<use href>`, no font, no `url(...)` — which is the share panel's whole claim
 * and is asserted in `crates/plugins/share/tests/qr.rs`. A second encoder in TypeScript would be a
 * second set of those guarantees to keep, and the first one to drift would drift silently: the
 * panel would still render and the code would still scan.
 *
 * ## Why the API takes a PATH
 *
 * `GET /v1/share/qr?path=/@maya` composes the URL against the deployment's own origin server-side.
 * A `?url=` parameter would make the route a QR generator for any destination on earth, served
 * from the market's domain — which is a phishing shape, not a feature.
 *
 * ## An unreachable API means no QR, not no panel
 *
 * The panel is four things and the QR is one of them; copy-link, the network anchors and the
 * signature snippet are all complete without it. So this returns `null` rather than throwing, and
 * the panel renders its other three. That is the opposite of `~/server/policy`, which throws —
 * the difference is that a missing QR is a missing convenience, while a policy page with no
 * prohibitions is a different and much worse document.
 */

/** A rendered QR: the URL it encodes, and the self-contained SVG markup. */
export type ShareQr = {
  /** The absolute URL the code resolves to, composed by the API from this deployment's origin. */
  readonly url: string;
  /** The complete `<svg>` element. Safe to inline: the renderer emits one path and nothing else. */
  readonly svg: string;
};

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * The QR for a root-relative path on this site, or `null` when the API cannot draw one.
 *
 * @param path a root-relative path — `/maya`, `/tag/rust`. Anything else is refused by the API.
 */
export async function shareQr(path: string): Promise<ShareQr | null> {
  try {
    const response = await fetch(`${API}/v1/share/qr?path=${encodeURIComponent(path)}`, {
      headers: { accept: "application/json" },
    });
    if (!response.ok) return null;
    const body = (await response.json()) as Partial<ShareQr>;
    // Both halves or neither: a URL with no SVG would render an empty frame with a caption, which
    // reads as a broken image rather than as a panel that chose not to draw one.
    return body.url && body.svg ? { url: body.url, svg: body.svg } : null;
  } catch {
    return null;
  }
}

/**
 * Whether this seller has a moment card to hand out, and where it is.
 *
 * `HEAD`, not `GET`: the answer is a yes/no and the card is a 40 KB PNG. The route's whole job is
 * to refuse where nothing settled, so a link rendered without asking would be a dead download on
 * the page that asks a reader to pass something on — and a dead link is worse than an absent one.
 *
 * Failure is `null`, like the QR: a missing download costs the panel one link and nothing else.
 */
export async function momentCardUrl(handle: string): Promise<string | null> {
  const path = `/og/moment/${encodeURIComponent(handle)}.png`;
  try {
    const response = await fetch(`${API}${path}`, { method: "HEAD" });
    return response.ok ? path : null;
  } catch {
    return null;
  }
}

/** One network's share intent, as `crates/plugins/share/src/kit.rs` composes it. */
export type ShareIntent = {
  /** `x`, `linkedin`, `reddit` or `email`. */
  readonly network: string;
  /** What the link says. */
  readonly label: string;
  /** The network's intent URL, page and title prefilled. */
  readonly href: string;
};

/**
 * A seller's share kit, exactly as `GET /v1/profiles/{handle}/share-kit` sends it.
 *
 * The field names are the API's own and are not re-cased here: this is also the value the MCP tool
 * `get_share_kit` returns, and a second spelling of one value is a second shape to keep level.
 */
export type ShareKit = {
  readonly handle: string;
  /** The absolute URL of the seller's page. */
  readonly url: string;
  /** The line offered as the message. */
  readonly title: string;
  readonly intents: readonly ShareIntent[];
  /** Title and link on two lines. */
  readonly signature: string;
  /** The QR, or `null` when the renderer refused — every other field stands without it. */
  readonly qr: { readonly url: string; readonly svg: string; readonly modules: number } | null;
  readonly og_image: string;
  readonly badge: { readonly svg: string; readonly json: string; readonly html: string };
  readonly poster: string;
  /** The settled-sale card, or `null` — asked through the card route's own query. */
  readonly moment_card: string | null;
};

/**
 * The share kit for `handle`, or `null` when the API cannot supply one.
 *
 * `null` for a 404 (nobody holds the name) and for an unreachable API alike: the panel that reads
 * it is a convenience on a page that has already rendered, and neither is worth failing that page.
 */
export async function shareKit(handle: string): Promise<ShareKit | null> {
  try {
    const response = await fetch(`${API}/v1/profiles/${encodeURIComponent(handle)}/share-kit`, {
      headers: { accept: "application/json" },
    });
    if (!response.ok) return null;
    const body = (await response.json()) as Partial<ShareKit>;
    // The fields the panel cannot render without. A kit missing one came from a different API
    // version, and a panel with an empty link field is worse than no panel.
    return body.url && body.intents && body.badge && body.signature ? (body as ShareKit) : null;
  } catch {
    return null;
  }
}
