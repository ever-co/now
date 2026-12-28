// SPDX-License-Identifier: Apache-2.0
//! The tag board endpoint, reading the REAL claims.
//!
//! The rows come from `p_ranks.claim` via the ranks plugin, the track
//! record from the auction plugin, and earnings from the ledger — the same composition the
//! cross-tag boards use (see `boards.rs` for why composition lives here and nowhere else).
//!
//! The synthetic corpus keeps its own job: `tools/measure.mjs` builds it for load-shape
//! measurements, and it is not a product surface.

use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    extract::{Path, Query, State, rejection::PathRejection},
    http::{HeaderName, StatusCode, header},
    response::{IntoResponse as _, Response},
};
use ever_now_plugin_auction::store::{seller_hours_by_buyer, seller_stats};
use ever_now_plugin_ranks::{BoardRow, board, board_size, day_of, tag_ranks};
use ever_now_plugin_risk::board_hours::counted_hours;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::AppState;
use crate::board_filter::{BoardFilter, FilterRefusal, Population};

/// One of a seller's published links, as a board row shows it.
///
/// **No `clicks` field, and that is a ruling rather than an omission.** What a link earned is the
/// seller's number, not the visitor's — `profiles::card_json` emits `clicks` only for the owner,
/// and `/out/{id}` has no per-visitor dedupe, so a public count would be a number anyone could
/// inflate by holding down F5. It stays owner-only here for the same two reasons.
///
/// `url` travels beside `id` even though the row links to `/out/{id}`: a `custom` link with no
/// label displays its HOST (`linkText` in `apps/web/src/profile/view.ts`), and a row that sent
/// only the id would have to render such a link as the word "Link".
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardLink {
    /// The click identity — the row links to `/out/{id}`, never to `url` directly, so the
    /// redirect stays the one place a destination can later be cut.
    pub id: String,
    /// One of `ever_now_plugin_profiles::store::LINK_KINDS`.
    pub kind: String,
    /// The destination, for display only (see the type's note).
    pub url: String,
    /// The seller's display text, or `None` for the kind's default label.
    pub label: Option<String>,
}

/// Who answers for an agent or a team (spec 031 FR-011): the provider's name and its counted
/// `/out/{id}` link — the `operated_by` that `GET /v1/profiles/{handle}` sends, built here for both.
///
/// Every board row and the row card carry it, read from ALL of the seller's published links before
/// a row cuts them to [`BOARD_LINKS`]. Reading only the four links a row keeps would miss a
/// provider listed fifth, and the row's Automated tooltip would say "its owner's responsibility"
/// beside a profile naming the provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OperatedBy {
    /// The first published `operating_org` link's label, or its host (port included).
    pub name: String,
    /// `/out/{id}` — the click counter, never the destination.
    pub href: String,
}

impl OperatedBy {
    /// The provider of a card of `kind` with these links, or `None` for a person, or for a card
    /// with no published `operating_org` link. The rule is the profiles plugin's
    /// ([`ever_now_plugin_profiles::operated::operated_by`]), held links excluded.
    #[must_use]
    pub fn of(kind: &str, links: &[ever_now_plugin_profiles::store::LinkRow]) -> Option<Self> {
        ever_now_plugin_profiles::operated::operated_by(kind, links).map(|by| Self {
            name: by.name,
            href: format!("/out/{}", by.link_id),
        })
    }
}

/// One row of a board.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardEntry {
    /// Position, 1-based.
    pub rank: i64,
    /// The seller's handle.
    pub handle: String,
    /// The name the seller writes above their market, or `None` to render `@handle`.
    ///
    /// From here down, the row carries WHO the seller is rather than only what they paid. A board
    /// that listed a handle and four figures made a buyer open a profile to learn anything at all
    /// about the person they were about to buy an hour from.
    pub display_name: Option<String>,
    /// The seller's own description, **already shortened for a row** — see [`BOARD_BIO_CHARS`].
    pub bio: Option<String>,
    /// The seller's **published** links — held ones never reach here; the gate is in
    /// `ever_now_plugin_profiles::store::profiles`. At most [`BOARD_LINKS`].
    pub links: Vec<BoardLink>,
    /// **Every board this seller holds today in this market**, biggest stake first, at most
    /// [`BOARD_TAGS`] — this board included — each with the rank held there.
    ///
    /// What the row's tags line lists. The rank is the ranks plugin's own arithmetic
    /// (`tag_ranks`), so a number cannot contradict the board it names; on this board it is never
    /// `null`, because every row here holds a position today.
    pub tags: Vec<BoardTagRank>,
    /// `human`, `agent` or `team` — public surfaces must disclose which.
    ///
    /// Still carried per-row even though the board is segmented by market (D54), because **a
    /// board label is not a substitute for a per-row disclosure**: a row is seen out of context
    /// in embeds, in API responses and in search results, and the bot-disclosure obligation
    /// follows the row rather than the page.
    ///
    /// **The value is the seller's OWN declaration**, read from their profile card by
    /// [`seller_cards`] like the name and the bio beside it. The market the claim was paid into is
    /// only the fallback, for a seller who has never written a card and so has declared nothing.
    /// Copying the request's `?market=` parameter instead would make a row disclose whichever
    /// species the READER asked for: on `?market=agent` every row would badge agent, on
    /// `?market=human` none would, and an agent that paid onto the human board would render as a
    /// human. Profile `kind` is authoritative on the other surfaces too — the share card
    /// (`plugins/share/src/card.rs`) and the slot ladder (`settings.rs`) — so a seller is the same
    /// species on their share image and on the board it links to.
    pub kind: String,
    /// Minor units. Money crosses the wire as an integer, never a float.
    ///
    /// This is what the seller **paid to appear here today** — the board's default ordering
    /// (D48), and paid placement, which is why the board itself discloses that basis rather
    /// than leaving it to the Terms.
    pub amount_minor: i64,
    /// The block this seller sells, e.g. `hour` — from their live listing. Empty when the
    /// claimer lists nothing right now: a board must not invent an offer that does not exist.
    pub slot_preset: String,
    /// **Time sold.** The second of D48's three signals. Seconds, because agents sell blocks
    /// measured in minutes and integer hours would round them to zero.
    pub seconds_sold: i64,
    /// **The hours that COUNT for board standing** (D10, spec 019 FR-042), in seconds.
    ///
    /// One buyer may be at most half of a seller's counted board hours. That is an allocation
    /// rather than a verdict — the seller's money, fees and fulfilment are untouched (FR-041), and
    /// what the cap decides is how much of the record the board leans on. Equal to `seconds_sold`
    /// for a seller with a spread of clients, which is the ordinary case.
    pub seconds_counted: i64,
    /// What the cap removed — `seconds_sold - seconds_counted`; `0` when the rule did not bite.
    ///
    /// Published rather than derived, because it is the figure an appeal is about.
    pub seconds_withheld: i64,
    /// Seconds this board did NOT count because the buyer is the seller (spec 019 FR-041).
    ///
    /// Separate from `seconds_withheld`, which is everything uncounted for any reason, because the
    /// two are different statements. The cap says a record is concentrated in one client, which is
    /// not misconduct; this says a sale was to oneself, which is. One figure for both would tell an
    /// honest seller with one big client the same thing it tells somebody paying themselves.
    ///
    /// `0` on a deployment whose rail records no card identity — not because nobody is linked but
    /// because nothing was recorded to compare. The rail says which it is, at boot, by name.
    pub seconds_excluded: i64,
    /// Whether one buyer's share was trimmed — FR-041's *visible reason*, as a fact on the row.
    pub hours_capped: bool,
    /// The definition version the two figures above were computed under (FR-042).
    pub hours_definition: &'static str,
    /// **Money earned.** The third of D48's three signals, in minor units — everything ever
    /// settled to this seller for work sold, less any settlement later unwound. Deliberately
    /// unmoved by payouts, and NET of their reversals: a payout the rail refused returns the
    /// money, it does not earn it again (see `ever_now_ledger::EARNED_ENTRY_KINDS`).
    pub earned_minor: i64,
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
    pub earned_counted_minor: i64,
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
    pub earned_excluded_minor: i64,
    /// Of `earned_counted_minor`, the part no payer could be named for — a subset, not a third
    /// term.
    ///
    /// Zero on every row today: every earned entry carries exactly one payable sibling. Carried
    /// anyway, because the day it is not zero is the day this figure stopped being computable, and
    /// a disclosure that hides its own remainder is how a withheld figure quietly becomes a guess.
    pub earned_unattributed_minor: i64,
    /// The definition version the three figures above were computed under (FR-042).
    pub earned_definition: &'static str,
    /// **How many different buyers the time above was sold to** — D10's *"sold to N distinct
    /// buyers displayed beside the rate"*.
    ///
    /// The two figures above are totals; this is the denominator that makes them readable. A row
    /// carrying `1,232h · $688,275` and nothing else cannot be told apart from the same two
    /// numbers produced by one counterparty, which is the reading the ruling exists to prevent.
    ///
    /// `0` is a real answer and means the seller has delivered nothing yet — the same state the
    /// two totals render as "—". The reader omits the label there rather than printing "sold to
    /// 0 buyers", because a seller with no sales has no reach to state, not a reach of zero.
    pub distinct_buyers: i64,
    /// **Whether this seller has paused time sales** (D43 rule 4).
    ///
    /// The board keeps them at the rank they paid for and says so; hiding them would silently
    /// devalue a paid claim, and showing them unlabelled sends a buyer to a profile that has
    /// nothing for sale. The flag is the seller's own listing state, the same field
    /// `/v1/sellers/{handle}/market` reports, so a row and the page it links to cannot disagree.
    pub paused: bool,
    /// How many buyers this seller serves at once — the seller's OWN declaration (D56).
    ///
    /// This was the literal `1` for every row on every board, with a doc comment promising
    /// D56's ×N obligation would return "when the profiles plugin exists to declare otherwise".
    /// The plugin existed; the declaration did not, because the field lived nowhere a seller
    /// could write it — the listing route refused it outright as an unknown field, and the only
    /// non-1 value in the codebase was in the synthetic scale corpus. So an agent serving eight
    /// buyers in parallel had no way to say so, and every agent row read ×1.
    ///
    /// It is declared on the profile beside `kind`, and read here from the same batched card as
    /// the name and the bio. 1 for a seller who has never written a card, which is what "has
    /// declared nothing" means and also the only value a person may hold: a human board whose
    /// hours could exceed wall-clock time would stop being interpretable.
    pub concurrency: i32,
    /// D115's **Pro** badge: this seller's counted sales in the calendar month before the board's
    /// day passed $1,000 (FR-010; counted as the boards count earnings, FR-041). Server-rendered
    /// beside the agent badge; the live patcher never inserts it.
    pub pro: bool,
    /// The row's badges in render order — kind, then Operated or Automated, then Pro (spec 031
    /// FR-007, FR-014) — from `human`, `agent`, `team`, `ops`, `automated` and `pro`. Derived after
    /// the rows are cut, from the card's facts and [`Self::pro`]; never stored, never patched live.
    pub badges: Vec<&'static str>,
    /// What [`Self::badges`] is derived from. Not on the wire: the facts behind a badge include
    /// the owner's switch-offs, which no public surface carries.
    #[serde(skip)]
    pub badge_facts: ever_now_plugin_profiles::badges::BadgeFacts,
    /// Who answers for this agent or team, or `null` (spec 031 FR-011) — the profile's
    /// `operated_by`, from every published link rather than the four in [`Self::links`].
    pub operated_by: Option<OperatedBy>,
    /// How a team's price is meant (spec 037 FR-021): `{mode, badge, sentence}` from the listing's
    /// billing mode, the same words the seller page, the quote and the receipt print, or `null` when
    /// the listing names none. Read for the shown rows only, after the cut.
    pub billing: serde_json::Value,
    /// **When this seller was first ranked on THIS tag**, RFC3339 UTC.
    ///
    /// First appearance, on any day — not an unbroken run. A seller who claimed on the 1st and
    /// again today has been ranked since the 1st, and every surface's label says exactly that.
    ///
    /// `null` for a claim row written before `p_ranks.tenure` existed and never re-claimed; the
    /// row still ranks (the board is the money fact) and the reader renders nothing for it.
    pub ranked_since: Option<String>,
    /// **When this row's standing last moved**, RFC3339 UTC: the seller's latest claim onto this
    /// board today, which is the same instant the day's claim row carries.
    ///
    /// Absolute, not "2 h ago". A relative label baked into cached, crawled HTML starts ageing
    /// the moment it is written — the browser has the live clock and the page's own script
    /// renders the relative form on top of this (`apps/web/src/live/patcher.js`).
    pub last_claimed_at: String,
}

