// SPDX-License-Identifier: Apache-2.0
//! The cross-tag boards over HTTP: the home page's global daily board, the all-time board, the
//! frozen day archive, and the tag index — all read from the REAL claims (`p_ranks.claim`), not
//! the synthetic corpus.
//!
//! # Composition, not a join across plugins
//!
//! A board row carries three disclosures (D48): what the seller paid to appear, the time they
//! have delivered, and what they have earned. Those live with three owners — the ranks plugin,
//! the auction plugin, and the ledger — and plugins never reach into each other's tables (T4:
//! no sibling edges). This module is the composition root doing the composing: one call to each
//! owner, zipped by seller. Three indexed queries for a 50-row page.

use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use ever_now_plugin_auction::store::{seller_hours_by_buyer, seller_stats};
use ever_now_plugin_ranks::{
    BoardRow, RankPolicy, all_time_board, board_totals, board_totals_all, day_of, days,
    global_board, rank_preview, tag_holders, tag_index, tag_index_size, tag_ranks, tag_totals,
    tags_by_name,
};
use ever_now_plugin_risk::board_hours::counted_hours;
use serde::Deserialize;
use sqlx::Row as _;
use time::{Date, Duration, OffsetDateTime, format_description::well_known::Iso8601};

use crate::AppState;
// `RESORT_POOL` and `Sort` are the TAG board's, deliberately reused rather than re-declared: the
// three orderings and the depth at which a re-sort truncates are one product rule, and a second
// copy on this side is a second thing that can grow a fourth ordering — or a different bound — on
// one surface only. Paid rank is served straight from the claims index; hours and earnings live
// with other owners and can only be ordered after enrichment, which is what the pool is for.
use crate::board::{BOARD_TAGS, BoardLink, BoardTagRank, RESORT_POOL, Sort, seller_cards};
use crate::board_filter::{BoardFilter, Population};
use crate::claims::BoardQuery;

/// Rows a board page renders — the page budget is ≤25 server-rendered cards per board page,
/// and the measurement matrix priced the difference: at 50 rows the board pages' HTML put their
/// mobile LCP past the ≥98 gate purely on bytes-in-the-stream. 25 is the ruled budget, not a
/// guess.
const ROWS: i64 = 25;

/// The largest page a caller may ask a global board for (D114).
const MAX_PER_PAGE: i64 = 100;

