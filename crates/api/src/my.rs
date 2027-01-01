// SPDX-License-Identifier: Apache-2.0
//! The logged-in surface's data: MY listing, MY sales, MY purchases, MY bids.
//!
//! Everything here derives "whose" from the SESSION, never from a path or body — that is the
//! entire difference between this module and the public ones beside it. A caller without a live
//! session gets `401` and learns nothing.
//!
//! Identity seams, stated plainly (they matter for what a dashboard shows):
//! - **Selling** keys on the account's claimed HANDLE — listings and slots carry handles.
//! - **Buying** keys on the ACCOUNT ID — an authed buyer bids as their ULID, which is exactly
//!   the identity the payment-rail contract wants (`PayerRef.account`, an ordering
//!   constraint). Purchases made as an anonymous `guest-…` before signing in are NOT
//!   claimed retroactively: linking them needs an explicit proof-of-possession flow, not a
//!   guess (roadmap).
//!
//! # D86: the buyer's ULID never leaves this module, and their address leaves only at settlement
//!
//! Serialising `SlotSummary` verbatim would send the seller's dashboard the buyer's raw account
//! ULID on every row — D86 consequence 1 calls that out in as many words ("an internal identifier
//! shown to a user is a leak whatever else is displayed beside it"), and a page rendering it as `a
//! buyer` would not help: the id would be in the payload and in the markup.
//!
//! So sales are projected here into a shape that HAS no buyer id. What the seller gets instead is
//! `buyer_contact`, and only once `contact_exchanged_at` is set on the slot — the single stored
//! fact the settlement pass writes when the sale's capture has succeeded at the rail. Before that
//! the field is `null` and the page says the exchange is pending. `crates/api/tests/my_sales.rs`
//! drives both halves against a real database.
//!
//! # The bids panel says where the money is, from a rail fact
//!
//! An outbid row carries `money_state`, produced by
//! `ever_now_plugin_notify::displaced_money_line` — the same function the outbid mail calls, so
//! the two surfaces cannot word it differently, and neither can word it at all without reading
//! the movement's `ever_now_rail_call` row.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Query, State},
    http::HeaderMap,
    http::StatusCode,
};
use ever_now_core::{Currency, Money};
use ever_now_plugin_auction::engine::{AuctionPolicy, release_question, release_window};
use ever_now_plugin_auction::store::{
    BidSummary, SlotSummary, bids_for_bidder, sale_request_keys, slots_for_buyer, slots_for_seller,
};
use serde::Deserialize;
use sqlx::PgConnection;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::AppState;
use crate::auth::request_account;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// D10's counted board hours, for the seller they are about (spec 019 FR-041).
///
/// # Why the seller needs their own copy of a public number
///
/// The board row already carries this, and that is not enough on its own: a reader's row explains
/// the cap to everybody EXCEPT the person it affects, who would have to notice it on their own
/// listing and hover a title to learn what it means. The dashboard is where they manage their
/// market, so it is where the figure belongs in words they can read without a mouse.
///
/// # Why it is not derived from the sales panel beside it
///
/// That panel is capped at [`PANEL_LIMIT`] rows. A seller past fifty sales would get a dashboard
/// figure that quietly disagreed with their board row — and the number a person checks against is
/// the one on the page that ranked them. So this asks the same two owners the boards compose: the
/// auction plugin for the per-buyer split, the risk plugin for the arithmetic.
async fn board_hours_of(
    conn: &mut PgConnection,
    handle: &str,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let sellers = [handle.to_owned()];
    let by_buyer = ever_now_plugin_auction::store::seller_hours_by_buyer(conn, &sellers)
        .await
        .map_err(service_unavailable)?;
    // The seller's own figure must be the one the board ranked them on, so it comes through the
    // same composition — linkage filter included. A dashboard that counted a self-dealt sale the
    // board had already dropped would be the product telling one person two things.
    let counted = crate::board::counted_page(conn, checkout, &sellers, &by_buyer)
        .await
        .map_err(service_unavailable)?;
    let Some(counted) = counted.get(handle) else {
        return Ok(serde_json::Value::Null);
    };
    let hours = counted.hours;
    // The canonical lifetime total, read ONLY where the partition is absent — a deployment whose
    // rail records no card identity, which can exclude nothing and therefore counts everything.
    // Skipped entirely on the ordinary path, where the partition already carries both halves and a
    // second read would be a second chance for the two to disagree.
    let earned_counted_minor = match counted.earned.as_ref() {
        Some(earned) => earned.kept,
        None => counted.earned_counted_minor(
            ever_now_ledger::credited_totals(conn, &[format!("seller:{handle}")])
                .await
                .map_err(service_unavailable)?
                .into_iter()
                .next()
                .map_or(0, |(_, minor)| minor),
        ),
    };
    Ok(serde_json::json!({
        // What the CAP was handed, which is already net of the linkage filter below. Named the way
        // the cap names it rather than renamed here, because the three figures beside it are its
        // arithmetic and `delivered - withheld = counted` has to keep holding.
        "delivered_seconds": hours.delivered_seconds,
        "counted_seconds": hours.counted_seconds,
        "withheld_seconds": hours.withheld_seconds,
        "capped": hours.capped,
        // FR-041's other withholding, and the reason this field exists at all: a sale to an
        // account this market records as the seller's own is dropped BEFORE the cap runs, so it
        // never appears in any of the four figures above — `capped` is false and `withheld` is
        // zero while the seller's standing is a fraction of their hours. Without this number the
        // accusation never reached the accused, who is exactly the person FR-041 names.
        "excluded_seconds": counted.excluded_seconds,
        "definition": hours.definition,
        // FR-041's LAST credit type, on the one page that owes the accused an explanation.
        //
        // Money, minor units. The wallet beside this keeps showing every cent — the requirement is
        // explicit that the money facts are canonical — so this is not a second opinion about what
        // the seller has: it is how much of it the BOARD leans on. A seller who reads a smaller
        // standing than their wallet is owed the reason on the page where they manage their
        // market, not on a public row they have to go and find.
        //
        // 🛑 `excluded_minor` is not the money twin of `excluded_seconds`: a refunded sale keeps
        // its settle credit here and is dropped from the hours entirely, so the two describe
        // different sale sets. The copy must not present them as two views of one number.
        "earned_counted_minor": earned_counted_minor,
        "earned_excluded_minor": counted.earned_excluded_minor(),
        "earned_unattributed_minor": counted.earned_unattributed_minor(),
        "earned_definition": crate::board::EARNED_DEFINITION,
    }))
}

