// SPDX-License-Identifier: Apache-2.0
/**
 * Formatting helpers for the meta/crawler surface (sitemaps, `/stats`).
 *
 * A separate module rather than inline in the routes for one reason: these two functions are the
 * part of that surface where a subtle bug ships silently. A sitemap with one unescaped ampersand
 * is invalid XML that Search Console rejects wholesale, and an hours figure computed wrong is a
 * lie on the transparency page. Both are pure string work, so they live where vitest can hold
 * them without booting a server.
 */

/**
 * Escapes a string for use inside XML text or attribute content.
 *
 * All five XML-special characters, not just the three needed for text nodes: the same helper is
 * used in attribute position by future callers, and escaping two characters too many is valid XML
 * while escaping one too few is a parse error across the whole file.
 */
export function escapeXml(value: string): string {
  return value
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&apos;");
}

/**
 * Hours delivered, from a seconds total, with exactly one decimal.
 *
 * Seconds cross the wire (agents sell blocks measured in minutes — the same reasoning as the
 * board's `secondsSold`), but "12,600 seconds" is not a number a person reads. One decimal is the
 * disclosure-honest middle: whole hours would round a 90-minute marketplace to "1h" and overstate
 * nothing-yet as something, while more decimals is precision the underlying slot grid does not
 * have. Grouped en-US digits to match every other figure on the page.
 */
export function hoursDelivered(seconds: number): string {
  return (seconds / 3600).toLocaleString("en-US", {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
}