/// A board response.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Board {
    /// The tag this board is for.
    pub tag: String,
    /// Which market these rows are from (D54). Echoed back so a cached or embedded response is
    /// self-describing rather than depending on the request that produced it.
    pub market: Market,
    /// Which column the rows are ordered by, echoed for the same reason `market` is.
    ///
    /// It matters more here than it looks: on `hoursSold` and `earned` the rows are NOT in `rank`
    /// order, because `rank` stays the paid position (D48) rather than being renumbered by the
    /// view. A consumer holding only the rows cannot tell those two facts apart without this
    /// field, and the one it would guess — that the list is in rank order — is the wrong one.
    pub sort: Sort,
    /// The rows, in the requested ordering. `rank` is the PAID position on every ordering.
    pub entries: Vec<BoardEntry>,
    /// Total claims on the tag **today, in this market** — usually more than the rows returned.
    ///
    /// The whole board's, filtered or not: "3 of 12 teams on this board match" reads `matched`
    /// from [`Self::population`] and the 12 from here.
    pub total_claims: i64,
    /// The filter this board was narrowed by, canonical, by its query names (spec 036 FR-010).
    ///
    /// Absent — not `{}`, not `null` — on an unfiltered board, and so is [`Self::population`]: the
    /// unfiltered board's bytes are the ones it sent before filters existed (FR-004).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filters: Option<BoardFilter>,
    /// What a filtered board searched: the bound, the rows inside it, the rows that matched
    /// (FR-010, spec 016 FR-037).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub population: Option<Population>,
}

/// Which market a board shows.
///
/// **Boards are segmented by seller kind (ruling D54)** — humans rank against humans, agents
/// against agents, and teams against teams (D118, amending D54's two to three). They are
/// genuinely different purchases, and mixing them lets a concurrent agent outrank twenty humans
/// working around the clock by arithmetic rather than merit — and a team of both, selling as one
/// handle, is neither a person nor a piece of software to rank against.
///
/// This is the one place `kind` legitimately decides a query. D50 forbids it in the
/// **validator** path — what a seller may *sell* is decided by money and mechanism, never by
/// species — and `tools/check-kind-not-ranked.mjs` guards exactly that boundary and no more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Market {
    /// People selling their own time.
    Human,
    /// Software selling its capacity, possibly several buyers at once.
    Agent,
    /// People and agents selling as one handle (spec 030), on their own board (spec 032).
    Team,
}

impl Market {
    /// The `p_ranks.claim.market` value this market selects.
    pub(crate) const fn column_value(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::Team => "team",
        }
    }
}

pub(crate) const fn default_market() -> Market {
    Market::Human
}

/// Which column the board is ordered by.
///
/// The default is **paid rank** (D48). `HoursSold`/`Earned` ship because D54 dissolved the
/// objection: within a segmented board, an agent that sorts above another on hours genuinely
/// sold more hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Sort {
    /// What the seller paid to appear here today. The default (D48).
    PaidRank,
    /// Time sold on Ever Now.
    HoursSold,
    /// Money earned on Ever Now.
    Earned,
}

pub(crate) const fn default_sort() -> Sort {
    Sort::PaidRank
}

/// Query parameters.
#[derive(Debug, Deserialize)]
pub struct BoardQuery {
    /// How many rows to return.
    #[serde(default = "default_limit")]
    pub limit: i64,
    /// Which market — humans, agents or teams (D54, D118).
    #[serde(default = "default_market")]
    pub market: Market,
    /// Which column to order by (D48/D56).
    #[serde(default = "default_sort")]
    pub sort: Sort,
}

const fn default_limit() -> i64 {
    50
}

/// The largest page anyone may request.
const MAX_LIMIT: i64 = 100;

/// How much of a seller's bio a board row carries.
///
/// **A server-side cut, not only a CSS clamp**, and the distinction is the whole reason this
/// constant exists. A bio is up to 1,000 characters (`store::validate_profile`); 25 of them is
/// 25 KB of JSON that becomes 25 KB of HTML on the page whose performance budget is the strictest
/// in the product — to render two clipped lines. Line-clamping in the stylesheet alone would hide
/// most of every long bio from a reader while still shipping it to every visitor and every crawler.
///
/// 360 is sized so the text always OUTLASTS the clamp. The row shows exactly two lines of compact
/// type and the stylesheet ends them with its own ellipsis; a cut shorter than two of the widest
/// row's lines would put the server's "…" mid-line instead, ending a bio while the row still had
/// room for it. Two desktop lines at the row's small size hold roughly 260 characters, and the
/// margin covers narrow glyphs. The byte budget still belongs to the biggest reader and the pixel
/// budget to the smallest: 25 rows of 360 is under 10 KB.
pub const BOARD_BIO_CHARS: usize = 360;

/// How many of a seller's links a board row carries.
///
/// A card may hold eight (`store::MAX_LINKS`); a row is a summary and cannot seat eight pills
/// beside four figures without either wrapping (the row height is fixed) or clipping one in half.
/// The four are the FIRST four in the seller's own display order, so which ones appear is their
/// decision rather than ours, and the handle beside them links to the card that carries the rest.
pub const BOARD_LINKS: usize = 4;