/// How many rows each panel carries. One number, because the dashboard shows one page of each.
const PANEL_LIMIT: i64 = 50;

/// What a panel is a page OF — the cap, the count, and whether this page is the whole thing.
///
/// # The defect this closes
///
/// Three panels — sales, purchases, bids — are capped at [`PANEL_LIMIT`] and said nothing about
/// it. A seller with a hundred and thirty-seven sales opened their dashboard, counted fifty, and
/// had no way to learn from the page that eighty-seven were missing. This is their own money
/// history, so it is not a missing feature: it is a wrong number shown to the one person who can
/// tell it is wrong and cannot prove it. `board_hours_of` above already refuses to derive its
/// figure from the sales panel FOR THIS REASON.
///
/// # Why the total is sent rather than the truncation flag alone
///
/// "There are more" is a different sentence from "there are 137", and only the second lets a
/// reader tell a page that is nearly complete from one showing a third of their history. The flag
/// is sent too, derived here rather than left to a client comparing `rows.len()` with a cap it
/// would have to know: a client that hard-codes 50 is a second copy of this constant.
///
/// # `next` and `truncated` are different facts and both are sent
///
/// `truncated` is about the CORPUS — this page is not your whole history — and drives "showing 50
/// of 137". `next` is about the PAGE — there is another one after this — and drives the link that
/// fetches it. They disagree on the last page of a long history, where `truncated` is still true
/// (137 rows, 37 shown) and `next` is rightly absent. Deriving either from the other would make
/// the final page offer a link to nothing.
///
/// `next` is exact rather than inferred, because the page is read one row LONGER than the cap and
/// the extra row is dropped. The alternative — "the page was full, so assume there is more" — is
/// wrong exactly once, on a history whose length is a multiple of fifty, where it offers a link to
/// an empty page. One extra row is a cheaper answer than a footnote.
/// One panel's page: the rows, the whole population, and where to resume.
struct Page {
    rows: Vec<serde_json::Value>,
    total: i64,
    next: Option<String>,
}

