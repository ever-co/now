// SPDX-License-Identifier: Apache-2.0
//! The minimum sale, as it bears on a seller's floor (D55, which replaced D9's "even $1").
//!
//! One lookup and one comparison, read by every place a floor is written or a pending reset is
//! spent:
//!
//! - `PUT /v1/sellers/{seller}/listing` and `PUT /v1/sellers/{seller}/floor` refuse a floor under
//!   the minimum (`ever_now_api::market`, through one shared refusal), and
//! - [`crate::store::apply_pending_floor`] refuses to land a stored reset under it at a lapse.
//!
//! The reset route skipped the check the listing route made for as long as the two existed side by
//! side: a floor the settings form refused was accepted one route over and applied at the next
//! boundary. Two call sites of one function cannot disagree about the rule; two copies of it did.
//!
//! # ⚠️ The comparison is currency-naive, and that is recorded rather than fixed here
//!
//! D72 §3 rules the minimum a per-currency lookup. There is no per-currency table to read: this
//! build knows one currency and the lookup returns the USD figure. So [`below_minimum_sale`]
//! compares minor units only — exactly what the listing route has always done — and takes a bare
//! `i64` so the signature says so rather than accepting a `Money` whose currency it would ignore.
//! The gap is stated in `docs/architecture/ledger-and-money-path.md`, and choosing a per-currency rule is a
//! product decision this module deliberately does not make.

use ever_now_core::MinimumSale;

/// The tracing target a stored reset refused at a boundary is logged under, and nothing else is.
///
/// Stable, because it is how the refusals are counted — one WARN line per refused reset, with the
/// listing id and the amounts as structured fields. A log query or alert keyed on it would be
/// disarmed without anything failing if it were renamed.
pub const REFUSED_RESET_TARGET: &str = "ever_now.auction.floor_reset_refused";

/// The minimum sale in force — the one lookup the API's floor writers, the settings matrix and
/// the worker's close path all read.
///
/// It lives in this plugin rather than in the API because the close path runs in the worker, which
/// cannot reach the API crate; a second lookup there would be the drift this module exists to end.
#[must_use]
pub fn minimum_sale() -> MinimumSale {
    MinimumSale::d55_usd()
}

/// Whether a floor of `floor_minor` is under `minimum` — the whole rule, in one place.
///
/// Currency-naive by construction; see the module note.
#[must_use]
pub const fn below_minimum_sale(floor_minor: i64, minimum: MinimumSale) -> bool {
    floor_minor < minimum.amount().minor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_minimum_itself_is_allowed_and_one_cent_under_it_is_not() {
        let minimum = minimum_sale();
        let at = minimum.amount().minor();
        assert!(
            below_minimum_sale(at - 1, minimum),
            "one cent under is refused"
        );
        // The control: an implementation that refused everything would pass the line above.
        assert!(
            !below_minimum_sale(at, minimum),
            "exactly the minimum clears"
        );
        assert!(!below_minimum_sale(at + 1, minimum));
    }

    #[test]
    fn the_minimum_in_force_is_d55s_five_dollars() {
        assert_eq!(minimum_sale(), MinimumSale::d55_usd());
        assert_eq!(minimum_sale().amount().minor(), 500);
    }
}