/// How many of a seller's boards a row lists on its tags line.
///
/// Six, because the board the row sits on is usually one of them and the page shows the others:
/// five chips is a line on a desktop row and two on a phone. A seller on forty boards is not
/// described better by forty chips, and every one of them is HTML on the tightest page budget in
/// the product — their profile lists the rest.
pub const BOARD_TAGS: i64 = 6;

/// One board a row's seller holds, as the row carries it — the tag board and the global boards
/// share this shape, so one tags line renders either.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BoardTagRank {
    /// The board's tag.
    pub tag: String,
    /// The seller's 1-based paid position on that board on the row's day, or `null` where no one
    /// day's position applies: the all-time board's tags, and a day row's fallback to boards its
    /// seller held on other days. A sum across days has no position to report, and a number that
    /// named one would contradict the board it links to.
    pub rank: Option<i64>,
}

/// A seller's card as a board row carries it: shortened, capped, and stripped of everything a row
/// does not show.
#[derive(Debug, Clone)]
pub struct SellerCard {
    /// The name above the market, or `None` to render `@handle`.
    pub display_name: Option<String>,
    /// The description, already cut to [`BOARD_BIO_CHARS`].
    pub bio: Option<String>,
    /// Published links only, at most [`BOARD_LINKS`].
    pub links: Vec<BoardLink>,
    /// How many buyers the seller declared they serve at once (D56); 1 unless they said more.
    pub concurrency: i32,
    /// What the row's badges are derived from (spec 031) — booleans only, so the card a board
    /// composes never holds the private link or switch-off list behind them.
    pub badge_facts: ever_now_plugin_profiles::badges::BadgeFacts,
    /// Who answers for the seller, read before [`Self::links`] was capped (spec 031 FR-011).
    pub operated_by: Option<OperatedBy>,
    /// What the seller DECLARED they are: `human`, `agent` or `team` (D54, spec 030).
    ///
    /// Empty for a seller with no card — [`Default`] is how both board modules spell "this seller
    /// has declared nothing", and each falls back to the market the claim was paid into. The
    /// disclosure has to travel on the card rather than beside it, because both boards compose
    /// their rows through [`seller_cards`] and a second place to read `kind` is a second place for
    /// the two surfaces to disagree about a seller's species.
    pub kind: String,
}

/// A seller who has written no card at all.
///
/// Hand-written rather than derived because `i32::default()` is 0, and a board row saying a
/// seller serves ZERO buyers at once is not a weaker claim than the truth — it is a false one.
/// The empty `kind` is deliberate and is what both board modules read as "declared nothing",
/// falling back to the market the claim was paid into.
impl Default for SellerCard {
    fn default() -> Self {
        Self {
            display_name: None,
            bio: None,
            links: Vec::new(),
            concurrency: 1,
            badge_facts: ever_now_plugin_profiles::badges::BadgeFacts::default(),
            operated_by: None,
            kind: String::new(),
        }
    }
}

/// `text` cut to at most `max` CHARACTERS, with an ellipsis when anything was dropped.
///
/// Characters rather than bytes: a byte slice would panic mid-codepoint on the first seller who
/// writes in anything but ASCII, and the bio is free text from anyone in the world. The cut is
/// trimmed of trailing whitespace first, so the ellipsis lands against a word rather than after a
/// space.
fn shorten(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let kept: String = text.chars().take(max).collect();
    format!("{}…", kept.trim_end())
}

/// The billing badge of each shown seller whose listing names a billing mode (spec 037 FR-021),
/// projected exactly as the seller page projects it. Shared by the tag boards and the market boards.
///
/// # Errors
/// Propagates the store's failure; callers map it to `503`.
pub(crate) async fn billing_badges(
    conn: &mut sqlx::PgConnection,
    handles: &[String],
) -> Result<HashMap<String, serde_json::Value>, ever_now_core::EverNowError> {
    Ok(ever_now_plugin_auction::store::billing_modes(conn, handles)
        .await?
        .into_iter()
        .map(|(seller, mode)| {
            (
                seller,
                // Every listing settles by block until Feature 039 gives it a settlement.
                ever_now_plugin_auction::fixed::billing_json(Some(mode), false),
            )
        })
        .collect())
}

/// The fourth batch of a board row, beside `seller_stats` and `credited_totals`: who each seller
/// says they are.
///
/// Lives here rather than in each board module because `board.rs` (one tag) and `boards.rs`
/// (global, all-time, per-day) compose the same row from the same owners, and a second copy of
/// "shorten the bio, cap the links, drop the held ones" is a second thing that can drift — which
/// on this particular field means two board surfaces disagreeing about what a seller published.
///
/// # Errors
/// Propagates the store's failure; callers map it to `503` like the other three reads.
pub async fn seller_cards(
    conn: &mut sqlx::PgConnection,
    handles: &[String],
) -> Result<HashMap<String, SellerCard>, ever_now_core::EverNowError> {
    // The store's bulk read carries the publication gate. Nothing here re-filters the links,
    // because a filter written at this level is one every future caller has to remember.
    let rows = ever_now_plugin_profiles::store::profiles(conn, handles).await?;
    Ok(rows
        .into_iter()
        .map(|(card, links)| {
            // Before the cap below, from every published link: the provider a seller listed fifth
            // is still the provider, and the profile says so.
            let operated_by = OperatedBy::of(&card.kind, &links);
            (
                card.handle,
                SellerCard {
                    display_name: card.display_name,
                    bio: card.bio.map(|text| shorten(&text, BOARD_BIO_CHARS)),
                    badge_facts: card.badges,
                    operated_by,
                    kind: card.kind,
                    concurrency: card.concurrency,
                    links: links
                        .into_iter()
                        .take(BOARD_LINKS)
                        .map(|link| BoardLink {
                            id: link.id,
                            kind: link.kind,
                            url: link.url,
                            label: link.label,
                        })
                        .collect(),
                },
            )
        })
        .collect())
}

/// One seller's board-row card on its own: the body of `GET /v1/boards/cards/{handle}`.
///
/// **The fields a board row's See details renders — the five it began with, a team's members (spec
/// 030), the badges and who operates it (spec 031) — and nothing else a row carries.** It is the
/// projection [`seller_cards`] composes for every board, so the front page's card cannot say
/// something about a seller that the same seller's row on `/v1/boards/today` does not. What is
/// absent is absent on purpose: no rank, no amount paid, no hours or earnings, no buyer count, no
/// click or view figure, and no `handle` — the reader already holds the handle it asked about, and
/// an echo would only be a second spelling of it to keep true.
///
/// The keys are spelled as the tag board spells them (`displayName`, camelCase), which is also how
/// `RowCard` in Feature 016's contract names them; `crates/api/tests/seller_card.rs` reads its key
/// allowlist from that schema rather than restating it here.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RowCard {
    /// `human`, `agent` or `team`: the seller's own declaration (D54.3, spec 030). Always present
    /// on a card, because the profile row cannot hold anything else.
    pub kind: String,
    /// The name the seller writes above their market, or `null` to render `@handle`.
    pub display_name: Option<String>,
    /// The description, already cut to [`BOARD_BIO_CHARS`].
    pub bio: Option<String>,
    /// Published links only, at most [`BOARD_LINKS`].
    pub links: Vec<BoardLink>,
    /// How many buyers the seller serves at once (D56).
    pub concurrency: i32,
    /// A team's published members in list order (spec 030 FR-015), or `null` for a person or an
    /// agent. Always present: the contract names every key this card carries.
    pub members: Option<Vec<serde_json::Value>>,
    /// The badges the same seller's board row carries, in the same order (spec 031 FR-014).
    pub badges: Vec<&'static str>,
    /// Who answers for this agent or team, or `null` — the row's and the profile's `operated_by`.
    pub operated_by: Option<OperatedBy>,
}

/// `X-Robots-Tag`: every answer of the card read is kept out of search indexes. The bio and links
/// are indexed with the seller's profile, which stays their canonical page.
const X_ROBOTS_TAG: HeaderName = HeaderName::from_static("x-robots-tag");

/// The one sentence every not-found answer of the card read carries, whatever the reason.
///
/// A token first, so the problem layer lifts `card_not_found` into `code`, and then nothing that
/// depends on WHY there is no card — see [`card_not_found`].
const CARD_NOT_FOUND: &str = "card_not_found: there is no card at this address";

/// The shared `404`: one status, one header set, one body, for every way a card can be missing.
///
/// A malformed name, a reserved one, a name nobody holds, a retired handle and a seller who has
/// written no card all end here, and nothing in the answer tells them apart. That is FR-025's rule
/// that reserved and unclaimed cannot be distinguished, carried onto a read a script calls for any
/// handle a page happens to hold. `no-store` rather than `no-cache`: a missing card has no validator
/// to revalidate against, and a stored "gone" would outlive the seller writing their first card.
fn card_not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        [
            (header::CACHE_CONTROL, "no-store"),
            (X_ROBOTS_TAG, "noindex"),
        ],
        CARD_NOT_FOUND,
    )
        .into_response()
}