/// The currency an earned row states, when its board has no paid row to take one from. Every
/// listing and every claim is in it today; D72 rules out converting between currencies anyway.
const EARNED_ROW_CURRENCY: &str = "USD";

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// One enriched board row: rank spend from the ranks plugin, track record from the auction
/// plugin, earnings from the ledger, and the seller's own card from the profiles plugin.
#[derive(Debug, serde::Serialize)]
struct EnrichedRow {
    rank: i64,
    seller: String,
    paid_minor: i64,
    currency: String,
    seconds_sold: i64,
    /// **The hours that COUNT for board standing** (D10, spec 019 FR-042), in seconds.
    ///
    /// D10 rules that one buyer may be at most half of a seller's counted board hours. That is an
    /// allocation, not a verdict: a seller with one client is not a cheat, so their money, their
    /// fees and their fulfilment are untouched (FR-041) and what changes is how much of the record
    /// the BOARD leans on. Equal to `seconds_sold` for the ordinary seller with a spread of
    /// clients, and that equality is the common case rather than the exception.
    seconds_counted: i64,
    /// What the cap removed — `seconds_sold - seconds_counted`, `0` when the rule did not bite.
    ///
    /// Stated rather than left to subtraction because it is the number an appeal is ABOUT, and a
    /// seller reading "we counted 40 of your 120 hours" is owed the 80 as a figure we published.
    seconds_withheld: i64,
    /// Seconds this board did NOT count because the buyer is the seller (spec 019 FR-041).
    ///
    /// Separate from `seconds_withheld`, which is everything uncounted for any reason, because the
    /// two are different statements. The cap says a record is concentrated in one client, which is
    /// not misconduct; this says a sale was to oneself, which is. One figure for both would tell an
    /// honest seller with one big client the same thing it tells somebody paying themselves.
    ///
    /// `0` on a deployment whose rail records no card identity — not because nobody is linked but
    /// because nothing was recorded to compare. The rail says which it is, at boot, by name.
    seconds_excluded: i64,
    /// Whether one buyer's share was trimmed — FR-041's *visible reason*, as a fact on the row.
    hours_capped: bool,
    /// The definition version the two figures above were computed under.
    ///
    /// FR-042 requires the residual and tie rules to be documented by version. A standing that
    /// cannot say which definition produced it cannot be regenerated, compared across a change, or
    /// argued with — so it rides on the row rather than living in a changelog.
    hours_definition: &'static str,
    earned_minor: i64,
    /// **The earnings that COUNT for board standing** (spec 019 FR-041), in minor units.
    ///
    /// `earned_minor` above is the MONEY FACT and does not move: the sale happened, the buyer
    /// paid, the fees were taken, and the seller's own wallet shows every cent of it. This says
    /// how much of that record the BOARD leans on — and a sale bought from an account this market
    /// records as the seller's own carries none. Equal to `earned_minor` for the ordinary seller,
    /// which is nearly all of them.
    ///
    /// `?sort=earned` orders on THIS, for the same reason `?sort=hoursSold` orders on counted
    /// hours: a board that published a withholding and then seated people by the money it says
    /// does not count would be ranking around its own disclosure.
    earned_counted_minor: i64,
    /// What was withheld, and where it came from: earnings from buyers the rail records as the
    /// seller's own. Published rather than left to subtraction, because it is the figure an appeal
    /// is about.
    ///
    /// `0` on a deployment whose rail records no card identity — not because nobody is linked but
    /// because nothing was recorded to compare. The rail says which it is, at boot, by name.
    ///
    /// 🛑 **NOT the money twin of `seconds_excluded`**, and no copy may present the two as two
    /// views of one number. A refunded sale keeps its settle credit here — a refund posts nothing
    /// at all on the seller's account — and is dropped from the hours entirely, because the
    /// per-buyer hours read filters refunded sales out. They describe different sale sets.
    earned_excluded_minor: i64,
    /// Of `earned_counted_minor`, the part no payer could be named for — a subset, not a third
    /// term.
    ///
    /// Zero on every row today: every earned entry carries exactly one payable sibling. Carried
    /// anyway, because the day it is not zero is the day this figure stopped being computable, and
    /// a disclosure that hides its own remainder is how a withheld figure quietly becomes a guess.
    earned_unattributed_minor: i64,
    /// The definition version the three figures above were computed under (FR-042).
    earned_definition: &'static str,
    /// The block the seller sells, in nanoseconds; `null` when they list nothing right now.
    block_nanos: Option<i64>,
    /// The name the seller writes above their market; `null` renders `@handle`.
    display_name: Option<String>,
    /// Their description, already cut to `board::BOARD_BIO_CHARS`.
    bio: Option<String>,
    /// Their PUBLISHED links, at most `board::BOARD_LINKS` — the gate lives in the profiles
    /// store's bulk read, not here.
    links: Vec<BoardLink>,
    /// The boards this seller ranked on, at most `board::BOARD_TAGS`, in the tag board's shape —
    /// the row's tags line. See [`attach_tags`] for which boards, and when a rank is `null`.
    tags: Vec<BoardTagRank>,
    /// How many buyers this seller serves at once (D56), from their own card; 1 by default.
    ///
    /// On the wire and in the type, but NOT rendered on the home board: its columns are the
    /// three D48 signals, and adding a fourth is a layout decision about the front page rather
    /// than an API one. The tag board renders the ×N marker today. What matters here is that the
    /// number is the seller's, so whichever surface renders it next renders a fact.
    concurrency: i32,
    /// D115's **Pro** badge: this seller's counted sales in the calendar month before the board's
    /// day passed $1,000 (FR-010; counted as the boards count earnings, FR-041). Server-rendered
    /// beside the agent badge; the live patcher never inserts it.
    pro: bool,
    /// The row's badges in render order (spec 031 FR-007, FR-014): kind, then Operated or
    /// Automated, then Pro. Derived in [`attach_pro`], once both the card and Pro are known.
    badges: Vec<&'static str>,
    /// What [`Self::badges`] is derived from; never on the wire.
    #[serde(skip)]
    badge_facts: ever_now_plugin_profiles::badges::BadgeFacts,
    /// Who answers for this agent or team, or `null` (spec 031 FR-011) — the profile's
    /// `operated_by`, read from every published link before [`Self::links`] was capped.
    operated_by: Option<crate::board::OperatedBy>,
    /// How a team's price is meant (spec 037 FR-021): `{mode, badge, sentence}` from the listing's
    /// billing mode, the same words the seller page, the quote and the receipt print, or `null` when
    /// the listing names none. Read for the shown rows only, after the cut.
    billing: serde_json::Value,
    /// `human`, `agent` or `team`, from the seller's OWN declaration on their profile card (D54.3).
    ///
    /// Every row carries it, not only the section heading above the list: a reader who takes a row
    /// out of the page (an embed, a search result, this very JSON) still gets the species, and
    /// these boards answer the question the same way the tag board does.
    ///
    /// Falls back to the market the rows were read from for a seller who never wrote a card, the
    /// same rule `board.rs` holds — one rule, spelled once per surface because the two responses
    /// are composed separately.
    kind: String,
    /// **When this seller was first ranked** in this segment, RFC3339 UTC.
    ///
    /// These boards are cross-tag, so it is the earliest of the seller's boards' first
    /// appearances — the honest reading of "since when has this name been on Ever Now's board".
    ///
    /// `null` for a claim row written before `p_ranks.tenure` existed and never re-claimed. A
    /// reader renders nothing for it: a board that invented a date would be worse than one that
    /// says nothing, and the ranks crate's `TENURE_BACKFILL_SQL` is how the gap closes.
    ranked_since: Option<String>,
    /// **When the standing this row shows last moved**, RFC3339 UTC — the latest claim among the
    /// rows summed here. On a frozen day that is the last claim OF THAT DAY, never one placed
    /// since, so the archive keeps saying what it said when the day closed.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_claimed_at: Option<String>,
    /// **How many different buyers this seller's delivered time went to** — D10's *"sold to N
    /// distinct buyers displayed beside the rate"*, on the surface where a stranger meets the
    /// market for the first time.
    ///
    /// The front page carried `1,232h · $688,275` with no denominator, which is indistinguishable
    /// from the same two figures produced by a single counterparty. The tag board carried the
    /// same gap. Both are fixed from one place — `seller_stats` — for the same reason the cards
    /// are: two surfaces computing one disclosure is two surfaces that can disagree about it.
    distinct_buyers: i64,
    /// **Whether this seller has paused time sales** (D43 rule 4: boards still show them,
    /// labelled honestly).
    ///
    /// A fact about the seller NOW, not about the day this row covers — which is why the frozen
    /// `/daily/{date}` pages render the rows without the label, while today's board and the
    /// all-time board show it: a pause today says nothing about a day that has already settled.
    /// The field travels on every response so the decision stays with the surface that knows
    /// which kind of board it is drawing.
    paused: bool,
    /// Which section of a global board the row is in, `"paid"` or `"earned"` (D114). Every
    /// global board carries it — today's, all-time, and a closed day's.
    #[serde(skip_serializing_if = "Option::is_none")]
    basis: Option<&'static str>,
    /// The seller's counted earnings settled in the board's span (D114) — the UTC day on a day
    /// board, every day on the all-time board — in minor units. What an earned rank is ordered by.
    #[serde(skip_serializing_if = "Option::is_none")]
    span_earned_minor: Option<i64>,
}