/// The seller's sales panel — extracted from `overview` for the reason `buyer_panels` below was:
/// a page, its count and its cursor are three reads, and three reads in the middle of an assembly
/// function is where `clippy::too_many_lines` starts being right about something.
async fn sales_panel(
    conn: &mut PgConnection,
    handle: &str,
    before: Option<&str>,
) -> Result<Page, (StatusCode, String)> {
    let (rows, more) = take_page(
        slots_for_seller(conn, handle, PANEL_LIMIT + 1, parse_cursor(before).as_ref())
            .await
            .map_err(service_unavailable)?,
    );
    let mut sales = Vec::with_capacity(rows.len());
    for row in &rows {
        sales.push(sale_json(conn, row).await?);
    }
    let total = ever_now_plugin_auction::store::count_slots_for_seller(conn, handle)
        .await
        .map_err(service_unavailable)?;
    // Read off the LAST ROW rather than off the page's length: the cursor has to name a position
    // in the ordering, and a length names none.
    let next = rows
        .last()
        .and_then(|slot| next_cursor(&slot.start_at, &slot.id, more));
    Ok(Page {
        rows: sales,
        total,
        next,
    })
}

/// How a caller asks for the page AFTER a given row, per panel.
///
/// One flat query rather than a nested object because these are URL parameters: `?view=sales&
/// sales_before=…` is a link a page can render into an anchor, and the dashboard is runtime-free
/// enough that a link is the mechanism (018 FR-079's posture, applied to paging).
#[derive(Debug, Default, Deserialize)]
pub struct OverviewQuery {
    /// Where the sales page should resume — see [`parse_cursor`].
    #[serde(default)]
    pub sales_before: Option<String>,
    /// Where the purchases page should resume.
    #[serde(default)]
    pub purchases_before: Option<String>,
    /// Where the bids page should resume.
    #[serde(default)]
    pub bids_before: Option<String>,
}

/// A cursor as it travels in a URL: `{rfc3339}|{id}`.
///
/// # Why it is not opaque
///
/// An opaque cursor is the right shape when it hides a query plan a caller must not depend on.
/// This one hides nothing: the ordering is published (`start_at DESC, id DESC`), the two halves
/// are already in the row the caller is holding, and an integrator paging this endpoint benefits
/// from being able to read what they are asking for. Base64 over the same two fields would be
/// obfuscation wearing the costume of an interface.
///
/// **A malformed cursor is ignored, not refused.** It arrives from a link in a page a browser may
/// have cached across a deploy, and the honest answer to "I cannot understand where you were" is
/// the first page — which is what a reader gets by following the panel's own "newest first" link
/// anyway. A `422` here would turn a stale bookmark into an error page over somebody's own money.
fn parse_cursor(raw: Option<&str>) -> Option<ever_now_plugin_auction::store::RowCursor> {
    let (at, id) = raw?.split_once('|')?;
    if id.is_empty() {
        return None;
    }
    Some(ever_now_plugin_auction::store::RowCursor {
        at: OffsetDateTime::parse(at, &Rfc3339).ok()?,
        id: id.to_owned(),
    })
}

/// The cursor a caller should send to get the page after this one, or `None` at the end.
fn next_cursor(at: &str, id: &str, has_more: bool) -> Option<String> {
    has_more.then(|| format!("{at}|{id}"))
}

/// Reads one row longer than the cap, and reports whether the extra row was there.
///
/// Returning the flag beside the truncated rows keeps the two from being derived separately — the
/// place an off-by-one would otherwise live.
fn take_page<T>(mut rows: Vec<T>) -> (Vec<T>, bool) {
    let has_more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > PANEL_LIMIT;
    rows.truncate(usize::try_from(PANEL_LIMIT).unwrap_or(usize::MAX));
    (rows, has_more)
}

/// The two panels an account has from its first bid, with what each is a page of.
///
/// Keyed on the ACCOUNT ID rather than a handle, which is the module's own seam: buying needs no
/// handle, so these exist for every signed-in account while `sales` does not.
///
/// Extracted from `overview` rather than inlined, because a page and its count are four reads and
/// four reads in the middle of an assembly function is where `clippy::too_many_lines` starts being
/// right about something.
struct BuyerPanels {
    purchases: Vec<serde_json::Value>,
    purchases_panel: serde_json::Value,
    bids: Vec<serde_json::Value>,
    bids_panel: serde_json::Value,
}