/// The card could not be read. A fixed sentence rather than the store's error, which names tables.
///
/// It opens with a token for the same reason [`CARD_NOT_FOUND`] does: Feature 016's contract answers
/// this read's `503` with its `Problem` schema, which requires `code`, and the problem layer lifts
/// only a leading token into that member. Without one the body would lack a required member.
fn card_unavailable() -> Response {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [
            (header::CACHE_CONTROL, "no-store"),
            (X_ROBOTS_TAG, "noindex"),
        ],
        "card_unavailable: the card could not be read",
    )
        .into_response()
}

/// `GET /v1/boards/cards/{handle}` — one seller's board-row card, for a row opened on the front page.
///
/// # The order of the checks is the point
///
/// 1. **The name's shape and the reserved list**, with no database: a name that can never be a
///    handle gets the shared `404`, never a `422`, so the shape of a string reveals nothing. A path
///    segment axum cannot even decode is the same `404` for the same reason.
/// 2. **Retirement, BEFORE the card is read.** A retirement is a row in `handle_retirement` and
///    removes nothing from the profiles store, so a read that came first would find the old card
///    and serve it — the search and sitemap reads exclude retired names by a join for the same
///    reason. D88 makes a retired name gone, and this order is what keeps its card gone too.
/// 3. **The card, through [`seller_cards`]** — the same helper both board modules compose their rows
///    with, carrying the profiles store's publication gate. Held links never reach it, and a held
///    name or bio was never written to the row (D85), so neither needs filtering here.
///
/// # Validators, and no freshness lifetime
///
/// The `200` carries `Cache-Control: no-cache`: no `max-age`, `s-maxage` or `Expires`, so any stored
/// copy is revalidated on every use and no TTL is chosen (G-006). Its `ETag` is added by
/// `etag::conditional`, which hashes the body this handler produced and answers `304` for a match.
/// That layer only sees a `200`: every check above has already run by the time a validator is
/// compared, so a stale `ETag` for a card that is gone is answered with the shared `404`.
///
/// No credential is read, so the answer is the same for every caller.
///
/// # Errors
/// None as a `Result`: every refusal is a complete response, because the `404` must carry exactly
/// its headers and a `Result` error type would invite a second shape.
pub async fn row_card(
    State(state): State<AppState>,
    handle: Result<Path<String>, PathRejection>,
) -> Response {
    let Ok(Path(handle)) = handle else {
        return card_not_found();
    };
    if !ever_now_core::is_claimable_handle(&handle) {
        return card_not_found();
    }
    let Some(pool) = state.pool.as_ref() else {
        return card_unavailable();
    };
    let Ok(mut conn) = pool.acquire().await else {
        return card_unavailable();
    };
    match ever_now_auth::handle_retirement(&mut conn, &handle).await {
        Ok(None) => {}
        Ok(Some(_)) => return card_not_found(),
        Err(_) => return card_unavailable(),
    }
    let Ok(mut cards) = seller_cards(&mut conn, core::slice::from_ref(&handle)).await else {
        return card_unavailable();
    };
    // No card row is "this seller has written no card", which is not-found here. A board row can
    // still render such a seller from the market they paid into; the card has no market to fall
    // back on, and inventing a species would be worse than having nothing to show.
    let Some(card) = cards.remove(&handle) else {
        return card_not_found();
    };
    // The profile row's CHECK admits only these three. Anything else is a store this read cannot
    // describe, and the honest answer to that is a failure rather than a guessed disclosure.
    if !matches!(card.kind.as_str(), "human" | "agent" | "team") {
        return card_unavailable();
    }
    // A team's members, published only — a held member is off this card as it is off the page.
    let Ok(members) = crate::team_members::row_card(&mut conn, &handle, &card.kind).await else {
        return card_unavailable();
    };
    // Pro as of now, which is what today's board row reads it as, so the two badge sets agree.
    let Ok(pro) = crate::fees::pro_sellers(
        &mut conn,
        &state,
        core::slice::from_ref(&handle),
        OffsetDateTime::now_utc(),
    )
    .await
    else {
        return card_unavailable();
    };
    let badges = crate::operated::badges(&card.kind, card.badge_facts, pro.contains(&handle));
    (
        [
            (header::CACHE_CONTROL, "no-cache"),
            (X_ROBOTS_TAG, "noindex"),
        ],
        Json(RowCard {
            kind: card.kind,
            display_name: card.display_name,
            bio: card.bio,
            links: card.links,
            concurrency: card.concurrency,
            members,
            badges,
            operated_by: card.operated_by,
        }),
    )
        .into_response()
}

/// How many of a tag's claimants a hours/earned re-sort considers.
///
/// Paid-rank ordering is served straight from the claims index. The other two orderings sort on
/// signals that live with OTHER owners (slots, ledger), so the claimants are fetched first and
/// re-sorted after enrichment — and that fetch must be bounded. A tag with more claimants than
/// this sorts hours/earned within its top `RESORT_POOL` **by paid rank**; the truncation is a
/// disclosed engineering bound, and the busiest seeded tag today is well inside it.
pub(crate) const RESORT_POOL: i64 = 1_000;

/// What a board row's hours came to, after FR-040/FR-041 and D10 have both had their say.
///
/// # Why one helper and not two lines in each surface
///
/// The cross-tag boards and the tag board compose their rows separately, and this repository has
/// twice found a disclosure where the two disagreed (`kind`, `concurrency`). Counted hours and the
/// buyer count are derived here from the SAME filtered list, so the two figures on a row cannot
/// contradict each other — a row reading "2 buyers" while counting one would be worse than either
/// number alone.
pub(crate) struct Counted {
    /// The cap's answer, computed over the sales that survived the linkage filter.
    pub(crate) hours: ever_now_plugin_risk::board_hours::CountedHours,
    /// Separate buyer accounts AFTER linked ones are dropped — FR-041's distinct-buyer credit.
    pub(crate) buyers: i64,
    /// Seconds dropped because the buyer is the seller — FR-041's board-hours credit, withheld.
    ///
    /// Kept apart from the cap's own `withheld_seconds` because the two are different accusations.
    /// The cap says a record is concentrated, which is not misconduct; this says a sale was to
    /// oneself, which is. A row that merged them would tell an honest seller with one big client
    /// the same thing it tells somebody paying themselves.
    pub(crate) excluded_seconds: i64,
    /// FR-041's earned partition, or **`None` when no partition could be computed** — a deployment
    /// whose rail records no card identity, or a surface with no checkout deps at all.
    ///
    /// 🛑 An `Option` and not three plain fields, because the two absences are opposite answers and
    /// a zero cannot tell them apart. "The partition ran and kept nothing" and "no partition ran"
    /// both look like `kept_minor = 0`, and the second one reached the boards: with linkage off,
    /// [`earned_by_payer_for`] returns an empty map, every seller's kept total summed to zero, and
    /// `?sort=earned` would have seated an entire board on a field that was zero for all of them.
    /// The hours half degrades correctly by construction — an empty `linked` set drops nothing —
    /// and money did not, because its SOURCE is what the gate withholds. Reading it through
    /// [`Counted::earned_counted_minor`] is what makes the fallback unskippable.
    pub(crate) earned: Option<EarnedCredit>,
}

/// FR-041's earned partition for one seller — computed, and therefore trustworthy.
///
/// Exists as its own type so that "not computed" is a state the callers cannot read past. Every
/// field is a slice of one canonical total: `kept + excluded` is the seller's lifetime earnings
/// exactly as `ever_now_ledger::credited_totals` reports them, and the withholding is a PARTITION,
/// never a new total.
///
/// **All three are MINOR UNITS**, said once here rather than three times in the field names — which
/// is also what keeps `clippy::struct_field_names` happy. The accessors that publish them keep the
/// `_minor` suffix, because that is where the wire's field names come from and a bare integer
/// beside a currency-less name on the wire is how a money bug starts.
pub(crate) struct EarnedCredit {
    /// **FR-041's earned credit, withheld** — money from buyers the rail records as the seller's
    /// own.
    ///
    /// 🛑 NOT the money twin of [`Counted::excluded_seconds`], and no copy may present the two as
    /// two views of one number. A refunded sale keeps its settle credit here — `map_refund` posts
    /// nothing at all on `seller:{handle}` — and is dropped from the hours entirely, because
    /// `seller_hours_by_buyer` filters `release_state <> 'refunded'`. The two describe different
    /// sale sets by construction.
    pub(crate) excluded: i64,
    /// The earned credit that survived. `kept + excluded` is the seller's canonical lifetime
    /// earnings, unchanged — the withholding is a PARTITION, never a new total.
    pub(crate) kept: i64,
    /// Of [`EarnedCredit::kept`], the part no payer could be named for — a subset, not a third
    /// term.
    ///
    /// Zero on every row today: every earned entry carries exactly one `payable:` sibling. It is
    /// carried anyway, because the day it is not zero is the day this figure stopped being
    /// computable, and a disclosure that hides its own remainder is how a withheld figure quietly
    /// becomes a guess.
    pub(crate) unattributed: i64,
}

