// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./handle-pages.mjs` — plain JavaScript because `serve.mjs` imports it at runtime; the
 * app and its tests import the very same module through this file.
 */

/** The environment variable that decides whether the bare `/{handle}` still answers. */
export const BARE_PAGES_VAR: string;

/** The switch's value, or why it cannot be read. Unset or empty is `on`. */
export function parseBarePages(
  raw: string | undefined,
): { readonly on: boolean } | { readonly error: string };

/** Whether the bare `/{handle}` answers on this deployment. Throws on an unreadable value. */
export function barePagesOn(env?: Readonly<Record<string, string | undefined>>): boolean;

/** The handle a decoded root segment addresses as a seller's page, or `null`. */
export function pageAddress(
  segment: string,
  bareOn: boolean,
): { readonly handle: string; readonly prefix: "@" | "" } | null;

/**
 * The seller a raw (still percent-encoded) root segment names as a page, decoded once, or `null`.
 * `isHandle` is the caller's shape-and-reserved-names check.
 */
export function pageHandleIn(
  raw: string,
  bareOn: boolean,
  isHandle: (name: string) => boolean,
): string | null;

/** The seller whose markdown twin this request asks for (`.md` alias or negotiated), or `null`. */
export function markdownHandle(
  pathname: string,
  accept: string | undefined,
  bareOn: boolean,
  isHandle: (name: string) => boolean,
): string | null;

/** Where a mixed-case spelling of a seller's page belongs (same address form), or `null`. */
export function caseFold(
  pathname: string,
  bareOn: boolean,
  isHandle: (name: string) => boolean,
): { readonly handle: string; readonly location: string } | null;