async fn buyer_panels(
    conn: &mut PgConnection,
    account_id: &str,
    policy: &AuctionPolicy,
    query: &OverviewQuery,
) -> Result<BuyerPanels, (StatusCode, String)> {
    let (purchase_rows, purchases_more) = take_page(
        slots_for_buyer(
            conn,
            account_id,
            PANEL_LIMIT + 1,
            parse_cursor(query.purchases_before.as_deref()).as_ref(),
        )
        .await
        .map_err(service_unavailable)?,
    );
    // A loop rather than a `map`: the row now reads the seller's private access record, which
    // is a database read, and a `map` cannot await.
    let receipts = receipts_of(conn, account_id, &purchase_rows).await?;
    let mut purchases = Vec::with_capacity(purchase_rows.len());
    for slot in &purchase_rows {
        let mut row = purchase_json(conn, slot).await?;
        row["receipt"] = receipts.get(&slot.id).cloned().unwrap_or_default();
        purchases.push(row);
    }
    let purchases_total = ever_now_plugin_auction::store::count_slots_for_buyer(conn, account_id)
        .await
        .map_err(service_unavailable)?;
    let purchases_next = purchase_rows
        .last()
        .and_then(|slot| next_cursor(&slot.start_at, &slot.id, purchases_more));

    let (bid_rows, bids_more) = take_page(
        bids_for_bidder(
            conn,
            account_id,
            PANEL_LIMIT + 1,
            parse_cursor(query.bids_before.as_deref()).as_ref(),
        )
        .await
        .map_err(service_unavailable)?,
    );
    let mut bids = Vec::with_capacity(bid_rows.len());
    for bid in &bid_rows {
        bids.push(bid_json(conn, bid, policy).await?);
    }
    let bids_total = ever_now_plugin_auction::store::count_bids_for_bidder(conn, account_id)
        .await
        .map_err(service_unavailable)?;
    let bids_next = bid_rows
        .last()
        .and_then(|bid| next_cursor(&bid.placed_at, &bid.id, bids_more));

    Ok(BuyerPanels {
        purchases_panel: panel_json(purchases.len(), purchases_total, purchases_next),
        purchases,
        bids_panel: panel_json(bids.len(), bids_total, bids_next),
        bids,
    })
}

fn panel_json(rows: usize, total: i64, next: Option<String>) -> serde_json::Value {
    let shown = i64::try_from(rows).unwrap_or(i64::MAX);
    // Mapped rather than handed to `json!` as an Option, so the absence is an explicit `null`
    // written here rather than a serialisation detail a reader has to know.
    let next = next.map_or(serde_json::Value::Null, serde_json::Value::String);
    serde_json::json!({
        "shown": shown,
        // The cursor for the page AFTER this one, or null at the end of the history. Null is a
        // real answer and the surface renders nothing for it — a link that fetches an empty page
        // is a dead end wearing a control.
        "next": next,
        // Never below what is on the page: a count and a page are two reads, and between them a
        // row can be deleted. A total that said 49 beside 50 rows would be a page arguing with
        // itself, which reads as a bug rather than as the race it is.
        "total": total.max(shown),
        "limit": PANEL_LIMIT,
        "truncated": total > shown,
    })
}

/// The shape of the overview payload, bumped when a field is added, removed or re-meant.
///
/// Sent so a reader — a browser that cached a page, an agent that stored a response — can tell a
/// payload it understands from one it is guessing at. It is NOT a cache key and not a version to
/// negotiate on: there is one shape at a time and the server decides it.
const OVERVIEW_SCHEMA_VERSION: u32 = 6;

