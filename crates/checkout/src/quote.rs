// SPDX-License-Identifier: Apache-2.0
//! The quote: what a checkout will cost and whether the engine would take it — decided the way
//! the engine will, on a read snapshot, without booking anything.
//!
//! The decision functions are pure (`engine::decide_bid`, `decide_buy_now`, the rank policy
//! branches), so the quote calls the REAL ones and discards the effects. A quote that agreed
//! with the engine only most of the time would let a buyer pay for a bid the booking then
//! refuses; this one disagrees only when the world moved between quote and payment, which is the
//! case the refusal path exists for.

use ever_now_core::{EverNowError, Money, Result};
use ever_now_plugin_activation::ActivationPolicy;
use ever_now_plugin_auction::engine::{
    self, AuctionPolicy, BidOutcome, BidRequest, Lane as EngineLane, SoftClose,
};
use ever_now_plugin_auction::fixed::{Offer, PricedOffer};
use ever_now_plugin_auction::pool::{self, Settlement};
use ever_now_plugin_auction::service::{SellerFacts, sold_pool};
use ever_now_plugin_auction::store as auction_store;
use ever_now_plugin_ranks::{ClaimRequest, RankPolicy, day_of, standing_today};
use sqlx::PgConnection;
use time::{Duration, OffsetDateTime};

use crate::store::Lane;

/// Why a quote was refused — the buyer never reaches a payment that cannot book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteRefusal {
    /// The seller lists nothing.
    NotFound(String),
    /// The engine would reject it, with the engine's own reason.
    Rejected(String),
    /// The account is already activated.
    AlreadyActivated,
}

/// A priced, engine-checked checkout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    /// The bid / claim amount (zero for activation — the price is the charge).
    pub amount: Money,
    /// The buyer fee (D115's marginal schedule, rounded up once per D72 §2.6), frozen here and
    /// charged exactly at booking (FR-004). Zero for activation (D93) and for a rank claim (D115).
    pub fee: Money,
    /// The buyer's volume already counted this calendar month when a BID was quoted: why the fee
    /// is the figure it is. `None` for a claim or activation, which carry no fee.
    pub fee_basis_minor: Option<i64>,
    /// What the card is authorised or charged for.
    pub charged: Money,
    /// Which lane.
    pub lane: Lane,
    /// The block a bid buys, for the disclosures.
    pub block: Option<Duration>,
    /// For how many days from its start a trial's hours can be used, when they are used over time; for
    /// the disclosures.
    pub valid_days: Option<i16>,
    /// What the next legal bid would be, for the sheet.
    pub minimum_next_bid: Option<Money>,
}