/// Reads the board in the ordering asked for, and returns the rows at `page`'s positions in it.
///
/// The three owners are composed exactly as before — rank spend from the ranks plugin, delivery
/// from the auction plugin, earnings from the ledger, cards from the profiles plugin. `sort` is
/// honoured (D56) and the CARDS are read after the cut rather
/// than before it: on a sorted view `rows` is the 1,000-row pool, and reading a thousand cards and
/// their links to render twenty-five of them would make the busiest page in the product pay for
/// the ordering. The two cheap integer batches are what the pool was sized for. Same reasoning,
/// same position, as `board.rs`.
///
/// 🔑 **`rank` is never renumbered.** It is the paid position the ranks plugin assigned, and it
/// travels with the seller through the re-sort. A `#` recomputed from the sorted order would be a
/// rank nobody bought, on the board whose whole disclosure is that rank IS what was paid.
#[expect(
    clippy::too_many_lines,
    reason = "one row literal, every board field beside the batch it comes from"
)]
async fn enrich(
    conn: &mut sqlx::PgConnection,
    rows: Vec<BoardRow>,
    market: &str,
    sort: Sort,
    // The rows to return, as positions in the sorted order. Only these are carded and tagged.
    page: core::ops::Range<usize>,
    // The rail's storage half, when this deployment has one — the only thing that can answer
    // FR-040's question. `None` is a deployment with no checkout at all, where no exclusion is
    // computable and none is claimed.
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    // The day whose boards the tags line names; `None` on the all-time board.
    tags_day: Option<Date>,
) -> Result<Vec<EnrichedRow>, (StatusCode, String)> {
    let sellers: Vec<String> = rows.iter().map(|row| row.seller.clone()).collect();
    let stats = seller_stats(conn, &sellers)
        .await
        .map_err(service_unavailable)?;
    let stats: HashMap<String, ever_now_plugin_auction::store::SellerStats> =
        stats.into_iter().map(|s| (s.seller.clone(), s)).collect();
    let by_buyer = seller_hours_by_buyer(conn, &sellers)
        .await
        .map_err(service_unavailable)?;
    // The same composition the tag board uses, for the same reason it is shared: two surfaces
    // deriving one disclosure separately is how they come to disagree about it.
    let counted = crate::board::counted_page(conn, checkout, &sellers, &by_buyer)
        .await
        .map_err(service_unavailable)?;

    let keys: Vec<String> = sellers.iter().map(|s| format!("seller:{s}")).collect();
    let earned: HashMap<String, i64> = ever_now_ledger::credited_totals(conn, &keys)
        .await
        .map_err(service_unavailable)?
        .into_iter()
        .collect();

    let mut enriched: Vec<EnrichedRow> = rows
        .into_iter()
        .map(|row| {
            let seller_stats = stats.get(&row.seller);
            let seconds_sold = seller_stats.map_or(0, |s| s.seconds_sold);
            // D10's cap, applied where the two owners meet. The per-buyer split comes from the
            // auction plugin and the arithmetic from the risk plugin; neither may call the other.
            //
            // A seller absent from the map has no settled sales, and `counted_hours(&[])` answers
            // zero counted from zero delivered — the same thing the empty vector would say, with
            // one fewer row read.
            let counted = counted.get(&row.seller);
            let hours = counted.map_or_else(|| counted_hours(&[]), |counted| counted.hours);
            let block = seller_stats.map(|s| s.block_nanos);
            let earned_minor = earned
                .get(&format!("seller:{}", row.seller))
                .copied()
                .unwrap_or(0);
            EnrichedRow {
                rank: row.rank,
                seller: row.seller,
                paid_minor: row.paid_minor,
                currency: row.currency,
                seconds_sold,
                seconds_counted: hours.counted_seconds,
                // Everything the board did NOT count, for any reason — see the tag board's note.
                seconds_withheld: seconds_sold - hours.counted_seconds,
                seconds_excluded: counted.map_or(0, |counted| counted.excluded_seconds),
                hours_capped: hours.capped,
                hours_definition: hours.definition,
                earned_minor,
                // FR-041's earned partition. `earned_minor` above is the money fact and is never
                // filtered; these three say how much of it the board leans on. Both absences lead
                // to the same place and for the same reason — a seller `counted_page` never saw,
                // and a deployment whose rail records no card identity, have each had no rule
                // applied to them, so the whole of the figure counts.
                earned_counted_minor: crate::board::earned_counted_or_full(counted, earned_minor),
                earned_excluded_minor: counted
                    .map_or(0, crate::board::Counted::earned_excluded_minor),
                earned_unattributed_minor: counted
                    .map_or(0, crate::board::Counted::earned_unattributed_minor),
                earned_definition: crate::board::EARNED_DEFINITION,
                block_nanos: block,
                // The card fields are filled in after the cut below — see this function's note.
                display_name: None,
                bio: None,
                links: Vec::new(),
                tags: Vec::new(),
                concurrency: 1,
                pro: false,
                badges: Vec::new(),
                badge_facts: ever_now_plugin_profiles::badges::BadgeFacts::default(),
                operated_by: None,
                billing: serde_json::Value::Null,
                // The FALLBACK only, overwritten below from the seller's own card: a seller who
                // has written no card has declared nothing, and the board they paid onto is the
                // closest thing to a declaration they have made.
                kind: market.to_owned(),
                // FR-041: after the linkage filter, from the same list the hours came from.
                distinct_buyers: counted.map_or(0, |counted| counted.buyers),
                paused: seller_stats.is_some_and(|s| s.paused),
                // Straight through from the ranks plugin — the same owner that produced the row,
                // so unlike the batches above this costs no extra query. They travel WITH the
                // seller through the sort below, never with the position.
                ranked_since: row.ranked_since,
                last_claimed_at: Some(row.last_claimed_at),
                basis: None,
                span_earned_minor: None,
            }
        })
        .collect();

    match sort {
        Sort::PaidRank => {} // already ordered by the claims index, and `rank` says so
        // COUNTED hours, not delivered — which is the whole of D10's consequence. A board that
        // ordered by delivered hours would seat a seller above their neighbours on hours the same
        // ruling says do not count, and the cap would be a number we published while ranking
        // around it. Delivered breaks the tie, so two sellers the cap treats alike still order by
        // the larger record rather than arbitrarily.
        Sort::HoursSold => enriched.sort_by_key(|row| {
            (
                core::cmp::Reverse(row.seconds_counted),
                core::cmp::Reverse(row.seconds_sold),
            )
        }),
        // COUNTED earnings — the tag board spells the reasoning; both surfaces order the same
        // way because  records what it cost the last time two board surfaces did not.
        Sort::Earned => enriched.sort_by_key(|row| {
            (
                core::cmp::Reverse(row.earned_counted_minor),
                core::cmp::Reverse(row.earned_minor),
            )
        }),
    }
    enriched.truncate(page.end);
    enriched.drain(..page.start.min(enriched.len()));

    // The fourth owner, composed through the SAME helper the tag board uses, so the two surfaces
    // cannot end up disagreeing about what a seller published. Bounded by the page on every
    // ordering because the cut has already happened.
    let shown: Vec<String> = enriched.iter().map(|row| row.seller.clone()).collect();
    let mut cards = seller_cards(conn, &shown)
        .await
        .map_err(service_unavailable)?;
    for row in &mut enriched {
        // `remove` rather than `get`, and safe because every board query here groups by seller:
        // one row per seller, so no second row can find the entry already taken.
        if let Some(card) = cards.remove(&row.seller) {
            row.display_name = card.display_name;
            row.bio = card.bio;
            row.links = card.links;
            row.concurrency = card.concurrency;
            row.badge_facts = card.badge_facts;
            row.operated_by = card.operated_by;
            // The seller's declaration wins; the market fallback set above is what a seller who
            // has written no card has said instead. Guarded on non-empty so a card row that
            // somehow holds no kind cannot blank a public disclosure.
            if !card.kind.is_empty() {
                row.kind = card.kind;
            }
        }
    }
    attach_tags(conn, &mut enriched, market, tags_day).await?;
    Ok(enriched)
}