/// When the buyer's right to refuse this sale closes (D79) — computed HERE, never on the client.
///
/// The refusal window is 2 hours under an 8-hour block and 24 hours at or above it, measured from
/// the slot's end. A page that re-derived that would be a second definition of a ruled number, and
/// the direction it would eventually disagree in is a buyer told they still have time to refuse
/// after the API has stopped accepting one — or the reverse, a control hidden while the right is
/// still live. So the server states the moment and the page compares clocks with it.
///
/// The expression is `service::dispute_release`'s own, deliberately: the stored `release_at` when
/// a gate deferred the settle, and `end + release_window(block)` otherwise, which is every
/// non-escrow slot (they carry no `release_at` because nothing was held back). The two agree by
/// construction on the escrow lane.
///
/// `None` when a row's timestamps do not parse, which would mean the database wrote
/// something that is not RFC3339. A missing value renders as "no window we can vouch for", which
/// is the right failure: it hides a control rather than offering one that would 409.
///
/// `None` for a trial too, whose fee is not refundable (spec 040): it has no such window, and a
/// closing time would offer a refusal the API answers `409` to.
fn refusal_closes_at(slot: &SlotSummary) -> Option<String> {
    if slot.trial_application_id.is_some() {
        return None;
    }
    if let Some(stored) = slot.release_at.as_deref() {
        return Some(stored.to_owned());
    }
    let start = OffsetDateTime::parse(&slot.start_at, &Rfc3339).ok()?;
    let end = OffsetDateTime::parse(&slot.end_at, &Rfc3339).ok()?;
    (end + release_window(end - start)).format(&Rfc3339).ok()
}

/// What opens the receipt of each purchase that was paid for at the checkout, by slot id. The rest
/// (a purchase placed straight on the API) has no receipt, and the row says `null`.
async fn receipts_of(
    conn: &mut PgConnection,
    account_id: &str,
    purchases: &[SlotSummary],
) -> Result<HashMap<String, serde_json::Value>, (StatusCode, String)> {
    let slots: Vec<String> = purchases.iter().map(|slot| slot.id.clone()).collect();
    let bought_under: HashMap<String, String> = sale_request_keys(conn, &slots)
        .await
        .map_err(service_unavailable)?
        .into_iter()
        .collect();
    let keys: Vec<String> = bought_under.values().cloned().collect();
    let links = ever_now_checkout::store::receipt_links(conn, account_id, &keys)
        .await
        .map_err(service_unavailable)?;
    let mut receipts = HashMap::new();
    for slot in purchases {
        let found = links.iter().find(|link| {
            bought_under.get(&slot.id) == Some(&link.idempotency_key) && link.seller == slot.seller
        });
        if let Some(link) = found {
            receipts.insert(
                slot.id.clone(),
                serde_json::json!({ "id": link.checkout_id, "token": link.token }),
            );
        }
    }
    Ok(receipts)
}

/// The shared half of a slot row: everything neither side has to be protected from.
fn slot_json(slot: &SlotSummary) -> serde_json::Value {
    serde_json::json!({
        "id": slot.id,
        "seller": slot.seller,
        "amount_minor": slot.amount_minor,
        "charged_minor": slot.charged_minor,
        "currency": slot.currency,
        "start_at": slot.start_at,
        "end_at": slot.end_at,
        "status": slot.status,
        "release_state": slot.release_state,
        "release_at": slot.release_at,
        // D79's refusal window, stated as the moment it closes. Present on EVERY sale, not only
        // the escrowed ones: escrow decides whether the seller is paid before or after the buyer
        // answers, never whether the buyer may answer (D92). 🛑 Not `release_at`, which is null on
        // the ordinary sale and is a different fact even where both exist — `release_at` is when
        // silence PAYS, this is when the right to refuse ENDS.
        "refusal_closes_at": refusal_closes_at(slot),
        // D25's settlement window, as a boolean the page can gate on. `settled_at` is the stamp
        // for anyone who wants to show it; `settled` is what every branch reads.
        "settled": slot.contact_exchanged_at.is_some(),
        "settled_at": slot.contact_exchanged_at,
        // Names a trial, whose fee buys no right to refuse and takes no platform fee (spec 040).
        "trial_application_id": slot.trial_application_id,
    })
}

/// One sale, as its SELLER may see it (D86).
///
/// The buyer's account id is absent from the output entirely — not redacted at render time, not
/// carried in a `data-` attribute: absent. `buyer_contact` appears only after the exchange.
async fn sale_json(
    conn: &mut PgConnection,
    slot: &SlotSummary,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let mut row = slot_json(slot);
    let contact = if slot.contact_exchanged_at.is_some() {
        ever_now_auth::account_by_id(conn, &slot.buyer)
            .await
            .map_err(service_unavailable)?
            .map(|buyer| {
                serde_json::json!({
                    "email": buyer.email,
                    // D86 consequence 6: an absent handle is a real state. `null` here, and the
                    // page renders a sentence for it — never an empty link and never the ULID.
                    "handle": buyer.handle,
                })
            })
    } else {
        None
    };
    row["buyer_contact"] = contact.unwrap_or(serde_json::Value::Null);
    Ok(row)
}