/// Quotes a bid on `seller`'s next slot, for a buyer who has already bought `buyer_volume_minor`
/// this calendar month (D115, FR-003; zero for a signed-out buyer, who is always new).
///
/// The fee is priced here, once, and rides the engine's request as the frozen fee, so the engine
/// decides on exactly the charge the buyer will be shown and the booking will charge.
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic failure; [`EverNowError::Upstream`] on storage failure.
pub async fn quote_bid(
    conn: &mut PgConnection,
    seller: &str,
    amount: Money,
    buyer_volume_minor: i64,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
) -> Result<std::result::Result<Quote, QuoteRefusal>> {
    // No lock: a quote must not serialise the auction. The booking re-decides under the lock.
    let Some(listing) = auction_store::read_listing(conn, seller).await? else {
        return Ok(Err(QuoteRefusal::NotFound(format!(
            "seller `{seller}` lists no time"
        ))));
    };
    // A fixed-price listing is bought by offer, never bid on (spec 037 FR-012): quoting a bid here
    // priced a buy-now at the stale auction floor, took the money, and only the booking refused
    // and refunded it. Refused before any money moves.
    if listing.pricing.mode == ever_now_plugin_auction::fixed::ListingMode::FixedPrice {
        return Ok(Err(QuoteRefusal::Rejected(format!(
            "seller `{seller}` sells at a fixed price: choose one of their offers instead of bidding"
        ))));
    }
    let request = BidRequest {
        bidder: "quote".to_owned(),
        amount,
        idempotency_key: "quote".to_owned(),
        rail_hold: None,
        buyer_fee: Some(policy.buyer_fee.fee(amount, buyer_volume_minor)?),
    };
    let (decision, block) = if let Some(auction) = auction_store::open_round(conn, &listing).await?
    {
        // Judged by the clock `place_bid` judges the bid by — the database's (spec 033).
        // Every real-rail bid is quoted here first, and an API server whose clock ran
        // ahead refused, as closed, a buyer preparing a bid into a round still open by the clock
        // the round's close is decided by.
        let now = ever_now_plugin_auction::service::bid_clock(conn).await?;
        let (auction, _) =
            ever_now_plugin_auction::service::round_terms(conn, &listing, auction, now, false)
                .await?;
        (
            engine::decide_bid(
                &auction,
                &request,
                now,
                SoftClose::for_duration(auction.block),
                policy,
            )?,
            auction.block,
        )
    } else {
        // An operator-slot listing sells only into a free window (spec 034 FR-042): with none
        // in the next 14 days there is nothing to quote, and the sheet says why.
        let idle =
            match ever_now_plugin_auction::service::idle_terms(conn, &listing, now, None, false)
                .await?
            {
                Ok((idle, _)) => idle,
                Err(no_start) => return Ok(Err(QuoteRefusal::Rejected(no_start.to_owned()))),
            };
        (
            engine::decide_buy_now(&idle, &request, now, policy)?,
            listing.block,
        )
    };
    let charged = match decision.outcome {
        BidOutcome::Rejected { reason } => return Ok(Err(QuoteRefusal::Rejected(reason))),
        BidOutcome::Leading { charged, .. } | BidOutcome::Won { charged, .. } => charged,
    };
    let lane = match EngineLane::for_duration(block) {
        EngineLane::Hold => Lane::Hold,
        EngineLane::Capture => Lane::Capture,
    };
    Ok(Ok(Quote {
        amount,
        fee: charged.checked_sub(amount)?,
        fee_basis_minor: Some(buyer_volume_minor),
        charged,
        lane,
        block: Some(block),
        valid_days: None,
        minimum_next_bid: Some(policy.minimum_to_displace(amount)?),
    }))
}

/// Quotes one offer of `seller`'s fixed-price listing for a buyer who has already bought
/// `buyer_volume_minor` this calendar month (spec 037 FR-009–FR-011; D115).
///
/// The price is the seller's, read from the listing as it stands; the buyer fee is priced here from
/// the buyer's month and rounded up (D72 2.6); the start is the earliest of the seller's lanes
/// (FR-016). The whole quote is run through the REAL decision
/// (`engine::decide_purchase`) with the fee frozen, so the charge shown is the charge the booking
/// will make — and it comes back as the JSON the checkout row freezes beside the [`Quote`].
///
/// # Errors
/// [`EverNowError::Money`] on arithmetic failure; [`EverNowError::Upstream`] on storage failure.
pub async fn quote_purchase(
    conn: &mut PgConnection,
    seller: &str,
    offer: Offer,
    buyer_volume_minor: i64,
    now: OffsetDateTime,
    policy: &AuctionPolicy,
    facts: SellerFacts<'_>,
) -> Result<std::result::Result<(Quote, serde_json::Value), QuoteRefusal>> {
    let Some(listing) = auction_store::read_listing(conn, seller).await? else {
        return Ok(Err(QuoteRefusal::NotFound(format!(
            "seller `{seller}` lists no time"
        ))));
    };
    let priced = match ever_now_plugin_auction::service::priced_offer(&listing, offer)? {
        Ok(priced) => priced,
        Err(reason) => return Ok(Err(QuoteRefusal::Rejected(reason))),
    };
    let start = match ever_now_plugin_auction::service::purchase_start(
        conn,
        &listing,
        now,
        facts.concurrency,
        None,
        false,
    )
    .await?
    {
        Ok(start) => start,
        Err(no_start) => return Ok(Err(QuoteRefusal::Rejected(no_start.to_owned()))),
    };
    let pool = match sold_pool(listing.settlement, facts.workspace) {
        Ok(pool) => pool.map(|(terms, _)| terms),
        Err(reason) => return Ok(Err(QuoteRefusal::Rejected(reason.to_owned()))),
    };
    let fee = policy.buyer_fee.fee(priced.price, buyer_volume_minor)?;
    let decision = engine::decide_purchase(
        &engine::PurchaseTerms {
            seller: seller.to_owned(),
            paused: listing.paused,
            escrow: listing.escrow,
            start: start.start,
            operator_start: start.window.is_some(),
            billing_mode: listing.pricing.billing_mode,
            pool,
        },
        &engine::PurchaseRequest {
            buyer: "quote".to_owned(),
            offer: priced,
            idempotency_key: "quote".to_owned(),
            rail_hold: None,
            buyer_fee: Some(fee),
        },
        policy,
    )?;
    let charged = match decision.outcome {
        BidOutcome::Rejected { reason } => return Ok(Err(QuoteRefusal::Rejected(reason))),
        BidOutcome::Won { charged, .. } | BidOutcome::Leading { charged, .. } => charged,
    };
    let lane = match EngineLane::for_duration(priced.length) {
        EngineLane::Hold => Lane::Hold,
        EngineLane::Capture => Lane::Capture,
    };
    let frozen = purchase_quote_json(
        &priced,
        fee,
        charged,
        start.start,
        listing.pricing.billing_mode,
        listing.settlement,
    );
    Ok(Ok((
        Quote {
            amount: priced.price,
            fee,
            fee_basis_minor: Some(buyer_volume_minor),
            charged,
            lane,
            block: Some(priced.length),
            valid_days: None,
            minimum_next_bid: None,
        },
        frozen,
    )))
}

