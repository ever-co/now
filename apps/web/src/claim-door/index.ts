// SPDX-License-Identifier: Apache-2.0
/**
 * The claim door, as a page consumes it: `~/claim-door`.
 *
 * A barrel over two halves that are split for a testing reason rather than a design one —
 * `./door` is pure and unit-tested, `./target` holds the server query and therefore imports
 * `@solidjs/router`, which cannot be loaded in a vitest run at all. A route should not have to
 * know that, so it imports one name and gets both.
 */
export * from "./door";
export { loadClaimTarget } from "./target";
