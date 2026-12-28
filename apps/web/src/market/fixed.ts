// SPDX-License-Identifier: Apache-2.0
/**
 * Telling a fixed-price listing (spec 037) apart from the auction family. Its own module, not
 * `~/server/market`: that one is the loader the SSR tests mock, and a predicate there would vanish
 * under the mock with every renderer that calls it.
 */
import type { AnyMarket, FixedOffer, FixedPriceMarket, Slot } from "../server/market";

/** Whether `market` is a fixed-price listing (paused or selling): `listing_mode`, never `mode`. */
export function isFixedPrice(market: AnyMarket): market is FixedPriceMarket {
  return (market as { listing_mode?: string }).listing_mode === "fixed_price";
}

/**
 * Whether an offer can be bought now: the listing is selling, the server marks the offer available,
 * and it names a concrete start (D36). The server's `available` judges the minimum sale only, so
 * the start is checked here, once, for every surface that offers or advertises the offer.
 */
export function buyable(
  market: FixedPriceMarket,
  offer: FixedOffer,
): offer is FixedOffer & { slot: Slot } {
  return (
    market.mode === "fixed_price" && offer.available && Boolean(offer.slot?.start && offer.slot.end)
  );
}
