// SPDX-License-Identifier: Apache-2.0
/**
 * The countries the payout desk offers to pick from.
 *
 * # This list is a CONVENIENCE, not the authority
 *
 * The authority is the deployment's own configuration. `default_payout_countries()` in
 * `crates/plugins/payments-stripe/src/config.rs` says so in as many words — it is a default to
 * be verified against Stripe's current list and **overridden per entity in configuration**. An operator who narrows or widens it is doing something supported, and this
 * file cannot know they did.
 *
 * So the desk uses this to render a picker instead of asking a seller to type `DE`, and then lets
 * the API decide. A country this list offers and the deployment does not accept comes back as a
 * `422` whose sentence is the rail's own and is printed verbatim. That ordering is the point: the
 * picker is allowed to be slightly wrong, the answer never is.
 *
 * # Why the drift is still a test
 *
 * "Slightly wrong" degrades quietly. If Stripe adds a region and the Rust default gains it, a
 * seller in that country would find their own country missing from the menu with no way to
 * proceed and nothing on screen explaining why — they would conclude Ever Now does not pay out where
 * they live. `dashboard-payout-countries.test.ts` reads `config.rs` and compares, so the two
 * defaults cannot separate without someone being told.
 *
 * Names are English exonyms, matching the rest of the product's copy. They are ours; the codes
 * are the contract.
 */

/** ISO-3166 alpha-2, mirroring `default_payout_countries()`. Ordered by name, not by code. */
export const PAYOUT_COUNTRIES: readonly { readonly code: string; readonly name: string }[] = [
  { code: "AT", name: "Austria" },
  { code: "BE", name: "Belgium" },
  { code: "BG", name: "Bulgaria" },
  { code: "CA", name: "Canada" },
  { code: "HR", name: "Croatia" },
  { code: "CY", name: "Cyprus" },
  { code: "CZ", name: "Czechia" },
  { code: "DK", name: "Denmark" },
  { code: "EE", name: "Estonia" },
  { code: "FI", name: "Finland" },
  { code: "FR", name: "France" },
  { code: "DE", name: "Germany" },
  { code: "GR", name: "Greece" },
  { code: "HU", name: "Hungary" },
  { code: "IE", name: "Ireland" },
  { code: "IT", name: "Italy" },
  { code: "LV", name: "Latvia" },
  { code: "LI", name: "Liechtenstein" },
  { code: "LT", name: "Lithuania" },
  { code: "LU", name: "Luxembourg" },
  { code: "MT", name: "Malta" },
  { code: "NL", name: "Netherlands" },
  { code: "NO", name: "Norway" },
  { code: "PL", name: "Poland" },
  { code: "PT", name: "Portugal" },
  { code: "RO", name: "Romania" },
  { code: "SK", name: "Slovakia" },
  { code: "SI", name: "Slovenia" },
  { code: "ES", name: "Spain" },
  { code: "SE", name: "Sweden" },
  { code: "CH", name: "Switzerland" },
  { code: "GB", name: "United Kingdom" },
  { code: "US", name: "United States" },
] as const;