/// One purchase, as its BUYER may see it. The counterparty is a handle and a public page, so
/// there is nothing to gate — but the relay opens on the same fact, so it is stated here too.
///
/// It carries the release question, which the sale row does not: the question is addressed to the
/// buyer and nobody else. `/v1/slots/{id}` has always answered with it — server-authored so no
/// surface can drift D40's wording into "were you satisfied?" — and the dashboard is the surface
/// that actually asks it, so it may not be the one restating it from memory.
async fn purchase_json(
    conn: &mut PgConnection,
    slot: &SlotSummary,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let mut row = slot_json(slot);
    // A trial asks nothing: there is no answer that would return its fee.
    if slot.trial_application_id.is_none() {
        row["release_question"] = serde_json::Value::String(release_question(&slot.seller));
    }
    // 🔒 **The agent handover**: what a buyer needs to USE the
    // time they bought from an agent, in place of the human contact card the seller row hands
    // the other way. Without it a buyer of an agent hour would receive a handle and a public
    // page — a handover shaped for a person — and the slot could begin and end with no endpoint,
    // no docs and no instructions anywhere in the product.
    //
    // Gated on `contact_exchanged_at`, which is the EXISTING settlement fact, not a new moment.
    // `crates/api/src/relay.rs` is explicit that two definitions of "this sale has settled"
    // would eventually disagree, and D86 already places this one where it belongs: the capture
    // succeeded (`settlement.rs`), "contact exchange belongs to the purchase, not to the
    // payout". So the access record is released at exactly the moment the mirror-image fact —
    // `buyer_contact` on the seller's row above — is released, and by exactly the same test.
    //
    // 🛑 Deliberately NOT on `GET /v1/slots/{id}`, which the audit proposed as a second home for
    // it. That route takes no credential, so "buyer-side only" is not a thing that route can
    // express. An endpoint that may carry a bearer token cannot ride an unauthenticated read.
    let access = if slot.contact_exchanged_at.is_some() {
        ever_now_plugin_profiles::store::seller_access(conn, &slot.seller)
            .await
            .map_err(service_unavailable)?
            .map(|(kind, access)| {
                let mut value = crate::profiles::access_json(&access);
                // The species, so the PAGE can tell a meaningful absence from an irrelevant one:
                // an agent that published no endpoint has sold something its buyer cannot use,
                // while a human who published none has a relay and a face, which is the whole
                // handover. Without this the row would either nag on every human purchase or say
                // nothing on the agent purchase that needed it.
                value["seller_kind"] = serde_json::Value::String(kind);
                value
            })
    } else {
        None
    };
    // Null before the exchange, and null for a seller with no card at all. A seller who HAS a
    // card but configured nothing answers `configured: false` instead — the page owes that
    // buyer a sentence, not a blank.
    row["seller_access"] = access.unwrap_or(serde_json::Value::Null);
    // The hours of a purchase that is used over weeks (spec 039 FR-025); null for one block of time.
    row["pool"] =
        ever_now_plugin_auction::pool::held_by_buyer(conn, &slot.id, OffsetDateTime::now_utc())
            .await
            .map_err(service_unavailable)?
            .unwrap_or(serde_json::Value::Null);
    Ok(row)
}