/// Fills each row's `tags`, after the cut for the same reason the cards are read there.
///
/// On a day board, the boards the seller held THAT day, each with the rank held there — the tag
/// board's own arithmetic (`tag_ranks`), so a number cannot contradict the board it names. A
/// seller who held none that day (an earned row, which made no claim) falls back to every board
/// they had paid onto by then, unranked; so does every row of the all-time board (`day` `None`).
/// A sum across days has no position, and `null` says so rather than inventing one. Bounding the
/// fallback by the day is what keeps a closed day's rows frozen.
///
/// The unscoped boards only, whatever the board's locale: a tag links to its unscoped board.
async fn attach_tags(
    conn: &mut sqlx::PgConnection,
    rows: &mut [EnrichedRow],
    market: &str,
    day: Option<Date>,
) -> Result<(), (StatusCode, String)> {
    let shown: Vec<String> = rows.iter().map(|row| row.seller.clone()).collect();
    let mut held: HashMap<String, Vec<BoardTagRank>> = HashMap::new();
    if let Some(day) = day {
        let ranked = tag_ranks(conn, &shown, market, day, BOARD_TAGS)
            .await
            .map_err(service_unavailable)?;
        for (seller, positions) in ranked {
            let tags = positions
                .into_iter()
                .map(|position| BoardTagRank {
                    tag: position.tag,
                    rank: Some(position.rank),
                })
                .collect();
            held.insert(seller, tags);
        }
    }
    let bare: Vec<String> = shown
        .into_iter()
        .filter(|seller| !held.contains_key(seller))
        .collect();
    let totals = tag_totals(conn, &bare, market, day, BOARD_TAGS)
        .await
        .map_err(service_unavailable)?;
    for (seller, tags) in totals {
        let tags = tags
            .into_iter()
            .map(|tag| BoardTagRank { tag, rank: None })
            .collect();
        held.insert(seller, tags);
    }
    for row in rows {
        row.tags = held.remove(&row.seller).unwrap_or_default();
    }
    Ok(())
}

/// One page of a global board as D114 composes it, and what the page needs to say about it.
struct Composed {
    rows: Vec<EnrichedRow>,
    /// Rows across both sections and every page.
    total_rows: i64,
    page: i64,
    per_page: i64,
    /// The market's counted earnings settled in the span — every seller's, paid or not. A day
    /// board's "earned that day" counter, the all-time board's lifetime one.
    earned_minor: i64,
    /// The market's time sold in the span, as `(seconds_sold, seconds_counted)` — the "time sold"
    /// counter (`earned_pool::Pool::seconds_sold` defines both). `None` on a locale-scoped board:
    /// a sale carries no locale, so a locale's time sold is not a figure anybody recorded, and a
    /// tile reading zero there would be "unknown" dressed as a fact.
    seconds: Option<(i64, i64)>,
    /// What a filtered board searched (spec 036 FR-010); `None` on an unfiltered one.
    population: Option<Population>,
}

/// D114: a global board is everyone who paid for rank in the span, by what they paid, then every
/// other seller of the market with counted earnings settled in the span, by those earnings — and
/// one page of that. The span is `[since, until)`: today and a closed day start at their midnight,
/// a closed day also ends at the next one, and the all-time board is open on both sides.
///
/// `paid` is the paid section as the ranks plugin numbered it. The earned section continues its
/// numbering, so the two read as one ranking. On `?sort=hours|earned` both sections are ordered
/// together by that figure (D114 left it open; it is the same population, re-ordered), and the
/// `rank` each seller holds still travels with them.
///
/// Earned rows carry no locale, because the ledger records none, so they join the unscoped board
/// only: a locale-scoped board stays paid-only rather than being joined by earners who never chose
/// that locale.
///
/// A filter (spec 036) narrows the two sections together, AFTER their ranks are numbered: the top
/// [`RESORT_POOL`] rows of the board are searched, every row keeps its rank, and the pages are cut
/// from what matched (FR-005). The empty filter is no step at all (FR-004).
async fn compose(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    query: &BoardQuery,
    paid: Vec<BoardRow>,
    since: Option<OffsetDateTime>,
    until: Option<OffsetDateTime>,
    filter: &BoardFilter,
) -> Result<Composed, (StatusCode, String)> {
    let checkout = state.checkout.as_ref();
    let per_page = query.per_page.unwrap_or(ROWS).clamp(1, MAX_PER_PAGE);
    let page = query.page.unwrap_or(1).max(1);

    // The span's earners, from the cache (`earned_pool`): the aggregation behind them is the most
    // expensive read on this page, and it can only change when earnings move. A span that has not
    // begun has earned nothing, and is not computed: its key is one anybody can mint by asking
    // for a future date.
    let begun = since.is_none_or(|start| start <= OffsetDateTime::now_utc());
    let pool = if query.locale.is_empty() && begun {
        state
            .earned_pools
            .get(conn, checkout, query.market.column_value(), since, until)
            .await
            .map_err(service_unavailable)?
    } else {
        std::sync::Arc::default()
    };
    let tags_day = since.map(OffsetDateTime::date);
    let span = &pool.span;
    let earned_minor = pool.total_minor;
    let seconds = query
        .locale
        .is_empty()
        .then_some((pool.seconds_sold, pool.seconds_counted));

    let (mut all, basis) = paid_then_earned(paid, &pool.earners);
    let population = crate::board_filter::narrow(
        conn,
        filter,
        &mut all,
        |row| row.seller.as_str(),
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)?;
    let total_rows = i64::try_from(all.len()).unwrap_or(i64::MAX);
    let offset = page.saturating_sub(1).saturating_mul(per_page);
    let skip = usize::try_from(offset).unwrap_or(usize::MAX);
    let take = usize::try_from(per_page).unwrap_or(usize::MAX);

    let mut rows = if query.sort == Sort::PaidRank {
        // Paid rank is the order the rows are already in, so only the page is enriched.
        let slice: Vec<BoardRow> = all.into_iter().skip(skip).take(take).collect();
        enrich(
            conn,
            slice,
            query.market.column_value(),
            Sort::PaidRank,
            0..take,
            checkout,
            tags_day,
        )
        .await?
    } else {
        // The other orderings need every row's figure before any page can be cut.
        enrich(
            conn,
            all,
            query.market.column_value(),
            query.sort,
            skip..skip.saturating_add(take),
            checkout,
            tags_day,
        )
        .await?
    };
    for row in &mut rows {
        row.basis = basis.get(&row.seller).copied();
        row.span_earned_minor = Some(span.get(&row.seller).copied().unwrap_or(0));
        if row.basis == Some("earned") {
            row.last_claimed_at = None;
        }
    }
    attach_pro(conn, state, &mut rows, since).await?;
    Ok(Composed {
        rows,
        total_rows,
        page,
        per_page,
        earned_minor,
        seconds,
        population,
    })
}

