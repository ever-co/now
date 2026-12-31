// SPDX-License-Identifier: Apache-2.0
/**
 * The listing editor's pricing (spec 037): how a seller sells — an auction from a floor, or a
 * fixed price per hour with up to five longer hour blocks — and, for a team, how its price is meant.
 *
 * Two halves, both pure so they are tested without a server:
 *
 *  - {@link listingDraft} turns the listing the seller holds into the form's initial values.
 *  - {@link parsePricing} turns a submitted form into the API's pricing fields, refusing in the
 *    seller's words. Dollars become minor units through `money-input.ts`, the one boundary.
 *
 * The server judges everything again (the minimum sale on every offer, the round lock, the billing
 * mode against member rates). These checks exist so a seller hears about a typo before a round trip,
 * not to replace the server's.
 */
import { isFixedPrice } from "../market/fixed";
import { minorToDollars, parseDollarsToMinor } from "../money-input";
import type { ListingView } from "../server/my";

export type ListingMode = "auction" | "fixed_price";
export type BillingChoice = "" | "team_rate" | "per_member";

/**
 * The minimum sale (D55), for the floor a fixed price sends. The API holds the deployment's own
 * figure and judges every offer against it; this only keeps a blank floor from being the refusal.
 */
export const MINIMUM_SALE_MINOR = 500;

/** At most five hour-block offers per listing (spec 037 FR-006). */
export const MAX_OFFERS = 5;

/** The form's field names, shared by the component and the action. */
export const PRICING_FIELDS = {
  mode: "mode",
  listPrice: "list_price",
  /** An auction's standard price per hour (spec 049), and whether the listing held one. */
  standardPrice: "standard_price",
  hadStandardPrice: "had_standard_price",
  offerHours: (row: number) => `offer_${row}_hours`,
  offerDiscount: (row: number) => `offer_${row}_discount`,
  billing: "billing",
} as const;

/** Each choice with the one sentence that explains it, as the editor prints it. */
export const MODE_CHOICES: readonly { value: ListingMode; label: string; sentence: string }[] = [
  {
    value: "auction",
    label: "Auction",
    sentence:
      "Buyers bid on your next slot from your floor, and each sale moves the floor up to its price.",
  },
  {
    value: "fixed_price",
    label: "Fixed price",
    sentence:
      "Buyers take an offer at your price per hour, and the price stays where you set it after every sale.",
  },
];

export const BILLING_CHOICES: readonly {
  value: BillingChoice;
  label: string;
  sentence: string;
  /** Shown, explained, and not selectable: the API refuses it until its settlement exists. */
  unavailable?: true;
}[] = [
  {
    value: "",
    label: "No badge",
    sentence: "Your price is shown as it is, with nothing said about how the team bills.",
  },
  {
    value: "team_rate",
    label: "Billed as a team",
    sentence: "One team rate per hour of the team's time you book.",
  },
  {
    value: "per_member",
    label: "Billed per member",
    sentence:
      "Each member's own hourly rate, only for the minutes that member works. Not available yet: it needs per-minute settlement, which Ever Now does not run today.",
    unavailable: true,
  },
];

/** One offer row as the form holds it: strings, exactly as typed or prefilled. */
export type OfferDraft = { readonly hours: string; readonly discount: string };

export type ListingDraft = {
  readonly mode: ListingMode;
  readonly listPrice: string;
  /** An auction's standard price per hour, or "" for none. */
  readonly standardPrice: string;
  /** Always {@link MAX_OFFERS} rows; the empty ones are blank. */
  readonly offers: readonly OfferDraft[];
  readonly billing: BillingChoice;
};

/** "12.5" for 1250 bps, "10" for 1000, "" for none. */
function bpsToPercent(bps: number): string {
  if (bps <= 0) return "";
  return (bps / 100).toFixed(2).replace(/\.?0+$/, "");
}

/** The form's initial values for the listing the seller holds (or none). */
export function listingDraft(listing: ListingView | null): ListingDraft {
  const blank = Array.from({ length: MAX_OFFERS }, () => ({ hours: "", discount: "" }));
  if (!listing || !isFixedPrice(listing)) {
    const standard = listing?.list_price_minor;
    return {
      mode: "auction",
      listPrice: "",
      standardPrice: standard == null ? "" : minorToDollars(standard),
      offers: blank,
      billing: "",
    };
  }
  const written = listing.offers
    .filter((offer) => offer.hours != null)
    .slice(0, MAX_OFFERS)
    .map((offer) => ({ hours: String(offer.hours), discount: bpsToPercent(offer.discount_bps) }));
  const billing = listing.billing?.mode;
  return {
    mode: "fixed_price",
    listPrice: listing.list_price_minor == null ? "" : minorToDollars(listing.list_price_minor),
    standardPrice: "",
    offers: [...written, ...blank].slice(0, MAX_OFFERS),
    billing: billing === "team_rate" || billing === "per_member" ? billing : "",
  };
}