/// A purchase's quote as the checkout row freezes it and every surface reads it (FR-011): list
/// price, hours or block, discount, price, buyer fee, total, currency and the start shown — with
/// D89's line (FR-014), or a pool's own with its last day (spec 039), and the billing badge (FR-021).
/// The price is the row's `amount_minor`, the fee
/// its `fee_minor`, the total its `charged_minor`; this is the rest of what the buyer was shown.
#[must_use]
pub fn purchase_quote_json(
    offer: &PricedOffer,
    fee: Money,
    charged: Money,
    starts_at: OffsetDateTime,
    billing_mode: Option<ever_now_plugin_auction::fixed::BillingMode>,
    settlement: Settlement,
) -> serde_json::Value {
    let what_you_bought = match settlement {
        Settlement::Block => ever_now_plugin_auction::fixed::BLOCK_IS_WHAT_YOU_BOUGHT.to_owned(),
        Settlement::Pool { validity_days } => {
            pool::unused_hours_line(starts_at + Duration::days(i64::from(validity_days)))
        }
    };
    let is_pool = settlement != Settlement::Block;
    serde_json::json!({
        "offer": offer.offer.token(),
        "list_price_minor": offer.list_price.minor(),
        "hours": offer.hours,
        "block_minutes": offer.length.whole_minutes(),
        "discount_bps": offer.discount_bps,
        "price_minor": offer.price.minor(),
        "buyer_fee_minor": fee.minor(),
        "total_minor": charged.minor(),
        "currency": offer.price.currency().code(),
        "starts_at": starts_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        "settlement": settlement.token(),
        "pool_validity_days": settlement.validity_days(),
        "block_is_what_you_bought": what_you_bought,
        // The sentence for THIS purchase's settlement, which the lines above freeze.
        "billing": ever_now_plugin_auction::fixed::billing_json(billing_mode, is_pool),
    })
}