/// D114's two sections as one ranking: the paid rows as the ranks plugin numbered them, then every
/// earner who did not also pay, numbered on from the last paid rank — and which section each seller
/// is in. Earned rows state the paid section's currency, or [`EARNED_ROW_CURRENCY`] on a board with
/// no paid row.
fn paid_then_earned(
    paid: Vec<BoardRow>,
    earners: &[(String, i64)],
) -> (Vec<BoardRow>, HashMap<String, &'static str>) {
    let paid_sellers: HashSet<&str> = paid.iter().map(|row| row.seller.as_str()).collect();
    let earners: Vec<(String, i64)> = earners
        .iter()
        .filter(|(handle, _)| !paid_sellers.contains(handle.as_str()))
        .cloned()
        .collect();
    let paid_count = i64::try_from(paid.len()).unwrap_or(i64::MAX);
    let currency = paid.first().map_or_else(
        || EARNED_ROW_CURRENCY.to_owned(),
        |row| row.currency.clone(),
    );
    let mut basis: HashMap<String, &'static str> = HashMap::new();
    for row in &paid {
        basis.insert(row.seller.clone(), "paid");
    }
    let mut all = paid;
    for (position, (seller, _)) in (1_i64..).zip(earners) {
        basis.insert(seller.clone(), "earned");
        all.push(BoardRow {
            rank: paid_count.saturating_add(position),
            seller,
            paid_minor: 0,
            currency: currency.clone(),
            ranked_since: None,
            last_claimed_at: String::new(),
        });
    }
    (all, basis)
}

/// D115's Pro badge for the rows sent, as of the board's own day: a closed day keeps the badges it
/// had (FR-040), and the all-time board (no `since`) reads today's. Each row's whole badge set
/// (spec 031) is derived here too, because Pro is the last fact it needs.
///
/// # Errors
/// `503` on storage failure.
async fn attach_pro(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    rows: &mut [EnrichedRow],
    since: Option<OffsetDateTime>,
) -> Result<(), (StatusCode, String)> {
    let shown: Vec<String> = rows.iter().map(|row| row.seller.clone()).collect();
    let at = since.unwrap_or_else(OffsetDateTime::now_utc);
    let pro = crate::fees::pro_sellers(conn, state, &shown, at)
        .await
        .map_err(service_unavailable)?;
    let mut billing = crate::board::billing_badges(conn, &shown)
        .await
        .map_err(service_unavailable)?;
    for row in rows {
        row.pro = pro.contains(&row.seller);
        // Here, after Pro, because the set is derived from it and from the card's facts.
        row.badges = crate::operated::badges(&row.kind, row.badge_facts, row.pro);
        row.billing = billing
            .remove(&row.seller)
            .unwrap_or(serde_json::Value::Null);
    }
    Ok(())
}

/// A global board's `totals`: the ranks and the money paid onto the board, the market's counted
/// earnings in the span, and (unscoped boards only) the market's time sold in the span.
///
/// One function for the three boards, so today's, a closed day's and the all-time counters cannot
/// come to disagree about what `totals` carries.
fn totals_json(
    totals: &ever_now_plugin_ranks::BoardTotals,
    composed: &Composed,
) -> serde_json::Value {
    let mut out = serde_json::json!({
        "claims": totals.claims,
        "paid_minor": totals.paid_minor,
        "earned_minor": composed.earned_minor,
    });
    if let (Some((sold, counted)), Some(object)) = (composed.seconds, out.as_object_mut()) {
        // FR-041 applied, D10's cap not: the market's time sold. See `earned_pool::Pool`.
        object.insert("seconds_sold".to_owned(), sold.into());
        // The same seconds under D10's cap, per seller over the span.
        object.insert("seconds_counted".to_owned(), counted.into());
    }
    out
}

/// GET `/v1/boards/today` — the global daily board (the home page's default view, D48).
///
/// Exactly `/v1/boards/{date}` for today's UTC date — one composition, so the front page and the
/// day archive cannot describe the same day two ways.
///
/// # Errors
/// `503` without a database.
pub async fn today(
    State(state): State<AppState>,
    Query(query): Query<BoardQuery>,
    // Every parameter again, as pairs, for the filter's own parse — see `board::tag_board`.
    Query(pairs): Query<Vec<(String, String)>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Spec 036: parsed and refused before the database is touched (FR-002, FR-003). Today's board
    // is the one global board the filters are offered on; a closed day and the all-time board are
    // not (OP-036-3), so `for_date` and `all_time` never parse them.
    let filter = BoardFilter::parse(
        pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )?;
    filter.refuse_on(query.market)?;
    board_for_day(&state, &query, day_of(OffsetDateTime::now_utc()), &filter).await
}

/// GET `/v1/boards/all` — the all-time global board.
///
/// # Errors
/// `503` without a database; `422` for a board filter (spec 036), which this board does not take.
pub async fn all_time(
    State(state): State<AppState>,
    Query(query): Query<BoardQuery>,
    Query(pairs): Query<Vec<(String, String)>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Spec 036 OP-036-3: no filter here, and one given is refused rather than ignored.
    crate::board_filter::refuse_any(
        pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let market = query.market.column_value();
    let paid = all_time_board(&mut conn, &query.locale, market, RESORT_POOL)
        .await
        .map_err(service_unavailable)?;
    let composed = compose(
        &mut conn,
        &state,
        &query,
        paid,
        None,
        None,
        &BoardFilter::default(),
    )
    .await?;
    // The all-time counters: every claim and every payment onto this board on any day, counted
    // earnings settled ever and time sold ever — the same figures as a day's board, over all of
    // time: the all-time board totals every payment for ranks ever made.
    let totals = board_totals_all(&mut conn, &query.locale, market)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "scope": "all",
        "market": query.market,
        "locale": query.locale,
        // The ordering the rows are actually in, echoed like `market` and for the same reason: a
        // cached or embedded response has to be self-describing rather than depending on the
        // request that produced it, and "which column is this sorted by" is exactly the sort of
        // thing a reader of the JSON alone cannot otherwise know.
        "sort": query.sort,
        "page": composed.page,
        "per_page": composed.per_page,
        "total_rows": composed.total_rows,
        "totals": totals_json(&totals, &composed),
        "entries": composed.rows,
    })))
}

