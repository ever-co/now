// SPDX-License-Identifier: Apache-2.0
/**
 * JSON for the body of an inline `<script>` element — the profile page's `application/ld+json`.
 *
 * `JSON.stringify` is not enough there. The HTML parser ends a script element at the first
 * `</script` whatever the JSON around it means, and a `<!--` followed by `<script` moves it into
 * the "double-escaped" state, where the element swallows the page after it. Solid's server
 * renderer does not escape a script's children (it cannot: entity-escaping would change the
 * JSON), and `JSON.stringify` leaves `<`, `>` and `/` alone, so seller text such as a bio or a
 * track-record outcome reading `</script><meta http-equiv=refresh …>` would become markup on
 * every visitor's copy of the page. The CSP stops inline script; it does not stop markup.
 *
 * In JSON those characters only ever occur inside strings, where each one's JSON unicode escape
 * spells the same string, so the output parses back to exactly the value given. U+2028 and U+2029 are
 * escaped too: legal in JSON, but line terminators to any script parser that reads the block.
 */
const LINE_SEPARATOR = new RegExp(String.fromCharCode(0x2028), "g");
const PARAGRAPH_SEPARATOR = new RegExp(String.fromCharCode(0x2029), "g");

export function jsonScriptText(value: unknown): string {
  return JSON.stringify(value)
    .replace(/</g, "\\u003c")
    .replace(/>/g, "\\u003e")
    .replace(/&/g, "\\u0026")
    .replace(LINE_SEPARATOR, "\\u2028")
    .replace(PARAGRAPH_SEPARATOR, "\\u2029");
}