/// The frozen quote a purchase checkout carries, read back for the booking (FR-010): the offer as
/// priced when the checkout was created, and the fee quoted then — never re-priced from the listing.
///
/// # Errors
/// [`EverNowError::Invalid`] for a row whose quote is missing or does not read back — a corrupt row,
/// never a buyer's mistake.
pub fn frozen_purchase(
    quote: Option<&serde_json::Value>,
    price: Money,
    fee: Money,
) -> Result<ever_now_plugin_auction::service::FrozenQuote> {
    let quote = quote.ok_or_else(|| EverNowError::invalid("a purchase checkout has no quote"))?;
    let unreadable = || EverNowError::invalid("a purchase checkout's quote does not read back");
    let offer = quote["offer"]
        .as_str()
        .and_then(Offer::parse)
        .ok_or_else(unreadable)?;
    let minutes = quote["block_minutes"].as_i64().ok_or_else(unreadable)?;
    let list_price = quote["list_price_minor"].as_i64().ok_or_else(unreadable)?;
    let discount_bps = quote["discount_bps"]
        .as_i64()
        .and_then(|bps| i32::try_from(bps).ok())
        .ok_or_else(unreadable)?;
    if quote["price_minor"].as_i64() != Some(price.minor())
        || quote["buyer_fee_minor"].as_i64() != Some(fee.minor())
        || quote["currency"].as_str() != Some(price.currency().code())
    {
        return Err(EverNowError::invalid(
            "a purchase checkout's quote disagrees with the amounts its row charges",
        ));
    }
    // A quote frozen before pools existed names a block, which has no validity.
    let days = quote["pool_validity_days"]
        .as_i64()
        .and_then(|days| i32::try_from(days).ok());
    let settlement = quote["settlement"]
        .as_str()
        .and_then(|token| pool::parse_settlement(token, days).ok())
        .ok_or_else(unreadable)?;
    Ok(ever_now_plugin_auction::service::FrozenQuote {
        offer: PricedOffer {
            offer,
            hours: match offer {
                Offer::Block => None,
                Offer::Hours(hours) => Some(hours),
            },
            length: Duration::minutes(minutes),
            discount_bps,
            list_price: Money::from_minor(list_price, price.currency()),
            price,
        },
        buyer_fee: fee,
        settlement,
    })
}

/// Quotes a rank claim: the entry minimum on a fresh board, the top-up minimum on a standing one
/// — two fields, two branches, as D90 insists.
///
/// # Errors
/// [`EverNowError::Invalid`] for a malformed market; [`EverNowError::Money`] on arithmetic failure;
/// [`EverNowError::Upstream`] on storage failure.
pub async fn quote_claim(
    conn: &mut PgConnection,
    request: &ClaimRequest,
    now: OffsetDateTime,
    policy: &RankPolicy,
) -> Result<std::result::Result<Quote, QuoteRefusal>> {
    // The plugin's own vocabulary and the plugin's own words: the quote and the charge refuse the
    // same markets in the same sentence, or a buyer learns from the sheet that they disagree.
    if !ever_now_plugin_ranks::is_market(&request.market) {
        return Err(EverNowError::invalid(
            "market must be `human`, `agent` or `team`",
        ));
    }
    if request.amount.minor() <= 0 {
        return Ok(Err(QuoteRefusal::Rejected(
            "a claim must be positive".to_owned(),
        )));
    }
    // The floor is quoted in MONEY, the way every other surface names it (`$5.00`, not
    // `500 minor units`): the message is read by a buyer, and the raw unit count leaked the
    // engine's internal representation into copy nobody else spoke. `disclosures::display` is the
    // one dollars-and-cents formatter, so the entry price, the top-up floor and the sheet all read
    // alike.
    let currency = request.amount.currency();
    let standing = standing_today(conn, request, day_of(now)).await?;
    if standing == 0 && request.amount.minor() < policy.entry_minor {
        return Ok(Err(QuoteRefusal::Rejected(format!(
            "the entry price for a daily board is {}",
            crate::disclosures::display(Money::from_minor(policy.entry_minor, currency))
        ))));
    }
    if standing > 0 && request.amount.minor() < policy.top_up_minor {
        return Ok(Err(QuoteRefusal::Rejected(format!(
            "the minimum top-up on a standing claim is {}",
            crate::disclosures::display(Money::from_minor(policy.top_up_minor, currency))
        ))));
    }
    // D115: a rank claim carries no fee. A $5 rank costs $5.
    Ok(Ok(Quote {
        amount: request.amount,
        fee: Money::zero(currency),
        fee_basis_minor: None,
        charged: request.amount,
        lane: Lane::Capture,
        block: None,
        valid_days: None,
        minimum_next_bid: None,
    }))
}