/// GET `/v1/boards/{date}` — one UTC day's board, composed exactly as today's is (D114), and
/// frozen once the day closes (D48, FR-040).
///
/// # Errors
/// `503` without a database; `422` for a date that is not ISO-8601, or for a board filter (spec
/// 036), which a day's board does not take.
pub async fn for_date(
    State(state): State<AppState>,
    Path(date): Path<String>,
    Query(query): Query<BoardQuery>,
    Query(pairs): Query<Vec<(String, String)>>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Spec 036 OP-036-3: a closed day is frozen, and a filter on it is refused, not ignored.
    crate::board_filter::refuse_any(
        pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )?;
    let day = Date::parse(&date, &Iso8601::DEFAULT).map_err(|_| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("`{date}` is not a date (want YYYY-MM-DD)"),
        )
    })?;
    board_for_day(&state, &query, day, &BoardFilter::default()).await
}

/// One UTC day's global board: the day's paid section, then its earned section, one page of it.
///
/// A closed day's earned span ends at the next midnight, so a settlement posted after the day
/// closed cannot reach its board; today's is open above, like the front page's. Everything ELSE a
/// row carries — the track record, the card, the pause — describes the seller now, on every board.
async fn board_for_day(
    state: &AppState,
    query: &BoardQuery,
    day: Date,
    // Spec 036's filter, already parsed and checked against the market; empty on every board but
    // today's, and empty is the board exactly as it was (FR-004).
    filter: &BoardFilter,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // The whole paid section, as deep as the re-sort pool: a page past the first, and the earned
    // section's first rank, both need to know how many sellers paid.
    let market = query.market.column_value();
    let paid = global_board(&mut conn, &query.locale, market, day, RESORT_POOL)
        .await
        .map_err(service_unavailable)?;
    let since = day.midnight().assume_utc();
    let closed = day < day_of(OffsetDateTime::now_utc());
    let until = closed.then(|| since + Duration::DAY);
    let composed = compose(&mut conn, state, query, paid, Some(since), until, filter).await?;
    // The counter pair travels WITH the rows it counts, from the same connection and the same
    // day: a page that fetched its totals separately could render a count that its own rows
    // contradict. `entries` is one page; `totals` is the whole board, which is the only reason
    // the pair is worth sending at all. `earned_minor` joins them under D114, over the same span
    // as the rows' earned section and the whole market rather than the page, and `seconds_sold`
    // beside it: the market's time sold that day, from the same cached pass.
    let totals = board_totals(&mut conn, &query.locale, market, day)
        .await
        .map_err(service_unavailable)?;
    let mut body = serde_json::json!({
        "scope": day.to_string(),
        "market": query.market,
        "locale": query.locale,
        // Echoed for the same reason `market` is — see the all-time board above. The counters
        // below are UNAFFECTED by it: totals count the whole board, and an ordering changes which
        // rows are shown, never how many there are or what was paid onto it.
        "sort": query.sort,
        "page": composed.page,
        "per_page": composed.per_page,
        "total_rows": composed.total_rows,
        "totals": totals_json(&totals, &composed),
        "entries": composed.rows,
    });
    // Spec 036 FR-010, on a filtered board only: an unfiltered one carries neither key, so its
    // bytes are the ones it always sent (FR-004). `totals` stays the whole board's, like an
    // ordering; `total_rows` above is the matched rows, because it is what the pages are cut from.
    if let (Some(population), Some(object)) = (composed.population, body.as_object_mut()) {
        object.insert("filters".to_owned(), serde_json::json!(filter));
        object.insert("population".to_owned(), serde_json::json!(population));
    }
    Ok(Json(body))
}

/// Rank-preview query parameters: a board, and the day-total to quote against it.
#[derive(Debug, Deserialize)]
pub struct PreviewQuery {
    /// `human` (default), `agent` or `team` — the tag board's enum, so an unknown market is a
    /// `400` rather than a quote against a board that cannot exist.
    #[serde(default = "crate::board::default_market")]
    pub market: crate::board::Market,
    /// Locale scope; omitted = the unscoped board.
    #[serde(default)]
    pub locale: String,
    /// The day-total to quote, minor units. Defaults to the entry price, which is what the home
    /// page's widget shows before a visitor has typed anything.
    #[serde(default)]
    pub amount_minor: Option<i64>,
}

/// GET `/v1/boards/preview` — what rank a day-total would hold on today's global board.
///
/// The claim widget's quote, and the reason it is a server round trip
/// rather than arithmetic in the browser: the page renders the top 25, so a browser can only
/// answer "somewhere below 25th" for every amount under the last row — which is the answer for
/// most first-time claimants, and the least useful moment to be vague. The server counts the
/// whole board.
///
/// **Reads only.** No money moves on this path and nothing is reserved: a quote is a statement
/// about the board as it stands, and the board can change before the claim is placed. That is
/// also why it needs no identity — it discloses nothing that is not already on the public board.
///
/// # Errors
/// `503` without a database; `422` for a non-positive amount.
pub async fn preview(
    State(state): State<AppState>,
    Query(query): Query<PreviewQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let policy = RankPolicy::defaults();
    let amount_minor = query.amount_minor.unwrap_or(policy.entry_minor);
    if amount_minor <= 0 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a rank quote needs a positive amount".to_owned(),
        ));
    }
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let day = day_of(OffsetDateTime::now_utc());
    let quote = rank_preview(
        &mut conn,
        &query.locale,
        query.market.column_value(),
        day,
        amount_minor,
    )
    .await
    .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "day": day.to_string(),
        "market": query.market,
        "locale": query.locale,
        "amount_minor": amount_minor,
        "rank": quote.rank,
        "sellers": quote.sellers,
        "top_minor": quote.top_minor,
        // The floor travels with the quote so the widget never hard-codes it: $5 is a ruling
        // (D55), and a ruling copied into a client is a ruling that will one day be two numbers.
        "entry_minor": policy.entry_minor,
        // And the CLIMB minimum travels with it for exactly the same reason, as its own number
        // (D90 §2): the two are equal today and the ruling reserves the right to move one without
        // the other, so a client that rendered `entry_minor` twice would silently mis-state the
        // day that happens.
        "top_up_minor": policy.top_up_minor,
        // 🛑 Whether this quote is for an amount the market will REFUSE.
        //
        // The rank above is still the honest answer to "where would this total stand" — the
        // ranking arithmetic does not care what the floors are. What it is not is an answer to
        // "what can I buy": `quote_claim` refuses anything under the applicable minimum, so a
        // quote of `{"amount_minor": 400, "rank": 34, "entry_minor": 500}` describes a position
        // that cannot be sold, and every client had to notice the contradiction for itself.
        //
        // The LOWER of the two minima, because this read is anonymous by design and therefore
        // cannot know whether the caller already holds a claim on this board today — which is
        // what decides between the entry price and the climb minimum. Refusing at the lower bound
        // means this flag is never true for an amount the product would in fact have taken; both
        // numbers travel beside it so a reader can state the rule rather than only the verdict.
        "below_minimum": amount_minor < policy.entry_minor.min(policy.top_up_minor),
        "currency": "USD",
    })))
}