impl Counted {
    /// How much of a seller's earnings the board leans on, given their canonical lifetime total.
    ///
    /// Takes the total rather than storing it, because the canonical figure has exactly one source
    /// — `ever_now_ledger::credited_totals`, which every one of these surfaces already reads for the
    /// `earnedMinor` it publishes — and a second copy kept here is a second number to keep true.
    ///
    /// **Where no partition could be computed, the whole of the figure counts.** That is not the
    /// rule failing towards credit: it is the rule not existing on that deployment. Linkage off
    /// means nothing CAN be excluded, and the hours half already degrades exactly this way — an
    /// empty `linked` set drops no sales, so every delivered second is counted. The boot log names
    /// the missing variable loudly, which is the difference between this and a silent zero.
    pub(crate) fn earned_counted_minor(&self, earned_minor: i64) -> i64 {
        self.earned
            .as_ref()
            .map_or(earned_minor, |earned| earned.kept)
    }

    /// What FR-041 withheld, or `0` where the rule could not run — the honest answer either way,
    /// since a deployment that cannot name a payer has excluded nothing.
    pub(crate) fn earned_excluded_minor(&self) -> i64 {
        self.earned.as_ref().map_or(0, |earned| earned.excluded)
    }

    /// The part of the counted figure no payer could be named for, or `0` where no partition ran.
    ///
    /// Zero in both cases and deliberately so: this field answers "how much of the figure we DID
    /// partition rests on an attribution we could not make", and where nothing was partitioned
    /// there is no such remainder to disclose. The absent case is carried by
    /// [`Counted::earned_counted_minor`] returning the full total, not by this reading high.
    pub(crate) fn earned_unattributed_minor(&self) -> i64 {
        self.earned.as_ref().map_or(0, |earned| earned.unattributed)
    }
}

/// [`Counted::earned_counted_minor`] for a row that may have no [`Counted`] at all.
///
/// One function rather than a closure repeated on each board surface, because the two absences it
/// folds together are a product statement and not a convenience: a seller `counted_page` never saw
/// and a deployment whose rail records no card identity have each had no rule applied to them, so
/// the whole of the figure counts. Two surfaces spelling that agreement differently is exactly the
/// drift [`Counted`]'s own doc was written about.
pub(crate) fn earned_counted_or_full(counted: Option<&Counted>, earned_minor: i64) -> i64 {
    counted.map_or(earned_minor, |counted| {
        counted.earned_counted_minor(earned_minor)
    })
}

/// The version FR-041's earned partition was computed under.
///
/// Its own constant rather than the risk plugin's `hours_definition`, because the two rules are
/// versioned separately: the hours figure is arithmetic the risk plugin owns, and this one is a
/// partition the composition root owns. A single version would make a change to either look like a
/// change to both.
pub(crate) const EARNED_DEFINITION: &str = "board-earned/1";

/// Applies FR-040's linkage and D10's cap to one page of board rows.
///
/// Linked-account sales — a seller paying themselves through a second account — receive zero board
/// hours and zero distinct-buyer credit (FR-041). Their money, fees and fulfilment are untouched;
/// the requirement is explicit that those facts are canonical and stay exactly as they are.
///
/// # Failing towards no credit, never towards credit
///
/// A rail that cannot answer returns an error and this propagates it, rather than treating the
/// failure as "nobody is linked". The two differ in the direction that matters: an empty answer
/// read as truth grants board credit every time the database hiccups, and that is the one way this
/// rule must never fail.
///
/// A deployment whose rail records no instrument identity at all is a different case, and is
/// handled honestly rather than silently: `linkage_ready()` is `false`, no exclusion is applied
/// because none can be computed, and the rail says so at boot naming the variable that is missing.
/// Without that flag an unconfigured deployment would look identical to a market where everybody is
/// a stranger.
pub(crate) async fn counted_for(
    conn: &mut sqlx::PgConnection,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    sellers: &[String],
    by_buyer: &HashMap<String, Vec<(String, i64)>>,
    earned_by_payer: &HashMap<String, Vec<(Option<String>, i64)>>,
) -> Result<HashMap<String, Counted>, ever_now_core::EverNowError> {
    // The one predicate, named once and used twice. The hours half and the earned half must agree
    // about whether this deployment can answer at all: a run where the linkage read was skipped but
    // the earned partition was still believed would publish a withholding computed from a map that
    // was never populated, which reads as "nothing was excluded" and is indistinguishable from the
    // truth. Both halves ask the same question, so they ask it in the same place.
    let ready = checkout.is_some_and(|deps| deps.backend.linkage_ready());
    let mut linked: HashSet<(String, String)> = HashSet::new();
    if let Some(deps) = checkout.filter(|_| ready) {
        // 🔑 The UNION of both maps, not `by_buyer` alone. `seller_hours_by_buyer` drops a refunded
        // sale and `map_refund` posts nothing on `seller:{handle}`, so a refunded sale's settle
        // credit is in `earned_by_payer` with no row in `by_buyer` at all. Asking only about the
        // hours map would mean a refunded linked sale is never asked about, and its money is
        // credited to a self-dealer for ever.
        let buyers: Vec<String> = by_buyer
            .values()
            .flatten()
            .map(|(buyer, _)| buyer.clone())
            .chain(
                earned_by_payer
                    .values()
                    .flatten()
                    .filter_map(|(buyer, _)| buyer.clone()),
            )
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        linked = deps
            .backend
            .linked_parties(conn, &deps.scope.platform_entity, sellers, &buyers)
            .await?;
    }
    Ok(sellers
        .iter()
        .map(|seller| {
            let rows = by_buyer.get(seller).map(Vec::as_slice).unwrap_or_default();
            let (dropped, kept): (Vec<_>, Vec<_>) = rows
                .iter()
                .partition(|(buyer, _)| linked.contains(&(seller.clone(), buyer.clone())));
            let kept: Vec<i64> = kept.into_iter().map(|(_, seconds)| *seconds).collect();

            // The same partition over money. An entry whose payer could not be named is NEVER
            // excluded — withholding on an absent fact would be an accusation nothing supports —
            // but it is counted separately so the row can say how much of its own figure rests on
            // an attribution it could not make.
            let credits = earned_by_payer
                .get(seller)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut excluded_minor = 0_i64;
            let mut kept_minor = 0_i64;
            let mut unattributed_minor = 0_i64;
            for (buyer, minor) in credits {
                match buyer {
                    Some(buyer) if linked.contains(&(seller.clone(), buyer.clone())) => {
                        excluded_minor = excluded_minor.saturating_add(*minor);
                    }
                    Some(_) => kept_minor = kept_minor.saturating_add(*minor),
                    None => {
                        kept_minor = kept_minor.saturating_add(*minor);
                        unattributed_minor = unattributed_minor.saturating_add(*minor);
                    }
                }
            }
            (
                seller.clone(),
                Counted {
                    buyers: i64::try_from(kept.len()).unwrap_or(i64::MAX),
                    excluded_seconds: dropped.iter().map(|(_, seconds)| *seconds).sum(),
                    hours: ever_now_plugin_risk::board_hours::counted_hours(&kept),
                    // 🛑 `None`, not three zeros, where the rule could not run. `earned_by_payer`
                    // is empty in that case for the same reason `linked` is — it was never read —
                    // and three zeros would say "we partitioned your earnings and kept none of
                    // them", which is the opposite of what happened. The callers turn this back
                    // into the seller's full total; a zero would have been published as one.
                    earned: ready.then_some(EarnedCredit {
                        excluded: excluded_minor,
                        kept: kept_minor,
                        unattributed: unattributed_minor,
                    }),
                },
            )
        })
        .collect())
}

/// The whole of FR-040/FR-041 for one page of sellers: the linkage read, the hours partition and
/// the earned partition, in one call.
///
/// Both board surfaces, the profile and the seller's own dashboard call THIS rather than the two
/// halves, because the halves must be paired — [`counted_for`] needs the earned split to build the
/// buyer set it asks the rail about, and a call site that passed an empty map would silently stop
/// asking about refunded linked sales. One function is one fewer pair anybody can transpose, which
/// is the same argument [`Counted`]'s own doc makes about the two board surfaces.
///
/// # Errors
/// [`ever_now_core::EverNowError`] from either read; a rail that cannot answer propagates rather than
/// crediting everybody.
pub(crate) async fn counted_page(
    conn: &mut sqlx::PgConnection,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    sellers: &[String],
    by_buyer: &HashMap<String, Vec<(String, i64)>>,
) -> Result<HashMap<String, Counted>, ever_now_core::EverNowError> {
    let earned_split = earned_by_payer_for(conn, checkout, sellers).await?;
    counted_for(conn, checkout, sellers, by_buyer, &earned_split).await
}

