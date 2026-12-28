// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./site-origin.mjs`.
 *
 * The origin resolver is plain JavaScript because `serve.mjs` and `profile-markdown.mjs` — plain
 * Node, no build step — import it at runtime and cannot import TypeScript. This file is what lets
 * the app and its tests import the very same module the server runs, rather than a second copy
 * kept level by a parity test, which is the rule `profile-markdown.d.mts` already states.
 */

/** Where an unconfigured deployment says it lives. Shared with the two Rust binaries. */
export const DEFAULT_ORIGIN: string;

/** The environment variable that decides it: `EVER_NOW_WEB_URL`. */
export const ORIGIN_VAR: string;

/** The environment variable naming the company home the wordmark links to. */
export const HOME_VAR: string;

/** Resolve the company home, falling back to `DEFAULT_ORIGIN` when unset or unusable. */
export function resolveHome(env?: NodeJS.ProcessEnv): string;

/** A normalised origin, or the reason the configured value cannot be one. */
export type OriginResult = { readonly origin: string } | { readonly error: string };

/** Normalises a configured origin, or explains why it cannot be one (spec 016 FR-078's list). */
export function normaliseOrigin(raw: string): OriginResult;

/** The decision over its two inputs rather than over two globals, so both halves are testable. */
export function resolveOrigin(
  env: Readonly<Record<string, string | undefined>> | undefined,
  documentOrigin: string | undefined,
): string;

/** The origin every absolute URL on this site is built from. */
export function siteOrigin(): string;

/** An absolute URL on this site, from a root-relative path. */
export function siteUrl(path: string): string;

/** The root-relative path of a seller's page: `/@{handle}`, the handle encoded as one segment. */
export function profilePath(handle: string): string;

/** This site's host, for prose — `now.ever.co`, never `https://now.ever.co`. */
export function siteHost(): string;