/** The pricing fields the API takes (`ListingBody` in `crates/api/src/market.rs`). */
export type PricingFields = {
  readonly mode: ListingMode;
  readonly list_price_minor?: number;
  readonly offers?: readonly { readonly hours: number; readonly discount_bps: number }[];
  readonly billing_mode?: string | null;
};

export type ParsedPricing =
  | { readonly ok: true; readonly pricing: PricingFields | null }
  | { readonly ok: false; readonly error: string };

/** "10" or "12.5" percent to basis points; `null` for anything that is not 0–90 with ≤ 2 decimals. */
function percentToBps(input: string): number | null {
  const text = input.trim().replace(/%$/, "").trim();
  if (text === "") return 0;
  if (!/^\d{1,2}(\.\d{1,2})?$/.test(text)) return null;
  const [whole, fraction = ""] = text.split(".");
  const bps = Number(whole) * 100 + Number(fraction.padEnd(2, "0"));
  return bps <= 9_000 ? bps : null;
}

/**
 * The submitted form's pricing.
 *
 * `pricing: null` means "send no mode", which keeps what is stored: an auction seller who never
 * touched the mode re-saves exactly as before this editor existed. A fixed price, a switch back to
 * an auction from one, or an auction's standard price (set, changed or cleared) sends the mode with
 * its fields, as the API requires.
 *
 * @param field reads one submitted field ("" when absent)
 * @param wasFixed whether the listing as held is a fixed price
 * @param isTeam whether the billing choice was on the form (a declared team's)
 */
export function parsePricing(
  field: (name: string) => string,
  wasFixed: boolean,
  isTeam: boolean,
): ParsedPricing {
  const mode = field(PRICING_FIELDS.mode).trim() || "auction";
  if (mode !== "auction" && mode !== "fixed_price") {
    return { ok: false, error: "pick how you sell: an auction or a fixed price" };
  }
  if (mode === "auction") {
    const standardText = field(PRICING_FIELDS.standardPrice).trim();
    if (standardText === "") {
      const clears = field(PRICING_FIELDS.hadStandardPrice) === "1";
      return { ok: true, pricing: wasFixed || clears ? { mode: "auction" } : null };
    }
    const standard = parseDollarsToMinor(standardText);
    if (!standard.ok) return { ok: false, error: `standard price per hour: ${standard.error}` };
    if (standard.minor <= 0) {
      return { ok: false, error: "set a standard price per hour above zero, or leave it empty" };
    }
    return { ok: true, pricing: { mode: "auction", list_price_minor: standard.minor } };
  }

  const price = parseDollarsToMinor(field(PRICING_FIELDS.listPrice));
  if (!price.ok) return { ok: false, error: `price per hour: ${price.error}` };
  if (price.minor <= 0) return { ok: false, error: "set a price per hour above zero" };

  const offers: { hours: number; discount_bps: number }[] = [];
  for (let row = 0; row < MAX_OFFERS; row += 1) {
    const hoursText = field(PRICING_FIELDS.offerHours(row)).trim();
    const discountText = field(PRICING_FIELDS.offerDiscount(row)).trim();
    if (hoursText === "" && discountText === "") continue;
    if (!/^\d{1,4}$/.test(hoursText)) {
      return {
        ok: false,
        error: `offer ${row + 1}: give its length in whole hours, from 1 to 1000`,
      };
    }
    const hours = Number(hoursText);
    if (hours < 1 || hours > 1_000) {
      return {
        ok: false,
        error: `offer ${row + 1}: give its length in whole hours, from 1 to 1000`,
      };
    }
    if (offers.some((offer) => offer.hours === hours)) {
      return { ok: false, error: `offer ${row + 1}: you already offer ${hours} hours` };
    }
    const discount = percentToBps(discountText);
    if (discount == null) {
      return {
        ok: false,
        error: `offer ${row + 1}: a discount is a percentage from 0 to 90, e.g. 10 or 12.5`,
      };
    }
    offers.push({ hours, discount_bps: discount });
  }

  const billing = isTeam ? field(PRICING_FIELDS.billing).trim() : "";
  if (billing !== "" && billing !== "team_rate" && billing !== "per_member") {
    return { ok: false, error: "pick how the team's price is meant" };
  }
  return {
    ok: true,
    pricing: {
      mode: "fixed_price",
      list_price_minor: price.minor,
      offers,
      billing_mode: billing === "" ? null : billing,
    },
  };
}

/** One block at the list price, rounded down as the API prices offers. */
export function blockPriceMinor(listPriceMinor: number, blockMinutes: number): number {
  return Math.floor((listPriceMinor * blockMinutes) / 60);
}

/**
 * The floor every fixed-price save sends: one block at the list price, never under the minimum sale.
 *
 * The API keeps a floor on every listing, and the profile card prints it as "from $X". For a fixed
 * price that has to be the cheapest thing on sale, one block at the price, so it follows the price
 * on every save rather than keeping an old auction floor. A switch back to an auction names its
 * floor again (spec 037 FR-003).
 */
export function fixedFloorMinor(listPriceMinor: number, blockMinutes: number): number {
  return Math.max(blockPriceMinor(listPriceMinor, blockMinutes), MINIMUM_SALE_MINOR);
}