/// One bid, as its bidder may see it — with the money-state line when it was outbid.
async fn bid_json(
    conn: &mut PgConnection,
    bid: &BidSummary,
    policy: &AuctionPolicy,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let currency = Currency::from_code(&bid.currency).unwrap_or(Currency::Usd);
    let mut money_state = serde_json::Value::Null;
    let mut money_position = serde_json::Value::Null;
    if bid.outcome == "outbid" {
        // The charge is what comes back; a bid row written before the column existed has no
        // charge on record, and a sentence naming a sum we do not have would be worse than the
        // one naming the sum we do. `charged_minor` absent → the bid, and the copy still says
        // only what the rail fact supports.
        let charged = Money::from_minor(bid.charged_minor.unwrap_or(bid.amount_minor), currency);
        if let Some(key) = bid.outbid_movement_key.as_deref() {
            let (position, line) = ever_now_plugin_notify::displaced_money_line(conn, key, charged)
                .await
                .map_err(service_unavailable)?;
            money_state = serde_json::Value::String(line);
            money_position = serde_json::Value::String(position.token().to_owned());
        }
    }
    // What a one-tap rebid costs: the increment above the round's current leader (D80), computed
    // server-side because the increment is server configuration (D72 §2.7) and a page that
    // guessed it would offer a bid the API then refuses.
    let rebid_minor = if bid.outcome == "outbid" && bid.round_status == "open" {
        bid.leader_amount_minor
            .map(|leader| policy.minimum_to_displace(Money::from_minor(leader, currency)))
            .transpose()
            .map_err(service_unavailable)?
            .map_or(serde_json::Value::Null, |minimum| {
                serde_json::Value::from(minimum.minor())
            })
    } else {
        serde_json::Value::Null
    };
    Ok(serde_json::json!({
        "id": bid.id,
        "seller": bid.seller,
        "amount_minor": bid.amount_minor,
        "charged_minor": bid.charged_minor,
        "currency": bid.currency,
        "outcome": bid.outcome,
        "placed_at": bid.placed_at,
        "round_status": bid.round_status,
        "scheduled_close": bid.scheduled_close,
        "slot_id": bid.slot_id,
        // The exact money-state line, from the rail. `null` — never a cheerful default — when
        // there is no movement to read: an outbid recorded before the movement key existed.
        "money_state": money_state,
        "money_position": money_position,
        "rebid_minor": rebid_minor,
    }))
}