/// How the tag index is ordered.
///
/// Two orderings because `/tags` is two surfaces over one population: the *most
/// active* list, which is a ranking and therefore money-ordered like every board (D48), and the
/// *A–Z grid*, which is an index and therefore alphabetical. Neither is a filter — both describe
/// the same set of tags, and `total` below counts that set once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagOrder {
    /// Busiest first, by money — the same paid basis every board discloses.
    Paid,
    /// Alphabetical, paged by `after`.
    Name,
}

const fn default_tag_order() -> TagOrder {
    TagOrder::Paid
}

/// Tag-index query parameters.
#[derive(Debug, Deserialize)]
pub struct TagIndexQuery {
    /// How many tags (default 100, capped 500).
    #[serde(default = "default_tag_limit")]
    pub limit: i64,
    /// Busiest-first (default) or alphabetical.
    #[serde(default = "default_tag_order")]
    pub order: TagOrder,
    /// Alphabetical cursor: the last tag of the previous page, exclusive. `order=paid` ignores it.
    #[serde(default)]
    pub after: String,
    /// Which market's boards the index counts: `human` (default), `agent` or `team` (D54, D118).
    /// Each row is the tag's unscoped board in this market, so its figures are the ones
    /// `/tag/{tag}?market=…` states.
    #[serde(default = "default_tag_market")]
    pub market: crate::board::Market,
}

const fn default_tag_market() -> crate::board::Market {
    crate::board::Market::Human
}

fn default_tag_limit() -> i64 {
    100
}

/// GET `/v1/tags/starter` — D100's thirty, in D100's seven groups.
///
/// # Why a picker is the ONLY way to deliver these
///
/// D100's thirty exist to stop early claimants splitting one bidding war across
/// `marketing-services`, `growth-marketing` and `mktg`. The obvious delivery — seed
/// them as boards — is not merely absent, it is **impossible**: there is no tag table. A tag is a
/// COLUMN on a claim (`p_ranks.claim`), so a board exists exactly when somebody has paid onto it,
/// and minting the thirty would mean writing thirty claims nobody made. D61 and spec 016 FR-045
/// both forbid that.
///
/// So the set can only reach a person as a SUGGESTION, at the moment they are choosing a tag. This
/// route is that set; the doors that read it are `/sell/tags` and the claim form.
///
/// # No database, deliberately
///
/// The thirty are a compile-time constant ruled by D84 §c and D100, not rows. This route touches
/// no pool and answers on a deployment with no database at all, which is correct: the list is a
/// product decision, and a cold environment is exactly where a claimant most needs it.
///
/// It is also NOT an index of boards. `/v1/tags` serves tags with a claim today and stays that
/// way — `boards-and-ranking.md` is explicit that an index padded with empty tags would be a
/// catalogue of nothing. Whether unclaimed starters should appear THERE is a separate question
/// that needs a ruling; this route answers a different one.
pub async fn starter_tags() -> Json<serde_json::Value> {
    use ever_now_plugin_tags::starter::{STARTER_TAGS, StarterGroup};

    // Walked in D100's declared order, and the order is the point: the groups are how a person
    // scanning for their own trade finds it. Collecting into a map would sort them into whatever
    // the map felt like.
    let groups: Vec<serde_json::Value> = [
        StarterGroup::Software,
        StarterGroup::DesignAndProduct,
        StarterGroup::Marketing,
        StarterGroup::Business,
        StarterGroup::CreatorAndCoaching,
        StarterGroup::TradesAndLocal,
        StarterGroup::AiAndAgents,
    ]
    .iter()
    .map(|group| {
        let tags: Vec<&str> = STARTER_TAGS
            .iter()
            .filter(|tag| tag.group == *group)
            .map(|tag| tag.slug)
            .collect();
        serde_json::json!({ "group": group.label(), "tags": tags })
    })
    .collect();

    Json(serde_json::json!({
        // The count is a ruling (D84 §c), so it is published rather than left for a reader to
        // count — a surface that silently showed twenty-nine would look fine.
        "total": STARTER_TAGS.len(),
        "groups": groups,
    }))
}

/// One row of `/v1/tags`: the tag's board figures, and the track record of the sellers on it.
#[derive(Debug, serde::Serialize)]
struct TagIndexRow {
    #[serde(flatten)]
    board: ever_now_plugin_ranks::TagRow,
    /// Time sold, in seconds, summed over the sellers holding rank on this board today: each
    /// seller's lifetime settled, unrefunded time with FR-041's exclusion applied (a sale to the
    /// seller's own linked account is not time sold), before D10's cap. The same figure the boards'
    /// `totals.seconds_sold` counts, over these sellers' lifetimes.
    seconds_sold: i64,
    /// The same under D10's cap: the sum of the board rows' `seconds_counted`.
    seconds_counted: i64,
    /// Earned, minor units, summed over the same sellers: each one's lifetime counted earnings,
    /// the board rows' `earned_counted_minor`.
    earned_minor: i64,
}

/// GET `/v1/tags` — tags with at least one rank today on their unscoped board in one market.
///
/// `total` is the size of that population, computed independently of `limit`: a caller that reads
/// its own row count as the total can only ever report the page back to itself, which is how a
/// 2,000-tag market gets described as a 100-tag one.
///
/// Every figure on a row is the board `/tag/{tag}?market=…` shows (summing both markets and every
/// locale would make the index disagree with the tag page). Each row
/// also sums its sellers' lifetime time sold and earnings: one read of the page's holders, then one
/// batch per owner for the sellers not already cached since earnings last moved
/// ([`crate::earned_pool::EarnedPools::lifetimes`]), never a query per tag.
///
/// # Errors
/// `503` without a database.
pub async fn tags(
    State(state): State<AppState>,
    Query(query): Query<TagIndexQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let limit = query.limit.clamp(1, 500);
    let today = day_of(OffsetDateTime::now_utc());
    let market = query.market.column_value();
    let rows = match query.order {
        TagOrder::Paid => tag_index(&mut conn, today, market, limit).await,
        TagOrder::Name => tags_by_name(&mut conn, today, market, &query.after, limit).await,
    }
    .map_err(service_unavailable)?;
    let total = tag_index_size(&mut conn, today, market)
        .await
        .map_err(service_unavailable)?;

    let names: Vec<String> = rows.iter().map(|row| row.tag.clone()).collect();
    let holders = tag_holders(&mut conn, &names, market, today)
        .await
        .map_err(service_unavailable)?;
    let sellers: Vec<String> = holders
        .iter()
        .map(|(_, seller)| seller.clone())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let lifetimes = state
        .earned_pools
        .lifetimes(&mut conn, state.checkout.as_ref(), &sellers)
        .await
        .map_err(service_unavailable)?;
    let mut sums: HashMap<String, (i64, i64, i64)> = HashMap::new();
    for (tag, seller) in &holders {
        let figures = lifetimes.get(seller).copied().unwrap_or_default();
        let sum = sums.entry(tag.clone()).or_default();
        sum.0 = sum.0.saturating_add(figures.seconds_sold);
        sum.1 = sum.1.saturating_add(figures.seconds_counted);
        sum.2 = sum.2.saturating_add(figures.earned_minor);
    }
    let rows: Vec<TagIndexRow> = rows
        .into_iter()
        .map(|board| {
            let (seconds_sold, seconds_counted, earned_minor) =
                sums.get(&board.tag).copied().unwrap_or_default();
            TagIndexRow {
                board,
                seconds_sold,
                seconds_counted,
                earned_minor,
            }
        })
        .collect();
    Ok(Json(serde_json::json!({
        "tags": rows,
        "total": total,
        // Echoed, like every board's `market`: a cached or embedded index must say which market's
        // boards it counts, because the other market's figures for the same tags differ.
        "market": query.market,
    })))
}