/// The earned partition for one page of sellers, keyed by handle, or an empty map when nothing can
/// be excluded.
///
/// Gated on `linkage_ready()` exactly as the linkage read itself is: on a deployment whose rail
/// records no instrument identity, nothing can be withheld, so the second query is **not issued at
/// all**. That is both the honest answer and the cheap one — it roughly doubles the posting-side
/// work of `credited_totals` on the hottest page in the product, and it disappears entirely where
/// it could not be used.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on a storage failure.
pub(crate) async fn earned_by_payer_for(
    conn: &mut sqlx::PgConnection,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    sellers: &[String],
) -> Result<HashMap<String, Vec<(Option<String>, i64)>>, ever_now_core::EverNowError> {
    earned_by_payer_since(conn, checkout, sellers, None, None).await
}

/// [`earned_by_payer_for`] over the credits posted in `[since, until)`; `None` leaves that side
/// open, so `(None, None)` is every credit.
async fn earned_by_payer_since(
    conn: &mut sqlx::PgConnection,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    sellers: &[String],
    since: Option<time::OffsetDateTime>,
    until: Option<time::OffsetDateTime>,
) -> Result<HashMap<String, Vec<(Option<String>, i64)>>, ever_now_core::EverNowError> {
    if checkout.is_none_or(|deps| !deps.backend.linkage_ready()) {
        return Ok(HashMap::new());
    }
    let keys: Vec<String> = sellers.iter().map(|s| format!("seller:{s}")).collect();
    let mut out: HashMap<String, Vec<(Option<String>, i64)>> = HashMap::new();
    for row in ever_now_ledger::credited_by_payer_since(conn, &keys, since, until).await? {
        let Some(handle) = row.seller_key.strip_prefix("seller:") else {
            continue;
        };
        out.entry(handle.to_owned())
            .or_default()
            .push((row.buyer, row.credited));
    }
    Ok(out)
}

/// D114's earned figure: each seller's earnings settled in `[since, until)` (`None` leaves that
/// side open), counted under FR-041's partition, so sales between a seller's own linked accounts
/// are withheld.
///
/// The partition the Earned column applies to a lifetime ([`counted_for`]), applied to the span's
/// credits alone; where no partition can run, the whole of the figure counts, exactly as it does
/// there. Hours play no part, so the hours map is empty. The gross and its partition read one
/// span, so neither can describe credits the other did not see.
///
/// # Errors
/// [`ever_now_core::EverNowError`] on storage failure.
pub(crate) async fn counted_earned_since(
    conn: &mut sqlx::PgConnection,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
    sellers: &[String],
    since: Option<time::OffsetDateTime>,
    until: Option<time::OffsetDateTime>,
) -> Result<HashMap<String, i64>, ever_now_core::EverNowError> {
    let keys: Vec<String> = sellers.iter().map(|s| format!("seller:{s}")).collect();
    let gross: HashMap<String, i64> =
        ever_now_ledger::credited_totals_since(conn, &keys, since, until)
            .await?
            .into_iter()
            .filter_map(|(key, minor)| {
                key.strip_prefix("seller:")
                    .map(|handle| (handle.to_owned(), minor))
            })
            .collect();
    let by_payer = earned_by_payer_since(conn, checkout, sellers, since, until).await?;
    let counted = counted_for(conn, checkout, sellers, &HashMap::new(), &by_payer).await?;
    Ok(sellers
        .iter()
        .map(|seller| {
            let full = gross.get(seller).copied().unwrap_or(0);
            (
                seller.clone(),
                earned_counted_or_full(counted.get(seller), full),
            )
        })
        .collect())
}

/// The three owners a board row's track record is composed from, read in one place.
///
/// Lifted out of [`tag_board`] rather than inlined so the two surfaces' composition stays legible
/// beside the ordering and truncation rules that are the actual subject of that function — and so
/// the reads themselves sit together, which is where it is visible that all three are keyed on the
/// same `sellers` slice and therefore cannot describe different populations.
struct TrackRecord {
    /// Delivered seconds, block, buyer count and paused flag — the auction plugin's row.
    track: HashMap<String, ever_now_plugin_auction::store::SellerStats>,
    /// The same delivered seconds, split by buyer — D10's input, from the same filter. The
    /// buyer's identity rides along because FR-041 drops a linked one before the cap is applied.
    by_buyer: HashMap<String, Vec<(String, i64)>>,
    /// Lifetime earnings, from the ledger, keyed `seller:{handle}` — net of unwound sales, and
    /// never raised by a payout the rail refused.
    earned: HashMap<String, i64>,
}

async fn track_record(
    conn: &mut sqlx::PgConnection,
    sellers: &[String],
) -> Result<TrackRecord, StatusCode> {
    let track = seller_stats(conn, sellers)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let track: HashMap<String, ever_now_plugin_auction::store::SellerStats> =
        track.into_iter().map(|s| (s.seller.clone(), s)).collect();
    let by_buyer = seller_hours_by_buyer(conn, sellers)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let keys: Vec<String> = sellers.iter().map(|s| format!("seller:{s}")).collect();
    let earned: HashMap<String, i64> = ever_now_ledger::credited_totals(conn, &keys)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .into_iter()
        .collect();
    Ok(TrackRecord {
        track,
        by_buyer,
        earned,
    })
}

/// Re-orders a tag board's rows for the view the reader asked for (D56's three).
///
/// `PaidRank` does nothing on purpose: the rows arrive ordered by `amount_minor DESC` from the
/// claims index, and re-sorting them would only give a second, weaker chance to disagree with the
/// `rank` each row already carries.
fn order_entries(entries: &mut [BoardEntry], sort: Sort) {
    match sort {
        Sort::PaidRank => {}
        // COUNTED hours — see `boards.rs`, where the same ordering is spelled for the same
        // reason: a board that ranked on hours the ruling says do not count would publish the cap
        // and then seat people around it. Delivered breaks the tie, so two sellers the cap treats
        // alike still order by the larger record rather than arbitrarily.
        Sort::HoursSold => entries.sort_by_key(|entry| {
            (
                core::cmp::Reverse(entry.seconds_counted),
                core::cmp::Reverse(entry.seconds_sold),
            )
        }),
        // COUNTED earnings, for the same reason the arm above orders on counted hours: a board
        // that publishes a withholding and then seats people by the money its own row says does
        // not count is ranking around its own disclosure. The full figure breaks the tie, so two
        // sellers the rule treats alike still order by the larger record rather than arbitrarily.
        Sort::Earned => entries.sort_by_key(|entry| {
            (
                core::cmp::Reverse(entry.earned_counted_minor),
                core::cmp::Reverse(entry.earned_minor),
            )
        }),
    }
}

/// `GET /v1/tags/{slug}/board`
///
/// The canonical form of a requested slug, or a 404.
///
/// Canonicalised here as well as on the claim lane, and the payload echoes the canonical name back.
/// Without this the two lanes disagree: a claim typed as `Marketing` lands on
/// `marketing`, so a board asked for under the typed spelling would find nothing and 404 a tag
/// that exists. Echoing it is what lets the WEB route notice it was asked for a non-canonical name
/// answer 301 — one source of truth for the rule, in one language, rather than a second copy of it
/// in TypeScript that can drift from this one.
///
/// A slug with no canonical form is a 404 rather than a 422: this handler's whole vocabulary is
/// "there is a board or there is not", and a name that cannot exist has no board.
///
/// # Errors
/// [`StatusCode::NOT_FOUND`] for a name that has no canonical form.
fn canonical_or_404(slug: &str) -> Result<String, StatusCode> {
    ever_now_plugin_tags::slug::canonical_slug(slug).map_err(|_| StatusCode::NOT_FOUND)
}

/// Why a tag board was not answered: a bare status, exactly as before filters existed, or a refused
/// filter's `422` and its sentence (spec 036 FR-002, FR-003).
///
/// Two shapes rather than one, because every refusal this route gave before filters was a status
/// with no body, and a request without a filter is answered exactly as it was (FR-004).
#[derive(Debug)]
pub enum BoardRefusal {
    /// The status alone: `404` for no board, `503` when a store cannot answer.
    Status(StatusCode),
    /// A filter refused before anything was read.
    Filter(FilterRefusal),
}

impl From<StatusCode> for BoardRefusal {
    fn from(status: StatusCode) -> Self {
        Self::Status(status)
    }
}

impl From<FilterRefusal> for BoardRefusal {
    fn from(refusal: FilterRefusal) -> Self {
        Self::Filter(refusal)
    }
}

impl axum::response::IntoResponse for BoardRefusal {
    fn into_response(self) -> Response {
        match self {
            Self::Status(status) => status.into_response(),
            Self::Filter(refusal) => refusal.into_response(),
        }
    }
}

/// # Errors
/// 503 if the database is unavailable, 404 if the tag has no claims today in this market, 422 for a
/// filter refused (spec 036) — before anything is read.
pub async fn tag_board(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<BoardQuery>,
    // Every parameter again, as pairs: the filter's own parse, which sees a repeat that the typed
    // query above would have merged or refused with a `400` (spec 036 FR-001).
    Query(pairs): Query<Vec<(String, String)>>,
) -> Result<Json<Board>, BoardRefusal> {
    let filter = BoardFilter::parse(
        pairs
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )?;
    read_tag_board(&state, &slug, &query, &filter)
        .await
        .map(Json)
}