/// Quotes the Account Activation SKU (D93): a fixed price, no fee, refused for an account that
/// is already activated.
///
/// # Errors
/// [`QuoteRefusal::AlreadyActivated`] when the account has already been activated — D93's SKU is
/// bought once, and a second one would take money for nothing.
pub fn quote_activation(
    already_activated: bool,
    policy: &ActivationPolicy,
) -> std::result::Result<Quote, QuoteRefusal> {
    if already_activated {
        return Err(QuoteRefusal::AlreadyActivated);
    }
    let price = policy.price();
    Ok(Quote {
        amount: price,
        fee: Money::zero(price.currency()),
        fee_basis_minor: None,
        charged: price,
        lane: Lane::Capture,
        block: None,
        valid_days: None,
        minimum_next_bid: None,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "assertions in tests are the point")]
mod tests {
    use ever_now_core::{Currency, Money};
    use ever_now_plugin_auction::fixed::{BillingMode, Offer, PricedOffer};
    use time::{Duration, OffsetDateTime};

    use super::{Settlement, frozen_purchase, purchase_quote_json};

    fn ten_hours() -> PricedOffer {
        PricedOffer {
            offer: Offer::Hours(10),
            hours: Some(10),
            length: Duration::hours(10),
            discount_bps: 1_000,
            list_price: Money::from_minor(2_900, Currency::Usd),
            price: Money::from_minor(26_100, Currency::Usd),
        }
    }

    /// FR-021: the frozen quote carries the billing badge in the seller page's words, so the sheet
    /// and the receipt print what the buyer was shown. The control: no mode, no badge.
    #[test]
    fn the_frozen_quote_carries_the_billing_badge_and_none_without_a_mode() {
        let fee = Money::from_minor(1_305, Currency::Usd);
        let charged = Money::from_minor(27_405, Currency::Usd);
        let start = OffsetDateTime::UNIX_EPOCH;
        let billed = purchase_quote_json(
            &ten_hours(),
            fee,
            charged,
            start,
            Some(BillingMode::TeamRate),
            Settlement::Block,
        );
        assert_eq!(billed["billing"]["mode"], "team_rate");
        assert_eq!(billed["billing"]["badge"], "Billed as a team");
        assert_eq!(
            billed["billing"]["sentence"],
            "One team rate per hour of the team's time you book."
        );
        let plain = purchase_quote_json(&ten_hours(), fee, charged, start, None, Settlement::Block);
        assert!(plain["billing"].is_null(), "{plain}");
    }

    /// What the buyer was shown is what is booked: a pool's quote says when the hours expire and who
    /// is paid for them, and reads back as the pool it was. The control: a block reads back a block.
    #[test]
    fn a_pools_quote_names_its_last_day_and_reads_back() {
        let fee = Money::from_minor(1_305, Currency::Usd);
        let charged = Money::from_minor(27_405, Currency::Usd);
        let start = time::macros::datetime!(2027-01-04 09:00 UTC);
        let price = ten_hours().price;
        let sold = Settlement::Pool { validity_days: 90 };
        let quote = purchase_quote_json(&ten_hours(), fee, charged, start, None, sold);
        assert_eq!(quote["settlement"], "pool");
        assert_eq!(
            quote["block_is_what_you_bought"],
            "Unused hours of your first block are refundable within 30 days. Unused hours expire on \
             2027-04-04 and are paid to the seller."
        );
        let read = frozen_purchase(Some(&quote), price, fee).unwrap();
        assert_eq!(read.settlement, sold);

        let block = Settlement::Block;
        let quote = purchase_quote_json(&ten_hours(), fee, charged, start, None, block);
        let read = frozen_purchase(Some(&quote), price, fee).unwrap();
        assert_eq!(read.settlement, block);
    }
}