/// GET `/v1/days` — days that have boards, newest first (the `/daily` archive spine).
///
/// # Errors
/// `503` without a database.
pub async fn day_list(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let list = days(&mut conn, 90).await.map_err(service_unavailable)?;
    let list: Vec<String> = list.into_iter().map(|d| d.to_string()).collect();
    Ok(Json(serde_json::json!({ "days": list })))
}

/// GET `/v1/stats` — the radical-transparency tiles (`/stats`, public from the first day).
///
/// Every number comes from the same tables the product runs on, not an analytics mirror: what
/// the page discloses is what the database can prove. Distinct-buyer counting scans the slot
/// table — acceptable at the current corpus, and the measurement suite will say when it stops
/// being; a stats cache is a later optimisation, not a different truth.
///
/// # One population for all four tiles
///
/// `slots_delivered`, `seconds_delivered`, `time_gmv_minor` and `buyers` all count money that
/// actually settled to a seller and did not come back, so the demand pair cannot disagree and the
/// delivery pair cannot freeze. No tile filters on `status = 'done'`: no production writer sets it
/// (see the `20260905120000_slot_settled_at` migration), so a tile keyed on it would read zero while
/// money moved — slots, hours and time GMV (D17.4's north star) at 0 beside a distinct-buyer count
/// of 1, on the one page whose premise is that it cannot show a wrong number.
///
/// Two deliberate constraints on that population:
///
/// * `release_state <> 'refunded'` on every one of them, `buyers` included. A fully-refunded
///   market must read 0 buyers and $0.00, never 1 buyer and $0.00.
/// * `currency = 'USD'` on the two money sums. Summing minor units across currencies and then
///   labelling the scalar `"USD"` is a wrong number wearing a correct label; the filter makes the
///   label provably true of what it labels. USD is the only currency at MVP (D72 §2.4) — the
///   per-currency map lands with the non-USD launch, and reshaping this payload
///   before then would change `Stats`, `formatCounter`, the `counters.js` patcher and `/about`
///   for no gain.
///
/// A trial (spec 040) is time somebody gave and somebody used, so its slot, its seconds and its buyer
/// count. Its fee is no price of time, so the value of time sold leaves it out.
///
/// # Why the JSON keys still say `delivered`
///
/// They are a published wire contract: `data-counter="seconds_delivered"` is the attribute the
/// live patcher indexes rows by, and two e2e specs assert it verbatim. Renaming the key would be
/// a removal. The KEY is a stable identifier; the LABEL is the claim made to a reader, and the
/// labels move to "sold" in `apps/web/src/counter-strip.ts` in the same change, because nothing
/// on Ever Now observes delivery. When the `scheduled → running → done` transition is built, genuine
/// delivered figures can join these under their own keys.
///
/// # Errors
/// `503` without a database.
pub async fn stats(
    State(state): State<AppState>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let row = sqlx::query(
        "SELECT
           (SELECT COUNT(*) FROM p_auction.listing)::bigint                          AS sellers,
           (SELECT COUNT(*) FROM p_auction.slot
             WHERE settled_at IS NOT NULL AND release_state <> 'refunded')::bigint   AS slots_delivered,
           -- Of hours paid out as they are used, what was used (spec 039 FR-026), here and in the
           -- money below.
           (SELECT COALESCE(SUM(COALESCE(p.drawn_minutes * 60,
                                         EXTRACT(EPOCH FROM (s.end_at - s.start_at)))), 0)::bigint
              FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
             WHERE s.settled_at IS NOT NULL AND s.release_state <> 'refunded')       AS seconds_delivered,
           (SELECT COUNT(DISTINCT buyer) FROM p_auction.slot
             WHERE settled_at IS NOT NULL AND release_state <> 'refunded')::bigint   AS buyers,
           (SELECT COALESCE(SUM(COALESCE(p.settled_price_minor + p.settled_fee_minor,
                                         s.charged_minor, s.amount_minor)), 0)::bigint
              FROM p_auction.slot s LEFT JOIN p_auction.pool p ON p.slot_id = s.id
             WHERE s.settled_at IS NOT NULL AND s.release_state <> 'refunded'
               AND s.trial_application_id IS NULL
               AND s.currency = 'USD')                                               AS time_gmv_minor,
           (SELECT COUNT(*) FROM p_ranks.claim WHERE day = CURRENT_DATE)::bigint     AS claims_today,
           (SELECT COUNT(DISTINCT tag) FROM p_ranks.claim WHERE day = CURRENT_DATE)::bigint
                                                                                     AS tags_today,
           (SELECT COALESCE(SUM(amount_minor), 0)::bigint
              FROM p_ranks.claim WHERE day = CURRENT_DATE)                           AS rank_spend_today_minor",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(service_unavailable)?;

    let get = |key: &str| row.try_get::<i64, _>(key).map_err(service_unavailable);
    Ok(Json(serde_json::json!({
        "sellers": get("sellers")?,
        "slots_delivered": get("slots_delivered")?,
        "seconds_delivered": get("seconds_delivered")?,
        "buyers": get("buyers")?,
        "time_gmv_minor": get("time_gmv_minor")?,
        "claims_today": get("claims_today")?,
        "tags_today": get("tags_today")?,
        "rank_spend_today_minor": get("rank_spend_today_minor")?,
        "currency": "USD",
    })))
}
