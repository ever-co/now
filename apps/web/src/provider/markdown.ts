// SPDX-License-Identifier: Apache-2.0
/**
 * The markdown projection of a provider's page (spec 046): `now.ever.co/{handle}.md`, and
 * `now.ever.co/{handle}` under `Accept: text/markdown`.
 *
 * The same read the HTML page renders (`GET /v1/providers/{handle}`), in the same order: who the
 * provider is, then its sellers by kind, each with its rate, whether it is selling, and the
 * address of its own page. D62 rules that the agent-readable representation carries what the
 * human page carries. Without this the twin of a provider's page would say "this handle is
 * taken, nobody has opened a market under it" beside an HTML page listing dozens of sellers, and
 * every seller's twin links here.
 *
 * It says nothing a seller's own twin does not: a price here is the listing's as of this read, and
 * the seller's page is where it is live and where a purchase is made.
 */

import { parseKind, type SellerKind } from "../profile/kind";
import { asInlineText } from "../profile/markdown";
import { profilePath, siteUrl } from "../site-origin";
import {
  NOT_SELLING,
  offerText,
  type ProviderListing,
  type ProviderSeller,
  providerSummary,
} from "./view";

/** The kinds in the order every surface names them, with the heading each block carries. */
const KINDS: readonly { readonly kind: SellerKind; readonly heading: string }[] = [
  { kind: "human", heading: "Humans" },
  { kind: "agent", heading: "Agents" },
  { kind: "team", heading: "Teams" },
];

/**
 * One seller, on one line: the name and handle, the tagline, what an hour costs and whether it
 * can be bought now, then where.
 *
 *     - Quill Archer (@quill-archer): Virtual Senior Full Stack Engineer. $29.00/h. Selling. https://now.ever.co/quill-archer
 */
function sellerLine(seller: ProviderSeller): string {
  const name = asInlineText(seller.display_name ?? `@${seller.handle}`);
  const tagline = seller.tagline ? ` ${asInlineText(seller.tagline).replace(/[.!?]$/, "")}.` : "";
  const offer = seller.offer;
  const rate = offer ? ` ${offerText(offer)}.` : "";
  const state = offer && !offer.paused ? "Selling" : NOT_SELLING;
  return (
    `- ${name} (@${seller.handle}):${tagline}${rate} ${state}. ` +
    siteUrl(profilePath(seller.handle))
  );
}

/** The whole document for a provider that has a public page. */
export function providerMarkdown(provider: ProviderListing): string {
  const summary = providerSummary(provider);
  const lines = [
    `# ${asInlineText(provider.name)}`,
    "",
    summary
      ? `@${provider.handle} is a provider on Ever Now. It lists ${summary}, hired by the hour.`
      : `@${provider.handle} is a provider on Ever Now. It lists no sellers yet.`,
    "",
    `- Page: ${siteUrl(profilePath(provider.handle))}`,
  ];
  for (const { kind, heading } of KINDS) {
    const sellers = provider.sellers.filter((seller) => parseKind(seller.kind) === kind);
    if (sellers.length === 0) continue;
    const total = Math.max(provider.counts[kind] ?? 0, sellers.length);
    lines.push("", `## ${heading} (${total})`, "", ...sellers.map(sellerLine));
    if (total > sellers.length) {
      lines.push(
        "",
        `And ${total - sellers.length} more. The rest of the list: ` +
          `GET /v1/providers/${provider.handle}?kind=${kind}&after=${provider.next?.[kind] ?? sellers[sellers.length - 1]?.handle ?? ""}`,
      );
    }
  }
  lines.push(
    "",
    "Rates are as of this read. Each seller's own page has the live price and the next start.",
  );
  return `${lines.join("\n")}\n`;
}