/// The seller's own market, as the public read states it: their lanes (spec 037 FR-017) and the
/// trial they offer.
async fn own_market(
    conn: &mut PgConnection,
    handle: &str,
    policy: &AuctionPolicy,
    trial_policy: &ever_now_plugin_trials::TrialPolicy,
) -> Result<Option<serde_json::Value>, (StatusCode, String)> {
    let concurrency = ever_now_plugin_profiles::store::concurrency(conn, handle)
        .await
        .map_err(service_unavailable)?;
    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .map_err(service_unavailable)?;
    let mut market = ever_now_plugin_auction::service::market_state_with(
        &mut tx,
        handle,
        OffsetDateTime::now_utc(),
        policy,
        concurrency,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;
    if let Some(listing) = market.as_mut()
        && let Some(trial) = crate::trials::offered(conn, handle, trial_policy).await?
    {
        listing["trial"] = trial;
    }
    Ok(market)
}

/// GET `/v1/my/overview` — the dashboard's one fetch: account, listing state, sales, purchases,
/// bids.
///
/// One endpoint rather than five, deliberately: the dashboard renders server-side in one pass,
/// and five round trips would be five chances to show a page that is half one moment and half
/// another.
///
/// # Errors
/// `503` without a database; `401` without a live session.
pub async fn overview(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<OverviewQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let account = request_account(&state, &headers)
        .await?
        .ok_or((StatusCode::UNAUTHORIZED, "no live session".to_owned()))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let policy = AuctionPolicy::defaults();

    // How many rows each panel is a PAGE of — see [`PANEL_LIMIT`] and `panel_json`.
    //
    // Declared here rather than returned from the tuple below because the seller branch is the
    // only one that can produce the sales figure, and an account with no handle has no sales to
    // count: zero is the honest answer for them, and it is also the answer a reader renders
    // nothing for.
    let mut sales_total: i64 = 0;
    let mut sales_next: Option<String> = None;
    // The seller side exists only once a handle does.
    let (listing, sales, profile, claims, board_hours) =
        if let Some(handle) = account.handle.as_deref() {
            let market = own_market(&mut conn, handle, &policy, &state.trial_policy).await?;
            let page = sales_panel(&mut conn, handle, query.sales_before.as_deref()).await?;
            let sales = page.rows;
            sales_total = page.total;
            sales_next = page.next;
            // The card, clicks included — this is the owner's read, the one place clicks belong.
            let profile = match ever_now_plugin_profiles::store::profile(&mut conn, handle)
                .await
                .map_err(service_unavailable)?
            {
                Some((card, links)) => Some(
                    crate::profiles::owner_card(&mut conn, &card, &links)
                        .await
                        .map_err(service_unavailable)?,
                ),
                None => None,
            };
            // Today's board standings — rank numbers that mirror the public board's ordering
            // exactly (`seller_positions` restates its tie-break for that reason).
            let positions = ever_now_plugin_ranks::seller_positions(
                &mut conn,
                handle,
                ever_now_plugin_ranks::day_of(OffsetDateTime::now_utc()),
            )
            .await
            .map_err(service_unavailable)?;
            let board_hours = board_hours_of(&mut conn, handle, state.checkout.as_ref()).await?;
            (
                market,
                Some(sales),
                profile,
                Some(positions),
                Some(board_hours),
            )
        } else {
            (None, None, None, None, None)
        };

    let buyer = buyer_panels(&mut conn, &account.id, &policy, &query).await?;
    let trials = ever_now_plugin_trials::store::waiting(
        &mut conn,
        &account.id,
        account.handle.as_deref(),
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)?;

    // The rank lane's two minima ride the payload rather than being restated in the dashboard.
    //
    // Both are rulings ($5 entry, D55; $5 climb, D90 as amended), and a ruling copied into a
    // client is a ruling that will one day be two numbers. They travel as SEPARATE fields for the
    // reason D90 §2 gives: they are equal today and the ruling explicitly reserves moving one
    // without the other, so a page that rendered `entry_minor` twice would mis-state that day.
    let rank_policy = ever_now_plugin_ranks::RankPolicy::defaults();

    // WHEN this picture was taken (spec 017 FR-002/FR-007).
    //
    // Read from the server clock at the end of assembly rather than at the start, so the stamp is
    // never earlier than the newest fact under it. A dashboard is a live picture of somebody's
    // money and it could not say how old it was: no page, and no agent reading this endpoint,
    // had any way to tell a fresh render from one a browser had held for an hour.
    //
    // 🛑 One instant for the whole payload, and that is a claim about this endpoint rather than a
    // simplification. `overview` is deliberately ONE fetch — the module doc says five round trips
    // would be five chances to show a page that is half one moment and half another — so a single
    // `as_of` is the truthful shape. The moment any panel is fetched separately it needs its own
    // stamp, and this field must NOT be stretched to cover it.
    //
    // Deliberately NOT accompanied by per-panel watermarks. A watermark is only worth having if
    // it is read off the newest row it describes, and these panels have no single column that
    // means "last changed" — a sale has a start, an end, a settlement and a release, and picking
    // one would publish a freshness claim that is wrong for four of the five states a row can be
    // in. An absent watermark is a gap; an invented one is a lie with a timestamp on it.
    let as_of = OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "account": { "id": account.id, "email": account.email, "handle": account.handle },
        "schema_version": OVERVIEW_SCHEMA_VERSION,
        "as_of": as_of,
        "listing": listing,
        // What the attention strip says about trials (spec 040): applications to answer as a
        // seller, approved ones to pay for as an applicant.
        "trials": { "to_decide": trials.to_decide, "to_pay": trials.to_pay },
        "sales": sales,
        "purchases": buyer.purchases,
        "bids": buyer.bids,
        // What each list above is a PAGE of. A sibling object rather than three fields folded
        // into the arrays, because an array cannot carry a fact about itself and a reader that
        // ignores this object still gets exactly the payload it had before.
        "panels": {
            // `sales` is null for an account with no handle, and this says the same thing in
            // numbers: nothing shown, nothing withheld.
            "sales": panel_json(sales.as_ref().map_or(0, Vec::len), sales_total, sales_next),
            "purchases": buyer.purchases_panel,
            "bids": buyer.bids_panel,
        },
        "profile": profile,
        "claims": claims,
        // `null` for an account with no handle: they have no board standing to cap, which is a
        // different statement from a standing of zero and the reader renders nothing for it.
        "board_hours": board_hours,
        "rank_policy": {
            "entry_minor": rank_policy.entry_minor,
            "top_up_minor": rank_policy.top_up_minor,
            // The fee the claim lane charges, as basis points: zero, because D115 rules a rank
            // claim carries none (a $5 rank costs $5). Kept on the wire as a zero so the claim
            // form's preview, which multiplies by it, shows the amount alone.
            "buyer_fee_bps": 0,
            "currency": "USD",
        },
    })))
}