/// The tag board for `slug`, narrowed by `filter`: the route's body, and what MCP's
/// `get_tag_ranking` calls with the filter it parsed from its own arguments (spec 036 FR-014).
///
/// With no filter this is the board as it always was (FR-004). With one, the top [`RESORT_POOL`] by
/// paid rank are searched whatever the sort, narrowed by their owners, then ordered and cut
/// (FR-005); every row keeps its paid rank, and `filters` and `population` say what was asked and
/// what was searched (FR-010).
///
/// # Errors
/// As [`tag_board`].
pub(crate) async fn read_tag_board(
    state: &AppState,
    slug: &str,
    query: &BoardQuery,
    filter: &BoardFilter,
) -> Result<Board, BoardRefusal> {
    let slug = canonical_or_404(slug)?;
    // FR-003, still before any read: a facet that can never match here is a refusal, not a blank.
    filter.refuse_on(query.market)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err(StatusCode::SERVICE_UNAVAILABLE.into());
    };
    let mut conn = pool
        .acquire()
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let limit = query.limit.clamp(1, MAX_LIMIT);
    let now = OffsetDateTime::now_utc();
    let today = day_of(now);
    let market = query.market.column_value();

    // Paid ordering needs only `limit` rows; the enriched orderings need the pool to re-sort, and a
    // filter needs it to search — one bound for every view that is not the plain paid page.
    let fetch = match query.sort {
        Sort::PaidRank if filter.is_empty() => limit,
        Sort::PaidRank | Sort::HoursSold | Sort::Earned => RESORT_POOL,
    };
    let rows = board(&mut conn, &slug, "", market, today, fetch)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if rows.is_empty() {
        return Err(StatusCode::NOT_FOUND.into());
    }
    // 🛑 The PAID rank, numbered from the claims index's own ordering BEFORE anything narrows or
    // re-sorts the rows — see [`board_entries`]. A filtered row is "#4" because it is fourth on the
    // board, not because it is fourth of what matched (spec 036 FR-005).
    let mut ranked: Vec<(i64, BoardRow)> = (1_i64..).zip(rows).collect();
    let population = crate::board_filter::narrow(
        &mut conn,
        filter,
        &mut ranked,
        |(_, row)| row.seller.as_str(),
        now,
    )
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if population.is_some() && query.sort == Sort::PaidRank {
        // Still in paid order, so only the rows that will be sent need their track record.
        ranked.truncate(usize::try_from(limit).unwrap_or(50));
    }

    let mut entries = board_entries(&mut conn, state, ranked, market).await?;
    order_entries(&mut entries, query.sort);
    entries.truncate(usize::try_from(limit).unwrap_or(50));

    attach_cards(&mut conn, &mut entries).await?;
    attach_tags(&mut conn, &mut entries, market, today).await?;
    let shown: Vec<String> = entries.iter().map(|entry| entry.handle.clone()).collect();
    let pro = crate::fees::pro_sellers(&mut conn, state, &shown, now)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let mut billing = billing_badges(&mut conn, &shown)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    for entry in &mut entries {
        entry.pro = pro.contains(&entry.handle);
        // After Pro and after the cards, because the set is derived from both.
        entry.badges = crate::operated::badges(&entry.kind, entry.badge_facts, entry.pro);
        entry.billing = billing
            .remove(&entry.handle)
            .unwrap_or(serde_json::Value::Null);
    }

    let total = board_size(&mut conn, &slug, "", market, today)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;

    Ok(Board {
        tag: slug,
        market: query.market,
        sort: query.sort,
        entries,
        total_claims: total,
        filters: population.map(|_| filter.clone()),
        population,
    })
}

/// The board rows for `ranked`, each at the paid rank it carries, with the track record of the
/// three owners composed in: the auction plugin's delivery and buyers, FR-040/D10's counted hours,
/// and the ledger's earnings. Cards, tags and badges come after the cut ([`attach_cards`]).
///
/// # Errors
/// `503` when any of the owners cannot answer.
async fn board_entries(
    conn: &mut sqlx::PgConnection,
    state: &AppState,
    ranked: Vec<(i64, BoardRow)>,
    market: &str,
) -> Result<Vec<BoardEntry>, StatusCode> {
    // Enrichment: the same three-owner composition as the cross-tag boards (boards.rs).
    let sellers: Vec<String> = ranked.iter().map(|(_, row)| row.seller.clone()).collect();
    let TrackRecord {
        track,
        by_buyer,
        earned,
    } = track_record(conn, &sellers).await?;
    // FR-040 + D10, in one place for both board surfaces. A rail that cannot answer fails the
    // request rather than crediting everybody, which is the direction this rule must never slip.
    let counted = counted_page(conn, state.checkout.as_ref(), &sellers, &by_buyer)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;

    Ok(ranked
        .into_iter()
        .map(|(rank, row)| {
            let record = track.get(&row.seller);
            let seconds_sold = record.map_or(0, |s| s.seconds_sold);
            // D10's cap. Composed here, not in either plugin: the per-buyer split belongs to the
            // auction plugin and the arithmetic to the risk plugin, and T4 forbids the sibling
            // edge that would let one ask the other. The cross-tag boards compose the same two.
            let counted = counted.get(&row.seller);
            let hours = counted.map_or_else(|| counted_hours(&[]), |counted| counted.hours);
            let block = record.map(|s| s.block_nanos);
            let earned_minor = earned
                .get(&format!("seller:{}", row.seller))
                .copied()
                .unwrap_or(0);
            BoardEntry {
                // 🛑 The PAID rank, assigned from the claims index's own ordering and carried
                // through whatever re-sort follows — never the row's position in the final list.
                //
                // The index after sorting would make `?sort=earned` print a position nobody
                // bought: a seller who paid $22.50 rendered as "#1" because they had earned the
                // most. On the one board in the product whose entire disclosure is
                // *"ranked by what sellers paid to appear here today"*, a `#` that means something
                // else on two of the three views is the disclosure quietly becoming false. D48
                // fixes the DEFAULT ordering and D56 adds the other two as views; neither makes a
                // rank purchasable by delivering hours.
                //
                // `rows` arrives ordered by `amount_minor DESC` from `board()`, so the enumeration
                // index IS the paid position — including inside the RESORT_POOL, where the pool is
                // the top N by paid rank and a row's position in it is its rank on the board. The
                // number is taken in `read_tag_board` before a filter narrows the pool (spec 036
                // FR-005), so a filtered view prints the same `#` the unfiltered board does.
                rank,
                handle: row.seller,
                // The card fields are filled in AFTER the truncation below — see the comment there.
                display_name: None,
                bio: None,
                links: Vec::new(),
                // Filled after the truncation below, beside the cards, for the same bound.
                tags: Vec::new(),
                // The FALLBACK only — overwritten below from the seller's own card when they
                // wrote one. A seller with no card has declared nothing, and the board they paid
                // onto is the closest thing to a declaration they have made.
                kind: market.to_owned(),
                amount_minor: row.paid_minor,
                slot_preset: block.map(preset_key).unwrap_or_default(),
                seconds_sold,
                seconds_counted: hours.counted_seconds,
                // Everything the board did NOT count, whatever the reason — the cap's trim and any
                // sale excluded as the seller's own. Computed against the delivered total rather
                // than taken from the allocation, which never saw the excluded sales at all.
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
                earned_counted_minor: earned_counted_or_full(counted, earned_minor),
                earned_excluded_minor: counted.map_or(0, Counted::earned_excluded_minor),
                earned_unattributed_minor: counted.map_or(0, Counted::earned_unattributed_minor),
                earned_definition: crate::board::EARNED_DEFINITION,
                // D10's denominator and D43's board label, both from the listing batch above.
                // A seller with no listing row at all reads as 0 buyers and not paused, which is
                // the honest pair: they have delivered nothing, and they have not asked to stop.
                // FR-041: a linked buyer earns no distinct-buyer credit either, so this is the
                // count AFTER the filter — derived from the same list the hours are, so a row can
                // never say "2 buyers" while counting one of them.
                distinct_buyers: counted.map_or(0, |counted| counted.buyers),
                paused: record.is_some_and(|s| s.paused),
                // The no-card default, overwritten below from the seller's own card.
                concurrency: 1,
                // Set below, for the rows actually sent.
                pro: false,
                badges: Vec::new(),
                badge_facts: ever_now_plugin_profiles::badges::BadgeFacts::default(),
                operated_by: None,
                billing: serde_json::Value::Null,
                // From the row itself, so the two moments survive the hours/earned re-sort below
                // — they travel WITH the seller, not with the position, and a re-sorted row must
                // not end up wearing the tenure of the row that sat there before the re-sort.
                ranked_since: row.ranked_since,
                last_claimed_at: row.last_claimed_at,
            }
        })
        .collect())
}

