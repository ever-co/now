// SPDX-License-Identifier: Apache-2.0
/**
 * A published e-mail address that survives an edge that rewrites e-mail addresses.
 *
 * # The failure this prevents, on every hosted environment
 *
 * `now.ever.co` sits behind Cloudflare with **Email Address Obfuscation** on. Without an opt-out,
 * every published address on the site is rewritten in flight, before it reaches anybody:
 *
 * ```html
 * <a href="/cdn-cgi/l/email-protection#3043…"><span class="__cf_email__">[email&#160;protected]</span></a>
 * ```
 *
 * The address is restored only if `email-decode.min.js` runs. So a reader without JavaScript — and
 * a crawler, and an agent reading the page, both of which this product is explicitly built
 * for (D62, the markdown twin, `llms.txt`) — gets the literal words **"[email protected]"** and a
 * link to `/cdn-cgi/l/email-protection`, **which answers 404**.
 *
 * Three published contact points are in its path — the vulnerability disclosure on `/security`,
 * the abuse address on `/aup`, the refund address on `/refunds` — and without the opt-out **no
 * plain address survives in the HTML of any of them**. Only a probe of the live site sees it
 * (`tools/audit-live.sh`), because nothing in the repository can see an edge rewrite: the bytes
 * this codebase emits are correct either way.
 *
 * It lands hardest on `/security`, whose entire job is "here is how to tell us about a security
 * problem", and which is also the page a researcher is most likely to read with scripting off.
 *
 * # Why the fix is here and not in the zone
 *
 * The root cause is one Cloudflare setting, and turning it off would fix every address at once —
 * including ones nobody has written yet. That is an operations decision rather than a code one: the zone
 * carries the other ever now properties, and a global change to how they serve addresses is not a
 * side effect a marketplace fix should have. **The setting is named here so it can be decided**;
 * meanwhile this works whatever the zone says, and on any other edge.
 *
 * `<!--email_off-->` is Cloudflare's own documented opt-out. On every other CDN it is an HTML
 * comment and costs nothing.
 *
 * # Why `innerHTML`
 *
 * JSX cannot emit a raw HTML comment — `{/* … *\/}` produces nothing in the output — and the
 * markers have to be in the bytes the edge sees. The string is entirely our own literal with the
 * address interpolated, and `~/routes/[handle].tsx` already embeds server-rendered markup this way
 * for the same reason: nothing here hydrates.
 *
 * 🛑 The address is escaped anyway. It is a constant at every call site today, and the one place
 * that is not — the dashboard's contact exchange, which renders a BUYER's address — is exactly
 * where a missing escape would be an injection into a page the seller trusts.
 */

import { esc } from "~/market/view";

/**
 * `<!--email_off-->` around the link, so the edge leaves it alone.
 *
 * `label` defaults to the address itself, which is what every published contact does; the
 * dashboard passes one when the visible text is not the address.
 */
export function ContactAddress(props: { address: string; label?: string }) {
  const html = () => {
    const address = esc(props.address);
    const label = esc(props.label ?? props.address);
    return `<!--email_off--><a href="mailto:${address}">${label}</a><!--email_on-->`;
  };
  // A `<span>` and not a fragment: `innerHTML` needs an element to hang on, and a span is inline,
  // so the surrounding sentence reads exactly as it did.
  return <span class="contact-address" innerHTML={html()} />;
}