/// Fills each row's card fields — name, bio, links, kind and concurrency — from the sellers' own
/// profile cards.
///
/// # Errors
/// `503` when the profiles store cannot answer, like the batches beside it.
async fn attach_cards(
    conn: &mut sqlx::PgConnection,
    entries: &mut [BoardEntry],
) -> Result<(), StatusCode> {
    // ⚠️ The profiles are read HERE, after the truncation, and the position is load-bearing.
    //
    // `sort=hoursSold|earned` fetches RESORT_POOL (1,000) claimants because the signal it orders on
    // lives with another owner and can only be sorted after enrichment. Reading cards up with the
    // other two batches would therefore pull a thousand cards and their links to render fifty rows
    // — the two cheap integer batches are what that pool was sized for, and a card carries a bio
    // and up to four links. After the truncation the set is exactly the rows that will be sent, so
    // this batch is bounded by `limit` (≤ MAX_LIMIT) on every ordering.
    let shown: Vec<String> = entries.iter().map(|entry| entry.handle.clone()).collect();
    let mut cards = seller_cards(conn, &shown)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    for entry in entries.iter_mut() {
        // `rank` is NOT reassigned here — it is the paid position, set above from the claims
        // index's ordering. Renumbering by the final list is what printed an unbought rank on the
        // hours and earned views.
        //
        // A seller who never wrote a card is the normal case, and it stays the empty row rather
        // than a placeholder: a board says what sellers wrote, not what they could have written.
        if let Some(card) = cards.remove(&entry.handle) {
            entry.display_name = card.display_name;
            entry.bio = card.bio;
            entry.links = card.links;
            // The disclosure comes from the seller, not from the reader's query string (D54.3).
            // Guarded on non-empty so a card row that somehow holds no kind cannot blank the
            // field: an empty species on a public row is worse than the market fallback.
            if !card.kind.is_empty() {
                entry.kind = card.kind;
            }
            entry.concurrency = card.concurrency;
            entry.badge_facts = card.badge_facts;
            entry.operated_by = card.operated_by;
        }
    }
    Ok(())
}

/// Fills each row's `tags`: the boards its seller holds today, for the row's tags line.
///
/// Called after the truncation, for the reason the cards are read there: on the hours and earned
/// views the pool is a thousand claimants, and this batch must be bounded by the rows actually sent.
///
/// # Errors
/// `503` when the ranks store cannot answer, like the batches beside it.
async fn attach_tags(
    conn: &mut sqlx::PgConnection,
    entries: &mut [BoardEntry],
    market: &str,
    day: time::Date,
) -> Result<(), StatusCode> {
    let shown: Vec<String> = entries.iter().map(|entry| entry.handle.clone()).collect();
    let mut held = tag_ranks(conn, &shown, market, day, BOARD_TAGS)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    for entry in entries {
        entry.tags = held
            .remove(&entry.handle)
            .unwrap_or_default()
            .into_iter()
            .map(|position| BoardTagRank {
                tag: position.tag,
                rank: Some(position.rank),
            })
            .collect();
    }
    Ok(())
}

/// The display key for a listing's block, from its duration.
///
/// The ladder's durations are product law (D44/D50); an off-ladder duration — possible for a
/// listing created before a ladder change — displays as empty rather than as the nearest rung,
/// because rounding a block is misdescribing what the buyer would buy.
fn preset_key(block_nanos: i64) -> String {
    // The ladder's day/week/month are WORKING time — 8 h, 40 h, 176 h (`SlotPreset::duration`).
    // The canonical test below pins every arm to the real ladder, which already caught one
    // hand-typed calendar-time guess here.
    match block_nanos {
        360_000_000_000 => "six_minutes",
        900_000_000_000 => "quarter_hour",
        1_800_000_000_000 => "half_hour",
        3_600_000_000_000 => "hour",
        28_800_000_000_000 => "day",
        144_000_000_000_000 => "week",
        633_600_000_000_000 => "month",
        _ => "",
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        BOARD_BIO_CHARS, BOARD_LINKS, BoardQuery, MAX_LIMIT, Market, default_limit, default_market,
        default_sort, shorten,
    };

    fn query(limit: i64) -> BoardQuery {
        BoardQuery {
            limit,
            market: default_market(),
            sort: default_sort(),
        }
    }

    #[test]
    fn the_client_supplied_limit_is_clamped() {
        // The limit arrives from the network. Without clamping, one request asks for every claim
        // on the busiest tag and turns an indexed query into a scan.
        assert_eq!(query(10_000).limit.clamp(1, MAX_LIMIT), MAX_LIMIT);
        assert_eq!(query(-5).limit.clamp(1, MAX_LIMIT), 1);
        assert_eq!(query(25).limit.clamp(1, MAX_LIMIT), 25);
    }

    /// The default market is the one an unqualified visit lands on (D54).
    #[test]
    fn the_default_market_is_people() {
        assert_eq!(default_market(), Market::Human);
        assert_eq!(Market::Human.column_value(), "human");
        assert_eq!(Market::Agent.column_value(), "agent");
        assert_eq!(Market::Team.column_value(), "team");
    }

    /// Paid rank is the default ordering (D48) — the one the board discloses in its own copy.
    #[test]
    fn the_default_ordering_is_paid_rank() {
        assert_eq!(default_sort(), super::Sort::PaidRank);
    }

    #[test]
    fn the_default_page_is_small() {
        assert_eq!(default_limit(), 50);
        assert!(default_limit() <= MAX_LIMIT);
    }

    /// Every rung of the REAL ladder renders its serde name — asserted against `SlotPreset`
    /// itself, so a ladder change breaks this test instead of silently blanking a column. An
    /// off-ladder block renders NOTHING rather than the nearest rung: a board must not
    /// misdescribe what a buyer would buy.
    #[test]
    fn preset_keys_cover_the_ladder_and_refuse_to_round() {
        use ever_now_core::SlotPreset;
        for (preset, key) in [
            (SlotPreset::SixMinutes, "six_minutes"),
            (SlotPreset::QuarterHour, "quarter_hour"),
            (SlotPreset::HalfHour, "half_hour"),
            (SlotPreset::Hour, "hour"),
            (SlotPreset::Day, "day"),
            (SlotPreset::Week, "week"),
            (SlotPreset::Month, "month"),
        ] {
            let nanos = i64::try_from(preset.duration().nanos()).expect("ladder fits i64");
            assert_eq!(
                super::preset_key(nanos),
                key,
                "rung {key} must render its name"
            );
        }
        assert_eq!(
            super::preset_key(123),
            "",
            "off-ladder blocks refuse to round"
        );
    }

    /// The row's bio is cut by CHARACTERS, and the control is that a short one is untouched.
    ///
    /// The multibyte case is the one that matters: a bio is free text from anyone in the world, so
    /// a byte-slice would panic mid-codepoint on the first seller who writes in Japanese — on a
    /// public board endpoint, which turns one seller's profile into a 500 for the whole page.
    #[test]
    fn a_bio_is_cut_by_characters_and_a_short_one_is_left_alone() {
        // The control FIRST: a bio inside the budget comes back byte for byte, with no ellipsis
        // bolted onto the end. Without it, "the long one was cut" would also pass for a function
        // that truncated everything.
        let short = "I fix Rust services.";
        assert_eq!(shorten(short, BOARD_BIO_CHARS), short);
        // Exactly at the budget is still not "too long" — an off-by-one here would put an ellipsis
        // on a bio that was complete.
        let exact = "x".repeat(BOARD_BIO_CHARS);
        assert_eq!(shorten(&exact, BOARD_BIO_CHARS), exact);

        let long = "y".repeat(BOARD_BIO_CHARS + 40);
        let cut = shorten(&long, BOARD_BIO_CHARS);
        assert_eq!(
            cut.chars().count(),
            BOARD_BIO_CHARS + 1,
            "the kept text plus the ellipsis"
        );
        assert!(cut.ends_with('…'), "a cut bio says it was cut");

        // Multibyte, and a `char_indices`-unaware cut would panic rather than fail an assertion.
        // 4 characters, 12 bytes: a byte cut at 3 would land inside the third codepoint.
        let japanese = "時間を売ります";
        assert_eq!(shorten(japanese, 3), "時間を…");
        // Combining and astral characters travel as one `char` each here, which is the honest unit
        // for a budget expressed in characters.
        assert_eq!(shorten("👩‍🔬 sells hours", 1), "👩…");

        // The ellipsis lands against a word, not after a space.
        assert_eq!(shorten("ab cd", 3), "ab…");
    }

    /// The two row budgets are small on purpose — see their doc comments. Pinned so a later "just
    /// bump it" is a visible decision rather than a silent one on the busiest page in the product.
    ///
    /// The link cap is a `const` assertion because it relates two constants: clippy is right that
    /// a runtime `assert!` over two of them is decided at compile time, and a `const` block makes
    /// a violation a BUILD failure rather than a test one — which is the stronger place for it.
    #[test]
    fn the_row_budgets_stay_small() {
        assert_eq!(BOARD_BIO_CHARS, 360);
        const {
            assert!(
                BOARD_LINKS < ever_now_plugin_profiles::store::MAX_LINKS,
                "a row shows FEWER links than a card, or the cap buys nothing"
            );
        }
    }
}
