// SPDX-License-Identifier: Apache-2.0
//! The **real-entity** corpus: listings, rounds, bids, slots, rank claims — and the ledger
//! entries behind every cent of it.
//!
//! [`ever_now_db::seed`] builds the *synthetic* corpus (`seed_*` tables) that the board measurements
//! run against. This module builds the corpus the **product** runs against: the same tables the
//! live flow writes (`p_auction.*`, `p_ranks.*`, `ledger_*`), at the scale D24 requires the
//! product to be exercised at (measure at 100k+), so a browsed page, a bid, a claim and a
//! reconciliation all happen against a marketplace-shaped database rather than an empty one.
//!
//! # Properties
//!
//! **Additive and idempotent — never destructive.** The dev database also holds real demo
//! activity (a browsing owner's live bids). Every generated row has a deterministic identity —
//! handles, tag slugs and ULIDs are all derived from `rng_seed` — and every insert is
//! `ON CONFLICT DO NOTHING`, so a rerun completes a partial seed instead of duplicating or
//! truncating anything. Ledger idempotency is the real thing: every entry carries a
//! deterministic reference and [`ever_now_ledger::post_batch`] skips references already claimed.
//!
//! **The money is real.** Every sold slot and every rank claim posts the same entries the live
//! flow posts — same kinds, same account keys, same fee arithmetic
//! ([`ever_now_core::FeeSchedule::D115`], [`ever_now_core::FeeBand::fee`] — D72 §2.6's round-up on
//! both sides, so a seeded fractional-cent sale reconciles against a live one), same hash chain,
//! via the same crate. After a
//! seed, `ever-now-admin verify-ledger` must pass and the books must reconcile against the slots; a seeded
//! corpus whose money didn't add up would poison every later measurement of the real thing.
//! The shapes are mirrored from `ever-now-plugin-host/src/apply.rs` (`map_capture`, `map_settle`,
//! `map_hold`, `map_refund*`); if those mappings change, `verify-ledger` still passes (the chain
//! is self-consistent) but reconciliation tests comparing seeded history to new live entries
//! will flag the drift — which is the correct failure.
//!
//! **Power-law, like [`ever_now_db::seed`].** A few sellers make most sales; a few tags absorb most
//! claims; most sellers have sold nothing. Reuses the same [`Rng`].
//!
//! # What is deliberately NOT seeded
//!
//! - **Non-USD money.** A seller's ledger account is created in the currency of their first
//!   settle, and the currency-match trigger (D72) then refuses other currencies — per-currency
//!   sub-accounts are an open product gap tracked on the roadmap. Seeding EUR sales today would
//!   wedge those sellers' accounts. Listings are seeded USD-only for the same reason.
//! - **Profiles, in this scale corpus.** Its human/agent/team kind exists only in the synthetic
//!   corpus: rank-claim `market` is derived deterministically ([`seller_kind`]), so a seller's
//!   kind is the board it ranks on, and a seeded team has no member list (spec 032 FR-013, D38).
//!   The demo corpus below writes profiles.
//! - **Historic holds for losing bids.** Losing bids' holds net to zero and were released; the
//!   pairs are posted only for currently-open auctions, where they are live obligations.
//!
//! # A seeded corpus must not enqueue rail work that can never complete
//!
//! Everything above posts money **directly** to the ledger: no `MoneyCommand`, no `apply()`, and
//! therefore no `money.rail` job. The open-auction lane is the exception, and it is the exception
//! by design — it leaves a real `auction.close` job so the worker finishes those auctions through
//! the live path. That close then dispatches the winner's capture, which names a hold **no rail has
//! ever heard of**. On the fake rail nothing noticed; on the real Stripe test rail every seeded
//! close retried with *"needs `money.hold|…` to have reached the rail first; it is never
//! attempted"* and then PARKED — correct D95 §Q17 behaviour on data that can never settle, and
//! operator noise every seeded environment inherited.
//!
//! So every seeded leader's money is recorded in `ever_now_rail_call` as
//! [`ever_now_db::STATE_SEEDED`], carrying a synthetic `seed:`-prefixed handle. The dispatcher
//! recognises that pair and settles the dependent movement **inside the corpus**, with no provider
//! call — and records that dependent movement as `seeded` too, so a movement built on it in turn
//! (an outbid leader's release or refund) takes the same arm. Nothing is ever recorded as a rail
//! success, which is the D95 line: a seeded capture must not look like a real Stripe capture
//! anywhere an operator or a report reads it.
//!
//! **The lane matters.** `Lane::for_duration` splits at eight hours: at or below, a bid is *held*
//! and captured at close; above, it is *captured* at once and losers are refunded. Posting a
//! `money.hold` for every seeded open round would hand the live engine, on a week- or month-block
//! round, a leader whose `money_ref` it reads as a capture that does not exist. The seed books the
//! lane's own movement, which is what makes "no seeded round parks" true
//! rather than true-for-the-short-blocks.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use ever_now_core::{
    Currency, FeeBand, FeeSchedule, MinimumSale, Money, MoneyCommand, Rate, SellerKind, SlotPreset,
};
use ever_now_db::PgPool;
use ever_now_db::rail_calls::{self, SeededCall};
use ever_now_db::seed::Rng;
use ever_now_ledger::{NewEntry, Posting, post_batch};
use ever_now_plugin_auction::MANIFEST;
use ever_now_plugin_auction::engine::Lane;
use sqlx::{Acquire as _, PgConnection, Row as _};
use time::{Date, Duration, OffsetDateTime};
use ulid::Ulid;

type BoxError = Box<dyn std::error::Error>;

/// Rows per bulk insert. Large enough that the round trips vanish; small enough that a chunk's
/// buffers stay in cache and a failure loses seconds, not the run.
const CHUNK: usize = 5_000;

// ── The vocabulary the corpus is spelled in ──────────────────────────────────
// Word lists, not numbered handles: the product is browsed by humans now, and `seller-047291`
// reads as a fixture, which taints every screenshot and every judgement of a page's real feel.

const FIRST: &[&str] = &[
    "maya", "arjun", "sofia", "liam", "yuki", "amara", "diego", "elena", "kwame", "ingrid",
    "rafael", "priya", "oskar", "leila", "mateo", "hana", "viktor", "zara", "tomas", "aisha",
    "felix", "nadia", "ivan", "carmen", "jonas", "mei", "andrei", "lucia", "noah", "fatima",
    "emil", "rosa", "dmitri", "anya", "pablo", "sanne", "milan", "ada", "ravi", "clara", "stefan",
    "iris", "omar", "vera", "hugo", "lena", "akira", "petra", "bruno", "eva", "marco", "tara",
    "jens", "alma", "kofi", "nina", "ilya", "ruth", "dario", "wren", "sven", "noor", "tariq",
    "june",
];
const LAST: &[&str] = &[
    "chen",
    "okafor",
    "silva",
    "novak",
    "haddad",
    "kim",
    "muller",
    "rossi",
    "tanaka",
    "petrov",
    "garcia",
    "nakamura",
    "kowalski",
    "osei",
    "lindqvist",
    "moreau",
    "santos",
    "yilmaz",
    "patel",
    "berg",
    "costa",
    "sato",
    "dubois",
    "eriksen",
    "ferreira",
    "gruber",
    "horvat",
    "ito",
    "jansen",
    "keller",
    "larsen",
    "mendes",
    "nagy",
    "olsen",
    "pavlov",
    "quint",
    "ricci",
    "schmidt",
    "tran",
    "ueda",
    "varga",
    "weber",
    "xu",
    "yamada",
    "zeman",
    "adeyemi",
    "bakker",
    "castillo",
    "dvorak",
    "engel",
    "fontaine",
    "gomez",
    "hansen",
    "iversen",
    "jelinek",
    "kraus",
    "lombardi",
    "meier",
    "nilsson",
    "orlov",
    "papas",
    "romero",
    "sokolov",
    "toth",
];
const SKILLS: &[&str] = &[
    "logo-design",
    "brand-identity",
    "ui-design",
    "ux-research",
    "illustration",
    "motion-design",
    "rust",
    "typescript",
    "react",
    "solidjs",
    "python",
    "go",
    "kubernetes",
    "postgres",
    "code-review",
    "system-design",
    "security-audit",
    "performance-tuning",
    "data-engineering",
    "machine-learning",
    "prompt-engineering",
    "agent-ops",
    "seo",
    "copywriting",
    "content-strategy",
    "email-marketing",
    "growth",
    "ads-audit",
    "analytics",
    "product-management",
    "roadmapping",
    "user-interviews",
    "pitch-coaching",
    "fundraising",
    "financial-modeling",
    "bookkeeping",
    "tax-advice",
    "legal-review",
    "contract-drafting",
    "immigration-advice",
    "hr-consulting",
    "recruiting",
    "resume-review",
    "interview-prep",
    "career-coaching",
    "leadership-coaching",
    "therapy-adjacent-coaching",
    "meditation",
    "yoga",
    "personal-training",
    "nutrition",
    "physio-advice",
    "spanish",
    "german",
    "french",
    "japanese",
    "mandarin",
    "english-tutoring",
    "math-tutoring",
    "physics-tutoring",
    "music-theory",
    "guitar",
    "piano",
    "vocal-coaching",
    "music-production",
    "podcast-editing",
    "video-editing",
    "photography",
    "photo-retouching",
    "3d-modeling",
    "game-design",
    "level-design",
    "writing",
    "editing",
    "proofreading",
    "translation",
    "voice-over",
    "plumbing-advice",
    "electrical-advice",
    "carpentry",
    "interior-design",
    "architecture-review",
    "landscaping",
    "gardening",
    "car-repair-advice",
    "travel-planning",
    "event-planning",
    "wedding-planning",
    "chess",
    "poker-coaching",
    "esports-coaching",
    "streaming-setup",
    "astrology",
    "tarot",
    "genealogy",
    "wine",
    "coffee",
    "cooking",
    "baking",
    "sommelier",
];
const QUALIFIERS: &[&str] = &[
    "",
    "mentorship",
    "audit",
    "sprint",
    "review",
    "office-hours",
    "teardown",
    "workshop",
    "consult",
    "pairing",
    "crash-course",
    "deep-dive",
    "q-and-a",
    "portfolio-review",
    "second-opinion",
    "roadmap",
    "kickoff",
    "retainer",
    "emergency",
    "onboarding",
];
const LOCALES: &[&str] = &[
    "en-us", "en-gb", "de-de", "de-be", "fr-fr", "es-es", "pt-br", "ja-jp", "hi-in", "uk-ua",
    "pl-pl", "nl-nl",
];

/// `splitmix64` finalizer — same avalanche [`ever_now_db::seed`] uses, for the same reason: two
/// decisions derived from one index must not correlate through shared factors.
const fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// How big a market to build.
#[derive(Debug, Clone, Copy)]
pub struct MarketPlan {
    /// Sellers, each with a listing.
    pub sellers: usize,
    /// Distinct tags claims spread across.
    pub tags: usize,
    /// Historical sold slots (each with its money).
    pub sold_slots: usize,
    /// Rank claims across tags, locales, markets and days.
    pub claims: usize,
    /// Auctions open right now, each with a live leader and a scheduled close job.
    pub open_auctions: usize,
    /// How many days of history to spread sales and claims across.
    pub days: i64,
    /// The PRNG seed. Same seed, same corpus — including all identities.
    pub rng_seed: u64,
    /// Record every open round's leader money as a **seeded** `ever_now_rail_call`. Leave this on.
    ///
    /// It is what lets the live close of a seeded auction settle inside the corpus instead of
    /// dispatching a capture against a hold no provider has ever seen (see the module docs). The
    /// CLI always sets it; the only caller that turns it off is the regression control that has to
    /// reproduce a corpus without it and show it parking, because an assertion that no job parks is
    /// worth nothing without a control that parks.
    pub record_rail_calls: bool,
}

impl Default for MarketPlan {
    /// The scale D24 requires: 100k+ of every principal entity.
    fn default() -> Self {
        Self {
            sellers: 100_000,
            tags: 2_000,
            sold_slots: 150_000,
            claims: 250_000,
            open_auctions: 2_000,
            days: 60,
            rng_seed: 42,
            record_rail_calls: true,
        }
    }
}

/// What the market corpus now contains (totals, not deltas — a measurement names its corpus).
#[derive(Debug, Default, Clone, Copy)]
pub struct MarketReport {
    /// Listings in the corpus.
    pub listings: i64,
    /// Auction rounds, open and settled.
    pub rounds: i64,
    /// Bids across every round.
    pub bids: i64,
    /// Sold slots.
    pub slots: i64,
    /// Rank claims.
    pub claims: i64,
    /// Board tenures: one row per (seller, board) the corpus has ever claimed onto.
    ///
    /// Reported beside `claims` rather than assumed from it, because these two counts drifting
    /// apart is exactly the state the corpus was in before: claims present, tenure empty, and
    /// every board row and profile silently missing "ranked since". A number nobody prints is a
    /// number nobody notices is zero.
    pub tenures: i64,
    /// Ledger entries on the chain.
    pub ledger_entries: i64,
    /// Ledger entries this run posted.
    pub posted: u64,
    /// Ledger entries this run recognised as already present.
    pub skipped: u64,
    /// Open-auction leaders newly recorded as movements that exist only in this corpus.
    ///
    /// Zero on a rerun for the same reason `skipped` is non-zero: the rows are already there.
    pub seeded_rail_calls: u64,
}

fn handle(seed: u64, i: u64) -> String {
    let a = mix(seed ^ i);
    let last = LAST[usize::try_from((a >> 6) % 64).unwrap_or(0)];
    // A team's handle names a crew, never a person. A seeded team writes no card and no member
    // list — nothing about who is on it is public until somebody claims it (D38) — so a person's
    // name in its handle would be the one statement about its members the corpus makes.
    //
    // It is also a handle no human seller is ever minted under, which is what keeps a rerun over
    // an older database honest: an index that a corpus without the Teams board made a human seller
    // becomes a NEW seller on the Teams board, instead of that human's board history gaining a second segment
    // — a seller the boards describe two ways, whom `seller_kind::effective` then describes
    // neither way.
    if matches!(seller_kind(i), SellerKind::Team) {
        return format!("{last}-crew-{}", radix36(i));
    }
    format!(
        "{}-{last}-{}",
        FIRST[usize::try_from(a % 64).unwrap_or(0)],
        radix36(i)
    )
}

/// Each party's volume per calendar month, so the seeded fees follow D115's marginal schedule:
/// every sale is priced from what that buyer (or seller) had already bought (or sold) that month
/// in the corpus, then added to it. Seeded in corpus order, which is not strictly chronological
/// within a month; the totals and the bands are what a reader of the ledger can check.
#[derive(Default)]
struct MonthVolumes(HashMap<(String, i32, u8), i64>);

impl MonthVolumes {
    /// The fee on `price` for `who` in `at`'s month, then counts the price toward that month.
    fn take(
        &mut self,
        who: &str,
        at: OffsetDateTime,
        band: FeeBand,
        price: Money,
    ) -> Result<Money, BoxError> {
        let at = at.to_offset(time::UtcOffset::UTC);
        let volume = self
            .0
            .entry((who.to_owned(), at.year(), u8::from(at.month())))
            .or_insert(0);
        let fee = band.fee(price, *volume)?;
        *volume = volume.saturating_add(price.minor());
        Ok(fee)
    }
}

fn guest(seed: u64, i: u64) -> String {
    let a = mix(seed ^ 0xB0B0 ^ i);
    format!(
        "guest-{}-{}",
        FIRST[usize::try_from(a % 64).unwrap_or(0)],
        radix36(i)
    )
}

fn tag_slug(i: u64) -> String {
    let skill = SKILLS[usize::try_from(i).unwrap_or(0) % SKILLS.len()];
    let qualifier = QUALIFIERS[(usize::try_from(i).unwrap_or(0) / SKILLS.len()) % QUALIFIERS.len()];
    if qualifier.is_empty() {
        skill.to_owned()
    } else {
        format!("{skill}-{qualifier}")
    }
}

fn radix36(mut n: u64) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".to_owned();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[usize::try_from(n % 36).unwrap_or(0)]);
        n /= 36;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// A deterministic ULID: real timestamp bits (so ordering behaves), seeded random bits (so a
/// rerun regenerates the SAME id and `ON CONFLICT DO NOTHING` makes the rerun a no-op).
fn det_ulid(seed: u64, namespace: u64, i: u64, at: OffsetDateTime) -> Ulid {
    let ms = u64::try_from(at.unix_timestamp()).unwrap_or(0) * 1_000;
    let hi = mix(seed ^ namespace ^ i);
    let lo = mix(hi ^ 0x5EED);
    Ulid::from_parts(ms, (u128::from(hi) << 64) | u128::from(lo))
}

/// Which kind of seller index `i` is, in ONE place.
///
/// The claim phase derived this inline (`seller_index.is_multiple_of(8)`) and the listing phase
/// did not derive it at all, which is how a corpus ended up with human sellers holding
/// six-minute listings while their claims sat on the human board. One function, read by both,
/// is what makes a listing's block and its claim's market incapable of disagreeing.
///
/// One in eight is an agent and one in eight a team (spec 032 FR-013), so the Teams board is
/// measured at the corpus's own scale rather than only in a fixture. A team lists on the human
/// ladder (`SellerKind::Team.presets()`), and its claims land on the `team` board.
const fn seller_kind(index: u64) -> SellerKind {
    if index.is_multiple_of(8) {
        SellerKind::Agent
    } else if index % 8 == 4 {
        SellerKind::Team
    } else {
        SellerKind::Human
    }
}

/// Among how many of the corpus's sellers the people and the agents have filled in a card. The rest,
/// and every team, are as an unclaimed seller is: a listing, and nothing public about who holds it
/// (D38).
///
/// `/hire` lists sellers with both (spec 050), so without any the speed gate would open it empty,
/// and an empty page is fast. This many is more than one page of people and one of agents.
const CARDED_SELLERS: usize = 400;

/// The cards among the first [`CARDED_SELLERS`]: a name taken from the handle, and a line under it.
///
/// `ON CONFLICT DO NOTHING`, so a rerun never writes over a card somebody edited.
async fn write_corpus_cards(
    conn: &mut PgConnection,
    plan: MarketPlan,
    now: OffsetDateTime,
) -> Result<(), BoxError> {
    let carded = u64::try_from(plan.sellers.min(CARDED_SELLERS)).unwrap_or(0);
    let sellers: Vec<u64> = (0..carded)
        .filter(|i| !matches!(seller_kind(*i), SellerKind::Team))
        .collect();
    let handles: Vec<String> = sellers.iter().map(|i| handle(plan.rng_seed, *i)).collect();
    let names: Vec<String> = handles.iter().map(|handle| name_in(handle)).collect();
    let kinds: Vec<&str> = sellers.iter().map(|i| seller_kind(*i).as_str()).collect();
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, display_name, tagline, kind, version, updated_at)
         SELECT h, n, 'Time by the hour, from a brief to a finished piece of work', k, 1, $4
         FROM UNNEST($1::text[], $2::text[], $3::text[]) AS t(h, n, k)
         ON CONFLICT (handle) DO NOTHING",
    )
    .bind(&handles)
    .bind(&names)
    .bind(&kinds)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// `mara-okoye-1a` as `Mara Okoye`: a seeded handle without the number that makes it unique.
fn name_in(handle: &str) -> String {
    let words = handle.rsplit_once('-').map_or(handle, |(words, _)| words);
    words
        .split('-')
        .map(capitalise)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The rate a seller quotes, from which their preset and floor follow (D44/D50/D55) — the same
/// derivation the synthetic corpus uses, so the two corpora describe one coherent marketplace.
///
/// **The preset is drawn from the seller's OWN ladder**, not from every rung the $5 minimum
/// permits. Reading the rate alone would show the demo market's visitors `six minutes` against
/// human sellers on the Humans board — a rung the settings page correctly
/// refuses to offer a person (D89: `SixMinutes` is the agent/hardware-only finest rung). The API
/// is right to accept any positive block, and `listing_rules.rs` pins that deliberately; what
/// must not happen is a shipped corpus displaying a state the seller UI forbids.
fn seller_economics(seed: u64, i: u64, kind: SellerKind) -> (i64, SlotPreset) {
    let rate_minor = 2_000 + i64::try_from(mix(seed ^ 0xEC0 ^ i) % 50_000).unwrap_or(0);
    let hour = SlotPreset::Hour.duration();
    let ladder = kind.presets();
    let preset = Rate::new(Money::from_minor(rate_minor, Currency::Usd), hour)
        .ok()
        .and_then(|rate| MinimumSale::d55_usd().offerable(rate).ok())
        .map(|options| {
            // The intersection of "clears the $5 minimum at this rate" and "is on this
            // seller's ladder". Both bind: the minimum is a money rule and the ladder is a
            // product one, and dropping either would put a rung on a board that no seller
            // could have chosen. At the seeded $20–$520/h range this is never empty (a human
            // at $20/h still clears exactly $5.00 on a quarter hour), so the fallback below
            // stays defensive rather than load-bearing.
            options
                .into_iter()
                .filter(|preset| ladder.contains(preset))
                .collect::<Vec<_>>()
        })
        .filter(|options| !options.is_empty())
        .map_or(SlotPreset::Hour, |options| {
            options[usize::try_from(
                mix(seed ^ 0x9E ^ i) % u64::try_from(options.len()).unwrap_or(1),
            )
            .unwrap_or(0)]
        });
    (rate_minor, preset)
}

fn block_nanos_of(preset: SlotPreset) -> i64 {
    i64::try_from(preset.duration().nanos()).unwrap_or(3_600_000_000_000)
}

/// The floor per block at this rate, never below the $5 minimum (D55).
fn floor_of(rate_minor: i64, block_nanos: i64) -> i64 {
    let per_block = i128::from(rate_minor) * i128::from(block_nanos) / 3_600_000_000_000;
    i64::try_from(per_block).unwrap_or(500).max(500)
}

/// Builds the market corpus. See the module docs for the properties this guarantees.
///
/// # Errors
/// Any storage or money-arithmetic failure. A failed run is safe to rerun: everything is
/// idempotent by identity.
pub async fn seed_market(pool: &PgPool, plan: MarketPlan) -> Result<MarketReport, BoxError> {
    seed_market_with_clock(pool, plan, OffsetDateTime::now_utc).await
}

/// [`seed_market`] against a caller-supplied clock.
///
/// Exposed so a test can build a corpus whose auctions are already **due to close** by winding the
/// clock back, rather than by reaching into `p_auction.round` afterwards and moving a date the
/// product owns — a fixture that edits the schedule is a fixture that can hide the seeder getting
/// the schedule wrong.
///
/// # Errors
/// Any storage or money-arithmetic failure. A failed run is safe to rerun: everything is
/// idempotent by identity.
#[expect(
    clippy::too_many_lines,
    reason = "one corpus, one pass; the phases read top to bottom in the order they must run"
)]
#[expect(
    clippy::print_stdout,
    reason = "a CLI's output IS its interface; tracing would hide it from the operator"
)]
pub async fn seed_market_with_clock(
    pool: &PgPool,
    plan: MarketPlan,
    clock: impl Fn() -> OffsetDateTime,
) -> Result<MarketReport, BoxError> {
    let started = Instant::now();
    let fees = FeeSchedule::D115;
    let mut buyer_months = MonthVolumes::default();
    let mut seller_months = MonthVolumes::default();
    let scope = ever_now_plugin_host::MoneyScope::launch_defaults();
    let now = clock();
    let seed = plan.rng_seed;
    let mut report = MarketReport::default();

    let mut conn = pool.acquire().await?;
    ensure_base_accounts(&mut conn).await?;

    // ── Listings ─────────────────────────────────────────────────────────────
    for chunk_start in (0..plan.sellers).step_by(CHUNK) {
        let end = (chunk_start + CHUNK).min(plan.sellers);
        let mut sellers = Vec::with_capacity(end - chunk_start);
        let mut blocks = Vec::with_capacity(end - chunk_start);
        let mut floors = Vec::with_capacity(end - chunk_start);
        let mut escrows = Vec::with_capacity(end - chunk_start);
        let mut pauseds = Vec::with_capacity(end - chunk_start);
        let mut leads = Vec::with_capacity(end - chunk_start);
        let mut createds = Vec::with_capacity(end - chunk_start);
        for i in chunk_start..end {
            let i64x = u64::try_from(i).unwrap_or(0);
            let (rate, preset) = seller_economics(seed, i64x, seller_kind(i64x));
            let block = block_nanos_of(preset);
            let draw = mix(seed ^ 0x11F ^ i64x);
            sellers.push(handle(seed, i64x));
            blocks.push(block);
            floors.push(floor_of(rate, block));
            escrows.push(draw % 100 < 15);
            pauseds.push((draw >> 8) % 100 < 4);
            leads.push(block / i64::try_from(1 + (draw >> 16) % 4).unwrap_or(1));
            createds.push(
                now - Duration::days(
                    i64::try_from((draw >> 24) % plan.days.unsigned_abs()).unwrap_or(0),
                ),
            );
        }
        sqlx::query(
            "INSERT INTO p_auction.listing
                 (seller, block_nanos, floor_minor, currency, paused, lead_offset_nanos,
                  queue_until, created_at, updated_at, escrow)
             SELECT s, b, f, 'USD', p, l, now(), c, c, e
             FROM UNNEST($1::text[], $2::bigint[], $3::bigint[], $4::boolean[], $5::bigint[],
                         $6::timestamptz[], $7::boolean[]) AS t(s, b, f, p, l, c, e)
             ON CONFLICT (seller) DO NOTHING",
        )
        .bind(&sellers)
        .bind(&blocks)
        .bind(&floors)
        .bind(&pauseds)
        .bind(&leads)
        .bind(&createds)
        .bind(&escrows)
        .execute(&mut *conn)
        .await?;
    }

    write_corpus_cards(&mut conn, plan, now).await?;

    // ── Sold history: slots, rounds, bids — and the money ────────────────────
    let guest_pool = u64::try_from((plan.sellers / 3).max(1_000)).unwrap_or(1_000);
    let mut rng = Rng::new(seed);
    for chunk_start in (0..plan.sold_slots).step_by(2_000) {
        let end = (chunk_start + 2_000).min(plan.sold_slots);
        let mut tx = conn.begin().await?;
        let mut sale_rows = SaleRows::default();
        let mut entries: Vec<NewEntry> = Vec::new();
        let mut accounts: HashSet<(String, String)> = HashSet::new();

        for i in chunk_start..end {
            let idx = u64::try_from(i).unwrap_or(0);
            let seller_index = rng.skewed_below(u64::try_from(plan.sellers).unwrap_or(1));
            let seller = handle(seed, seller_index);
            let (rate, preset) = seller_economics(seed, seller_index, seller_kind(seller_index));
            let block = block_nanos_of(preset);
            let floor = floor_of(rate, block);
            let draw = mix(seed ^ 0x5A1E ^ idx);
            let escrow_listing = mix(seed ^ 0x11F ^ seller_index) % 100 < 15;

            // When: spread across history, mildly weighted toward recent days.
            let age_days = i64::try_from(rng.skewed_below(plan.days.unsigned_abs())).unwrap_or(0);
            let start = now - Duration::days(age_days)
                + Duration::hours(i64::try_from(8 + draw % 12).unwrap_or(8))
                - Duration::hours(24);
            let end_at = start + Duration::nanoseconds(block);
            let sold_at = start - Duration::hours(i64::try_from(1 + (draw >> 8) % 20).unwrap_or(1));

            // Price: at or above floor; auctions clear higher than buy-nows.
            let via_auction = draw % 100 < 60;
            let over = 100 + rng.skewed_below(if via_auction { 150 } else { 40 });
            let bid_minor = i64::try_from(u64::try_from(floor).unwrap_or(500) * over / 100)
                .unwrap_or(floor)
                .max(500);
            let bid = Money::from_minor(bid_minor, Currency::Usd);
            let buyer = guest(seed, mix(seed ^ 0x60E ^ idx) % guest_pool);
            let buyer_fee = buyer_months.take(&buyer, sold_at, fees.buyer, bid)?;
            let charged = bid.checked_add(buyer_fee)?;

            let slot_id = det_ulid(seed, 0x510, idx, sold_at).to_string();
            let capture_ref = format!("seed-{slot_id}");

            // Escrow state machine for past slots; non-escrow settles at sale.
            let (release_state, release_at, resolved, settled, refunded) = if escrow_listing {
                let r = (draw >> 16) % 100;
                let window = if block > 8 * 3_600_000_000_000 { 24 } else { 2 };
                let release_at = end_at + Duration::hours(window);
                if release_at > now {
                    ("pending", Some(release_at), None, false, false)
                } else if r < 82 {
                    ("released", Some(release_at), None, true, false)
                } else if r < 90 {
                    (
                        "refunded",
                        Some(release_at),
                        Some(release_at + Duration::hours(30)),
                        false,
                        true,
                    )
                } else if r < 94 {
                    ("disputed", Some(release_at), None, false, false)
                } else {
                    ("released", Some(release_at), None, true, false)
                }
            } else {
                ("none", None, None, true, false)
            };

            // The auction lane behind 60% of sales: a settled round and its bid trail.
            let round_id = if via_auction {
                let round_id = det_ulid(seed, 0xA0C, idx, sold_at).to_string();
                let n_bids = 1 + rng.below(5);
                let mut amount = floor;
                for b in 0..n_bids {
                    let last = b + 1 == n_bids;
                    sale_rows.push_bid(
                        det_ulid(seed, 0xB1D, idx * 8 + b, sold_at).to_string(),
                        round_id.clone(),
                        if last {
                            buyer.clone()
                        } else {
                            guest(seed, mix(seed ^ b ^ idx) % guest_pool)
                        },
                        if last { bid_minor } else { amount },
                        if last { "won" } else { "outbid" },
                        sold_at - Duration::minutes(i64::try_from((n_bids - b) * 7).unwrap_or(7)),
                    );
                    amount = (amount * 105 / 100).max(amount + 100);
                }
                sale_rows.push_round(
                    round_id.clone(),
                    seller.clone(),
                    block,
                    floor,
                    sold_at - Duration::hours(4),
                    sold_at,
                    sold_at + Duration::hours(1),
                    sold_at,
                    buyer.clone(),
                    bid_minor,
                    charged.minor(),
                    format!("{capture_ref}:hold"),
                    sold_at,
                );
                Some(round_id)
            } else {
                None
            };

            sale_rows.push_slot(SlotRow {
                id: slot_id.clone(),
                seller: seller.clone(),
                round_id,
                buyer: buyer.clone(),
                amount_minor: bid_minor,
                start_at: start,
                end_at,
                status: if start > now { "scheduled" } else { "done" },
                created_at: sold_at,
                release_state,
                release_at,
                resolved_at: resolved,
                capture_ref: format!("{capture_ref}:capture"),
                charged_minor: charged.minor(),
            });

            // The money, exactly as the host books it.
            let payable = format!("payable:{buyer}");
            accounts.insert((payable.clone(), "liability".into()));
            let mut capture_postings = vec![
                Posting::debit("rail:funds", charged),
                Posting::credit(&payable, charged)?,
            ];
            if via_auction {
                let pending = format!("holds:pending:{buyer}");
                accounts.insert((pending.clone(), "asset".into()));
                capture_postings.push(Posting::debit("holds:counterparty", charged));
                capture_postings.push(Posting::credit(&pending, charged)?);
            }
            entries.push(
                NewEntry::new(
                    "money.captured",
                    scope.platform_entity.clone(),
                    capture_postings,
                )
                .via_rail(scope.rail.clone())
                .with_reference(format!("{capture_ref}:capture")),
            );
            if settled {
                let seller_fee = seller_months.take(&seller, sold_at, fees.seller, bid)?;
                let seller_net = bid.checked_sub(seller_fee)?;
                let seller_account = format!("seller:{seller}");
                accounts.insert((seller_account.clone(), "liability".into()));
                entries.push(
                    NewEntry::new(
                        "money.settled",
                        scope.platform_entity.clone(),
                        vec![
                            Posting::debit(&payable, charged),
                            Posting::credit(&seller_account, seller_net)?,
                            Posting::credit("fees:ever_now:buyer", buyer_fee)?,
                            Posting::credit("fees:ever_now:seller", seller_fee)?,
                        ],
                    )
                    .with_reference(format!("{capture_ref}:capture:{capture_ref}:settle")),
                );
            }
            if refunded {
                entries.push(
                    NewEntry::new(
                        "money.refund_committed",
                        scope.platform_entity.clone(),
                        vec![
                            Posting::debit(&payable, charged),
                            Posting::credit("refunds:pending", charged)?,
                        ],
                    )
                    .via_rail(scope.rail.clone())
                    .with_reference(format!("{capture_ref}:refund")),
                );
                entries.push(
                    NewEntry::new(
                        "money.refund_settled",
                        scope.platform_entity.clone(),
                        vec![
                            Posting::debit("refunds:pending", charged),
                            Posting::credit("refunds:issued", charged)?,
                        ],
                    )
                    .via_rail(scope.rail.clone())
                    .with_reference(format!("{capture_ref}:refund:settled")),
                );
            }
        }

        ensure_accounts_bulk(&mut tx, &accounts).await?;
        sale_rows.insert(&mut tx).await?;
        let batch = post_batch(&mut tx, &entries).await?;
        report.posted += batch.posted;
        report.skipped += batch.skipped;
        tx.commit().await?;
    }

    // ── Auctions open right now, with live leader money and scheduled closes ─
    //
    // Seeded from the sellers who ALREADY have a round open, exactly as the demo lane below does
    // and for its reason: `round_one_open_per_seller` allows one open round per seller, and a
    // handle this run mints can be one an earlier run on the same database left an open round for
    // (the round its close opened next). Without the read the whole phase died on the unique
    // index, and the integration suite met it once the seed tests' corpora began to pile up.
    let mut open_seen: HashSet<String> =
        sqlx::query_scalar::<_, String>("SELECT seller FROM p_auction.round WHERE status = 'open'")
            .fetch_all(&mut *conn)
            .await?
            .into_iter()
            .collect();
    for chunk_start in (0..plan.open_auctions).step_by(1_000) {
        let end = (chunk_start + 1_000).min(plan.open_auctions);
        let mut tx = conn.begin().await?;
        let mut entries = Vec::new();
        let mut accounts: HashSet<(String, String)> = HashSet::new();
        let mut rounds = SaleRows::default();
        let mut leaders: Vec<OpenLeader> = Vec::new();
        let mut job_sellers = Vec::new();
        let mut job_ats = Vec::new();
        let mut job_rounds: Vec<String> = Vec::new();
        for i in chunk_start..end {
            let idx = u64::try_from(i).unwrap_or(0);
            // A stride through the seller range rather than a skewed draw: one open round per
            // seller is a hard constraint, and a skewed draw would collide constantly.
            let seller_index =
                mix(seed ^ 0x09E4 ^ idx) % u64::try_from(plan.sellers.max(1)).unwrap_or(1);
            let seller = handle(seed, seller_index);
            if !open_seen.insert(seller.clone()) {
                continue;
            }
            let (rate, preset) = seller_economics(seed, seller_index, seller_kind(seller_index));
            let block = block_nanos_of(preset);
            let floor = floor_of(rate, block);
            let bid_minor = (floor * (105 + i64::try_from(idx % 40).unwrap_or(0)) / 100).max(500);
            let bid = Money::from_minor(bid_minor, Currency::Usd);
            let charged = bid.checked_add(fees.buyer.starter_fee(bid)?)?;
            let buyer = guest(seed, mix(seed ^ 0xF00D ^ idx) % guest_pool);
            let close = now
                + Duration::minutes(
                    i64::try_from(5 + mix(seed ^ 0xC105E ^ idx) % (24 * 60)).unwrap_or(30),
                );
            let round_id = det_ulid(seed, 0x0AA, idx, now).to_string();

            let leader = leader_for_round(block, &round_id, &buyer, charged);

            rounds.push_round(
                round_id.clone(),
                seller.clone(),
                block,
                floor,
                now,
                close,
                close + Duration::minutes(15), // placeholder closed_at unused for open
                now,
                buyer.clone(),
                bid_minor,
                charged.minor(),
                leader.money_ref.clone(),
                now,
            );
            rounds.open_last_round();
            rounds.push_bid(
                det_ulid(seed, 0x0BB, idx, now).to_string(),
                round_id.clone(),
                buyer.clone(),
                bid_minor,
                "leading",
                now,
            );
            // Mirrors `plugin-host::apply`: `map_hold` books a contra-pair that nets to zero
            // (the money is blocked, not received), `map_capture` with no hold books money that
            // has arrived and is owed onward.
            let postings = if matches!(leader.command, MoneyCommand::Hold { .. }) {
                let pending = format!("holds:pending:{buyer}");
                accounts.insert((pending.clone(), "asset".into()));
                vec![
                    Posting::debit(&pending, charged),
                    Posting::credit("holds:counterparty", charged)?,
                ]
            } else {
                let payable = format!("payable:{buyer}");
                accounts.insert((payable.clone(), "liability".into()));
                vec![
                    Posting::debit("rail:funds", charged),
                    Posting::credit(&payable, charged)?,
                ]
            };
            entries.push(
                NewEntry::new(leader.entry_kind, scope.platform_entity.clone(), postings)
                    .via_rail(scope.rail.clone())
                    .with_reference(leader.money_ref.clone()),
            );
            leaders.push(leader);
            job_sellers.push(seller);
            job_ats.push(close);
            job_rounds.push(round_id);
        }
        ensure_accounts_bulk(&mut tx, &accounts).await?;
        rounds.insert(&mut tx).await?;
        let batch = post_batch(&mut tx, &entries).await?;
        report.posted += batch.posted;
        report.skipped += batch.skipped;
        if plan.record_rail_calls {
            report.seeded_rail_calls += record_seeded_leaders(&mut tx, &scope, &leaders).await?;
        }
        // The close jobs, so the worker actually finishes these auctions through the day. The
        // dedup key is the deterministic round: a rerun that found its round already present
        // skipped it above and enqueues no second job. Each names its round, as the product's do
        // (spec 033): a close job that names only the seller is completed, not
        // put back, when it runs before that round is due.
        if !job_sellers.is_empty() {
            sqlx::query(
                "INSERT INTO ever_now_job (kind, payload, run_at)
                 SELECT 'auction.close', jsonb_build_object('seller', s, 'auction', a), r
                 FROM UNNEST($1::text[], $2::timestamptz[], $3::text[]) AS t(s, r, a)",
            )
            .bind(&job_sellers)
            .bind(&job_ats)
            .bind(&job_rounds)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }

    // ── Rank claims — and their money ────────────────────────────────────────
    // A full market seed takes minutes. Re-read UTC at this phase boundary instead of reusing the
    // start-of-seed instant: boards roll at midnight UTC and must not start empty when the earlier
    // listing/slot/ledger phases cross that boundary.
    //
    // 🛑 The INSTANT is kept, not only the date. Everything stamped below is bounded by this clock,
    // and bounding it by the start-of-seed instant instead is what put every claim of a
    // midnight-crossing seed onto the previous day's timestamps while its `day` said otherwise.
    let rank_phase_at = clock();
    let rank_day = rank_phase_at.date();
    for chunk_start in (0..plan.claims).step_by(2_000) {
        let end = (chunk_start + 2_000).min(plan.claims);
        let mut tx = conn.begin().await?;
        let mut entries = Vec::new();
        let mut accounts: HashSet<(String, String)> = HashSet::new();
        let mut c_sellers = Vec::new();
        let mut c_tags = Vec::new();
        let mut c_locales = Vec::new();
        let mut c_markets = Vec::new();
        let mut c_days = Vec::new();
        let mut c_amounts = Vec::new();
        // The claim's clock, stamped rather than defaulted.
        //
        // `p_ranks.claim.updated_at` defaults to `now()`, so a defaulted seeded claim would be
        // stamped at the instant of the seed no matter which DAY it belonged to. A corpus asked
        // for ninety days of history would have ninety days of `day` values and one single
        // moment of `updated_at` — and `updated_at` is the column the product reads for "when
        // was this claimed" and derives tenure from. The corpus would be internally inconsistent
        // about its own history, and every surface that reads the clock rather than the date
        // would say so.
        let mut c_updated: Vec<OffsetDateTime> = Vec::new();
        for i in chunk_start..end {
            let idx = u64::try_from(i).unwrap_or(0);
            let seller_index = rng.skewed_below(u64::try_from(plan.sellers).unwrap_or(1));
            let seller = handle(seed, seller_index);
            let tag = tag_slug(rng.skewed_below(u64::try_from(plan.tags).unwrap_or(1)));
            let draw = mix(seed ^ 0xC1A1 ^ idx);
            let locale = if draw % 100 < 88 {
                String::new()
            } else {
                LOCALES[usize::try_from((draw >> 8) % u64::try_from(LOCALES.len()).unwrap_or(1))
                    .unwrap_or(0)]
                .to_owned()
            };
            let market = seller_kind(seller_index).as_str();
            let day = rank_day
                - Duration::days(
                    i64::try_from(rng.skewed_below(plan.days.unsigned_abs())).unwrap_or(0),
                );
            // $5 entry minimum on the first claim of a day (D55); everything seeded clears it.
            let amount_minor = 500 + i64::try_from(rng.skewed_below(24_500)).unwrap_or(0);
            let amount = Money::from_minor(amount_minor, Currency::Usd);
            // D115: a rank claim carries no fee, and the whole amount is Ever Now's revenue.
            let charged = amount;

            c_sellers.push(seller.clone());
            c_tags.push(tag);
            c_locales.push(locale);
            c_markets.push(market.to_owned());
            c_days.push(day);
            c_amounts.push(amount_minor);
            // Somewhere inside the day the claim belongs to, deterministically: the same seed
            // produces the same instant, so a rerun is still idempotent and a measurement is
            // still repeatable. Never later than the RANK-PHASE clock — a claim stamped in the
            // future would put `ranked_since` ahead of a reader's clock and read as a date nobody
            // can explain.
            //
            // The spread WITHIN the day is not decoration. The board's tie-break is "equal money,
            // earlier claim wins" (`o.amount_minor = c.amount_minor AND o.updated_at < c.updated_at`),
            // and a corpus whose claims all share one timestamp resolves every tie by whatever
            // order the bulk insert happened to take. That is the one property the tie-break
            // exists to remove.
            //
            // 🛑 So today is DRAWN ACROSS the part of the day that has happened, not clamped into
            // it — the same repair, for the same reason, that the demo seed further down this file
            // already carries. Clamping failed twice here, and the second failure is why this is
            // not cosmetic:
            //   * an afternoon seed put most of today's claims on a single instant, resolving every
            //     tie by insert order — exactly the defect the paragraph above exists to prevent;
            //   * a seed that CROSSED MIDNIGHT bounded the new day's claims by the start-of-seed
            //     instant, which is on the previous day. `day` said one day, `updated_at` said the
            //     day before it, and `p_ranks.tenure.ranked_since` — MIN(updated_at), below —
            //     inherited the wrong date. That is the corpus half of the CI failure where a
            //     midnight-crossing run then reported "no tags have claims today".
            // `rank_claims_recapture_utc_day_after_the_long_market_phases` now fails on either.
            let span = if day == rank_day {
                u64::try_from((rank_phase_at - day.midnight().assume_utc()).whole_seconds())
                    .unwrap_or(1)
                    .max(1)
            } else {
                86_400
            };
            let stamped = day.midnight().assume_utc()
                + Duration::seconds(i64::from(u32::try_from(draw % span).unwrap_or(0)));
            c_updated.push(if stamped > rank_phase_at {
                rank_phase_at
            } else {
                stamped
            });

            let claim_ref = format!("seed-claim-{}", det_ulid(seed, 0xC1A, idx, now));
            let payable = format!("payable:{seller}");
            accounts.insert((payable.clone(), "liability".into()));
            entries.push(
                NewEntry::new(
                    "money.captured",
                    scope.platform_entity.clone(),
                    vec![
                        Posting::debit("rail:funds", charged),
                        Posting::credit(&payable, charged)?,
                    ],
                )
                .via_rail(scope.rail.clone())
                .with_reference(format!("{claim_ref}:capture")),
            );
            entries.push(
                NewEntry::new(
                    "money.settled_platform",
                    scope.platform_entity.clone(),
                    vec![
                        Posting::debit(&payable, charged),
                        Posting::credit("revenue:ever_now:ranks", charged)?,
                    ],
                )
                .with_reference(format!("{claim_ref}:capture:{claim_ref}:settle")),
            );
        }
        ensure_accounts_bulk(&mut tx, &accounts).await?;
        sqlx::query(
            "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency,
                                        updated_at)
             SELECT s, t, l, m, d, a, 'USD', u
             FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::date[], $6::bigint[],
                         $7::timestamptz[])
                  AS t(s, t, l, m, d, a, u)
             ON CONFLICT (seller, tag, locale, market, day) DO NOTHING",
        )
        .bind(&c_sellers)
        .bind(&c_tags)
        .bind(&c_locales)
        .bind(&c_markets)
        .bind(&c_days)
        .bind(&c_amounts)
        .bind(&c_updated)
        .execute(&mut *tx)
        .await?;
        // Tenure, in the claim's own transaction — because that is where the live writer puts it.
        //
        // `place_claim` writes `p_ranks.tenure` beside every claim row, and the whole point of
        // that table is that a board row and a profile can say WHEN a seller was first ranked.
        // This seeder wrote the claims and not the tenure, so in the only corpus anybody actually
        // browses — the local stack, the e2e suite, `just measure` — every board row carried
        // `ranked_since: null` and every profile rendered no "Ranked on" block at all. The
        // feature was invisible in the fixture that exists to show it, which is indistinguishable
        // from it not being built.
        //
        // The formula is the live one, not a similar one: first appearance is the EARLIEST claim
        // clock on this board and the latest claim is the newest, LEAST/GREATEST against whatever
        // a previous run already recorded. Deriving it from `p_ranks.claim` rather than from this
        // chunk's arrays is what makes a rerun that completes a partial corpus land on the same
        // answer as a single run that wrote it all at once — a claim inserted by an EARLIER chunk
        // is already in the table and must still count towards the first appearance.
        sqlx::query(
            "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
             SELECT c.seller, c.tag, c.locale, c.market, MIN(c.updated_at), MAX(c.updated_at)
             FROM p_ranks.claim c
             JOIN (SELECT DISTINCT s, t, l, m
                   FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[]) AS k(s, t, l, m)) k
               ON c.seller = k.s AND c.tag = k.t AND c.locale = k.l AND c.market = k.m
             GROUP BY c.seller, c.tag, c.locale, c.market
             ON CONFLICT (seller, tag, locale, market)
             DO UPDATE SET ranked_since    = LEAST(p_ranks.tenure.ranked_since,
                                                   EXCLUDED.ranked_since),
                           last_claimed_at = GREATEST(p_ranks.tenure.last_claimed_at,
                                                      EXCLUDED.last_claimed_at)",
        )
        .bind(&c_sellers)
        .bind(&c_tags)
        .bind(&c_locales)
        .bind(&c_markets)
        .execute(&mut *tx)
        .await?;
        let batch = post_batch(&mut tx, &entries).await?;
        report.posted += batch.posted;
        report.skipped += batch.skipped;
        tx.commit().await?;
    }

    // A bulk-loaded table has no histogram; every query plan before ANALYZE describes a database
    // that does not exist.
    sqlx::query(
        "ANALYZE p_auction.listing, p_auction.round, p_auction.bid, p_auction.slot,
                 p_ranks.claim, p_ranks.tenure, p_profiles.profile,
                 ledger_entry, ledger_posting, ledger_account, ledger_idempotency",
    )
    .execute(&mut *conn)
    .await?;

    let totals = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM p_auction.listing)::bigint AS listings,
                (SELECT COUNT(*) FROM p_auction.round)::bigint   AS rounds,
                (SELECT COUNT(*) FROM p_auction.bid)::bigint     AS bids,
                (SELECT COUNT(*) FROM p_auction.slot)::bigint    AS slots,
                (SELECT COUNT(*) FROM p_ranks.claim)::bigint     AS claims,
                (SELECT COUNT(*) FROM p_ranks.tenure)::bigint    AS tenures,
                (SELECT COUNT(*) FROM ledger_entry)::bigint      AS entries",
    )
    .fetch_one(&mut *conn)
    .await?;
    report.listings = totals.try_get("listings")?;
    report.rounds = totals.try_get("rounds")?;
    report.bids = totals.try_get("bids")?;
    report.slots = totals.try_get("slots")?;
    report.claims = totals.try_get("claims")?;
    report.tenures = totals.try_get("tenures")?;
    report.ledger_entries = totals.try_get("entries")?;

    println!("market corpus seeded in {:?}", started.elapsed());
    Ok(report)
}

/// The leader a round of this block length must be booked with.
///
/// The lane is **asked of the engine**, never re-derived from the eight-hour boundary here: a
/// seeded leader booked in the other lane's shape is a round the live close cannot finish (see
/// the module docs).
///
/// # Why this one line is a function
///
/// It is the whole lane half of the rule, and as an expression inline in the open-auction loop it
/// would have no test that could go red on its own. [`OpenLeader::for_lane`] is a pure mapping and
/// is pinned directly; this pins the other half — that the seeder hands it the round's own block
/// rather than a constant. A property over a randomly-drawn corpus cannot: the corpus draws its
/// presets from the PRNG, and a run that happens to draw no week- or month-block round satisfies
/// that property vacuously.
/// Named here, it takes a deterministic unit test that fails whenever the call site stops
/// consulting the block — no database, no draw, every run.
fn leader_for_round(block_nanos: i64, round_id: &str, buyer: &str, charged: Money) -> OpenLeader {
    OpenLeader::for_lane(
        Lane::for_duration(Duration::nanoseconds(block_nanos)),
        round_id,
        buyer,
        charged,
    )
}

/// The standing leader of one seeded open auction, in the shape its **lane** requires.
///
/// `Lane::Hold` holds the charge and captures it at close; `Lane::Capture` takes the money at once
/// and refunds losers. The live engine reads `round.leader_money_ref` as whichever of the two its
/// lane implies, so a seeded round must book the movement its own lane names or the close is asked
/// to consume a movement that was never posted.
struct OpenLeader {
    /// What `round.leader_money_ref` carries, and the ledger reference of the entry below.
    money_ref: String,
    /// `money.hold` or `money.captured` — the half of the movement key only the kind separates.
    entry_kind: &'static str,
    /// The command the live flow would have proposed, stored verbatim on the seeded rail call.
    command: MoneyCommand,
}

impl OpenLeader {
    fn for_lane(lane: Lane, round_id: &str, buyer: &str, charged: Money) -> Self {
        match lane {
            Lane::Hold => {
                let money_ref = format!("seed-{round_id}:hold");
                Self {
                    command: MoneyCommand::Hold {
                        payer: buyer.to_owned(),
                        amount: charged,
                        idempotency_key: money_ref.clone(),
                        rail_hold: None,
                    },
                    entry_kind: "money.hold",
                    money_ref,
                }
            }
            Lane::Capture => {
                let money_ref = format!("seed-{round_id}:capture");
                Self {
                    command: MoneyCommand::Capture {
                        hold_id: None,
                        payer: buyer.to_owned(),
                        amount: charged,
                        idempotency_key: money_ref.clone(),
                        rail_ref: None,
                    },
                    entry_kind: "money.captured",
                    money_ref,
                }
            }
        }
    }

    /// The key the dispatcher will look this movement up by when a dependent one needs it.
    ///
    /// Composed with the plugin id the way `plugin-host::apply` qualifies every money reference —
    /// the movement key is `{kind}|{plugin}:{reference}` even though the seeded ledger entry's own
    /// `reference` column is unqualified. That asymmetry is deliberate: qualifying the ledger
    /// reference would change the identity every already-seeded corpus deduplicates on, and a
    /// rerun would then post a second copy of every hold.
    fn movement_key(&self) -> String {
        rail_calls::movement_key(
            self.entry_kind,
            &format!("{}:{}", MANIFEST.id.as_str(), self.money_ref),
        )
    }
}

/// Records each seeded leader's money as a movement that exists **only in this corpus**.
///
/// The ledger entry ids and ULIDs are read back rather than returned by `post_batch`, and that is
/// the behaviour a rerun needs: a reference already claimed is skipped, and this query then finds
/// the ORIGINAL entry — so a second seed run records the same synthetic movement against the same
/// entry instead of inventing a new one or recording none.
async fn record_seeded_leaders(
    tx: &mut PgConnection,
    scope: &ever_now_plugin_host::MoneyScope,
    leaders: &[OpenLeader],
) -> Result<u64, BoxError> {
    if leaders.is_empty() {
        return Ok(0);
    }
    let kinds: Vec<&str> = leaders.iter().map(|leader| leader.entry_kind).collect();
    let refs: Vec<&str> = leaders
        .iter()
        .map(|leader| leader.money_ref.as_str())
        .collect();
    let rows = sqlx::query(
        "SELECT kind, reference, id, ulid
           FROM ledger_entry
          WHERE (kind, reference) IN
                (SELECT k, r FROM UNNEST($1::text[], $2::text[]) AS t(k, r))",
    )
    .bind(&kinds)
    .bind(&refs)
    .fetch_all(&mut *tx)
    .await?;

    let mut posted: std::collections::HashMap<(String, String), (i64, String)> =
        std::collections::HashMap::new();
    for row in &rows {
        posted.insert(
            (row.try_get("kind")?, row.try_get("reference")?),
            (row.try_get("id")?, row.try_get("ulid")?),
        );
    }

    let mut keys = Vec::with_capacity(leaders.len());
    let mut commands = Vec::with_capacity(leaders.len());
    let mut found = Vec::with_capacity(leaders.len());
    for leader in leaders {
        // A leader whose entry is absent is not skipped quietly: `post_batch` either posted it or
        // recognised it as already present, so absence means the two halves have drifted and the
        // corpus would go back to parking on close.
        let Some((id, ulid)) =
            posted.get(&(leader.entry_kind.to_owned(), leader.money_ref.clone()))
        else {
            return Err(format!(
                "seeded leader `{}` has no `{}` ledger entry after posting; refusing to leave a \
                 seeded round whose close would dispatch a movement no rail can complete",
                leader.money_ref, leader.entry_kind
            )
            .into());
        };
        keys.push(leader.movement_key());
        commands.push(serde_json::to_value(&leader.command)?);
        found.push((*id, ulid.clone()));
    }

    let calls: Vec<SeededCall<'_>> = leaders
        .iter()
        .enumerate()
        .map(|(index, leader)| SeededCall {
            movement_key: &keys[index],
            entry_id: found[index].0,
            entry_ulid: &found[index].1,
            op: leader.command.rail_op().as_str(),
            rail: scope.rail.as_str(),
            plugin: MANIFEST.id.as_str(),
            command: &commands[index],
        })
        .collect();
    Ok(rail_calls::record_seeded(tx, &calls).await?)
}

async fn ensure_base_accounts(conn: &mut PgConnection) -> Result<(), BoxError> {
    for (key, kind) in [
        ("rail:funds", "asset"),
        ("holds:counterparty", "liability"),
        ("fees:ever_now:buyer", "revenue"),
        ("fees:ever_now:seller", "revenue"),
        ("refunds:pending", "liability"),
        ("refunds:issued", "liability"),
        ("seller:platform:ranks", "liability"),
        ("revenue:ever_now:ranks", "revenue"),
    ] {
        ever_now_ledger::ensure_account(conn, key, kind, "USD").await?;
    }
    Ok(())
}

async fn ensure_accounts_bulk(
    tx: &mut PgConnection,
    accounts: &HashSet<(String, String)>,
) -> Result<(), BoxError> {
    if accounts.is_empty() {
        return Ok(());
    }
    let keys: Vec<String> = accounts.iter().map(|(key, _)| key.clone()).collect();
    let kinds: Vec<String> = accounts.iter().map(|(_, kind)| kind.clone()).collect();
    sqlx::query(
        "INSERT INTO ledger_account (key, kind, currency)
         SELECT k, ki, 'USD' FROM UNNEST($1::text[], $2::text[]) AS t(k, ki)
         ON CONFLICT (key) DO NOTHING",
    )
    .bind(&keys)
    .bind(&kinds)
    .execute(tx)
    .await?;
    Ok(())
}

/// Column-oriented buffers for one chunk's domain rows.
#[derive(Default)]
struct SaleRows {
    r_ids: Vec<String>,
    r_sellers: Vec<String>,
    r_blocks: Vec<i64>,
    r_floors: Vec<i64>,
    r_status: Vec<String>,
    r_opened: Vec<OffsetDateTime>,
    r_sched: Vec<OffsetDateTime>,
    r_caps: Vec<OffsetDateTime>,
    r_closed: Vec<Option<OffsetDateTime>>,
    r_leader: Vec<String>,
    r_amounts: Vec<i64>,
    r_charged: Vec<i64>,
    r_refs: Vec<String>,
    r_placed: Vec<OffsetDateTime>,
    b_ids: Vec<String>,
    b_rounds: Vec<String>,
    b_bidders: Vec<String>,
    b_amounts: Vec<i64>,
    b_outcomes: Vec<String>,
    b_placed: Vec<OffsetDateTime>,
    slots: Vec<SlotRow>,
}

/// One seeded sale.
///
/// # `settled_at` is derived by the INSERT rather than carried as a field
///
/// The seeder must not hold its own opinion about when money settles — that opinion belongs to
/// `store::record_sale` and `store::set_release_state`, and a second copy of it here would drift
/// from them silently, which is the failure mode a demo corpus is worst at revealing. So the
/// insert computes the stamp with a `CASE` over the gate this row already carries: an immediate
/// sale (`none`) settled at close, a `released` escrow settled at its release, and `pending`,
/// `disputed` or `refunded` money is not the seller's and gets no stamp at all.
struct SlotRow {
    id: String,
    seller: String,
    round_id: Option<String>,
    buyer: String,
    amount_minor: i64,
    start_at: OffsetDateTime,
    end_at: OffsetDateTime,
    status: &'static str,
    created_at: OffsetDateTime,
    release_state: &'static str,
    release_at: Option<OffsetDateTime>,
    resolved_at: Option<OffsetDateTime>,
    capture_ref: String,
    charged_minor: i64,
}

impl SaleRows {
    #[expect(
        clippy::too_many_arguments,
        reason = "column-oriented buffer, called twice"
    )]
    fn push_round(
        &mut self,
        id: String,
        seller: String,
        block: i64,
        floor: i64,
        opened: OffsetDateTime,
        sched: OffsetDateTime,
        cap: OffsetDateTime,
        closed: OffsetDateTime,
        leader: String,
        amount: i64,
        charged: i64,
        money_ref: String,
        placed: OffsetDateTime,
    ) {
        self.r_ids.push(id);
        self.r_sellers.push(seller);
        self.r_blocks.push(block);
        self.r_floors.push(floor);
        self.r_status.push("settled".into());
        self.r_opened.push(opened);
        self.r_sched.push(sched);
        self.r_caps.push(cap);
        self.r_closed.push(Some(closed));
        self.r_leader.push(leader);
        self.r_amounts.push(amount);
        self.r_charged.push(charged);
        self.r_refs.push(money_ref);
        self.r_placed.push(placed);
    }

    /// Reclassifies the round just pushed as open and un-closed (the open-auction lane).
    fn open_last_round(&mut self) {
        if let (Some(status), Some(closed)) = (self.r_status.last_mut(), self.r_closed.last_mut()) {
            "open".clone_into(status);
            *closed = None;
        }
    }

    fn push_bid(
        &mut self,
        id: String,
        round: String,
        bidder: String,
        amount: i64,
        outcome: &str,
        placed: OffsetDateTime,
    ) {
        self.b_ids.push(id);
        self.b_rounds.push(round);
        self.b_bidders.push(bidder);
        self.b_amounts.push(amount);
        self.b_outcomes.push(outcome.to_owned());
        self.b_placed.push(placed);
    }

    fn push_slot(&mut self, slot: SlotRow) {
        self.slots.push(slot);
    }

    async fn insert(&self, tx: &mut PgConnection) -> Result<(), BoxError> {
        if !self.r_ids.is_empty() {
            sqlx::query(
                "INSERT INTO p_auction.round
                     (id, seller, block_nanos, floor_minor, currency, status, opened_at,
                      scheduled_close, hard_cap, closed_at, leader_bidder, leader_amount_minor,
                      leader_charged_minor, leader_money_ref, leader_placed_at)
                 SELECT i, s, b, f, 'USD', st, o, sc, hc, cl, lb, la, lc, lr, lp
                 FROM UNNEST($1::text[], $2::text[], $3::bigint[], $4::bigint[], $5::text[],
                             $6::timestamptz[], $7::timestamptz[], $8::timestamptz[],
                             $9::timestamptz[], $10::text[], $11::bigint[], $12::bigint[],
                             $13::text[], $14::timestamptz[])
                      AS t(i, s, b, f, st, o, sc, hc, cl, lb, la, lc, lr, lp)
                 ON CONFLICT (id) DO NOTHING",
            )
            .bind(&self.r_ids)
            .bind(&self.r_sellers)
            .bind(&self.r_blocks)
            .bind(&self.r_floors)
            .bind(&self.r_status)
            .bind(&self.r_opened)
            .bind(&self.r_sched)
            .bind(&self.r_caps)
            .bind(&self.r_closed)
            .bind(&self.r_leader)
            .bind(&self.r_amounts)
            .bind(&self.r_charged)
            .bind(&self.r_refs)
            .bind(&self.r_placed)
            .execute(&mut *tx)
            .await?;
        }
        if !self.b_ids.is_empty() {
            sqlx::query(
                "INSERT INTO p_auction.bid (id, round_id, bidder, amount_minor, currency, outcome, placed_at)
                 SELECT i, r, bd, a, 'USD', o, p
                 FROM UNNEST($1::text[], $2::text[], $3::text[], $4::bigint[], $5::text[],
                             $6::timestamptz[]) AS t(i, r, bd, a, o, p)
                 ON CONFLICT (id) DO NOTHING",
            )
            .bind(&self.b_ids)
            .bind(&self.b_rounds)
            .bind(&self.b_bidders)
            .bind(&self.b_amounts)
            .bind(&self.b_outcomes)
            .bind(&self.b_placed)
            .execute(&mut *tx)
            .await?;
        }
        if !self.slots.is_empty() {
            let ids: Vec<&str> = self.slots.iter().map(|s| s.id.as_str()).collect();
            let sellers: Vec<&str> = self.slots.iter().map(|s| s.seller.as_str()).collect();
            let rounds: Vec<Option<&str>> =
                self.slots.iter().map(|s| s.round_id.as_deref()).collect();
            let buyers: Vec<&str> = self.slots.iter().map(|s| s.buyer.as_str()).collect();
            let amounts: Vec<i64> = self.slots.iter().map(|s| s.amount_minor).collect();
            let starts: Vec<OffsetDateTime> = self.slots.iter().map(|s| s.start_at).collect();
            let ends: Vec<OffsetDateTime> = self.slots.iter().map(|s| s.end_at).collect();
            let statuses: Vec<&str> = self.slots.iter().map(|s| s.status).collect();
            let createds: Vec<OffsetDateTime> = self.slots.iter().map(|s| s.created_at).collect();
            let states: Vec<&str> = self.slots.iter().map(|s| s.release_state).collect();
            let releases: Vec<Option<OffsetDateTime>> =
                self.slots.iter().map(|s| s.release_at).collect();
            let resolveds: Vec<Option<OffsetDateTime>> =
                self.slots.iter().map(|s| s.resolved_at).collect();
            let refs: Vec<&str> = self.slots.iter().map(|s| s.capture_ref.as_str()).collect();
            let chargeds: Vec<i64> = self.slots.iter().map(|s| s.charged_minor).collect();
            sqlx::query(
                // `settled_at` is DERIVED by this statement, not carried — see `SlotRow`.
                "INSERT INTO p_auction.slot
                     (id, seller, round_id, buyer, amount_minor, currency, start_at, end_at,
                      status, created_at, release_state, release_at, capture_ref, charged_minor,
                      resolved_at, settled_at)
                 SELECT i, se, r, bu, a, 'USD', st, en, s2, c, rs, ra, cr, ch, re,
                        CASE rs WHEN 'none' THEN c WHEN 'released' THEN COALESCE(re, ra, c) END
                 FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::bigint[],
                             $6::timestamptz[], $7::timestamptz[], $8::text[], $9::timestamptz[],
                             $10::text[], $11::timestamptz[], $12::text[], $13::bigint[],
                             $14::timestamptz[])
                      AS t(i, se, r, bu, a, st, en, s2, c, rs, ra, cr, ch, re)
                 ON CONFLICT (id) DO NOTHING",
            )
            .bind(&ids)
            .bind(&sellers)
            .bind(&rounds)
            .bind(&buyers)
            .bind(&amounts)
            .bind(&starts)
            .bind(&ends)
            .bind(&statuses)
            .bind(&createds)
            .bind(&states)
            .bind(&releases)
            .bind(&refs)
            .bind(&chargeds)
            .bind(&resolveds)
            .execute(&mut *tx)
            .await?;
        }
        Ok(())
    }
}

// ═════════════════════════════════════════════════════════════════════════════
//  The DEMO market — the same corpus, at the size of a thing you can look at
// ═════════════════════════════════════════════════════════════════════════════
//
// Everything above builds the corpus a MEASUREMENT runs against: 100k sellers, 250k claims, a
// power-law tail, and handles nobody is meant to read. It answers "does the board query stay
// within budget at scale".
//
// This section answers a different question, and it is the one every live check is
// stuck on without it: **is there anything to look at?** Without it a live check fails the
// "observed live through the gate" criterion — `/v1/tags` returns `{"tags":[],"total":0}`, the
// home board says "0 claims today", and `/stats` reports one seller and $0.00 paid all-time. Not
// one of those rows needs code. They need a market.
//
// So the demo lane reuses every row-writer, every money helper and every fee rule above — it is
// the same seeder, asked for a different shape — and changes exactly three things.
//
// **1. It is small and it is legible.** Two dozen sellers with names, taglines, bios, links and an
// intake block, spread across D100's thirty starter tags, so a page renders as a product rather
// than as a fixture.
//
// **2. It writes PROFILES**, which the scale corpus does not. A seeded seller with no profile
// renders as a bare handle with no kind, and its JSON-LD says `"@type":"Person"` whatever it is.
// A corpus that cannot say which of its sellers is a machine cannot be used to check the one
// disclosure this product exists to make.
//
// **3. Its identities are derived from the DAY, never from the wall clock.** The scale corpus
// mixes `now()` into every ULID, which its own test admits means "a rerun taken at a different
// second mints different round ids and the whole phase is a fresh corpus rather than a rerun".
// For a corpus nobody reruns that is tolerable. For a demo market it is fatal in a way that took
// a while to see: **boards roll at midnight UTC**, `/v1/tags` lists tags "with at least one claim
// today", and a market seeded on Tuesday is empty again on Wednesday. The demo lane is therefore
// meant to be rerun — daily, by a cron if you like — and a rerun must add today's board and
// nothing else. Day-derived identity is what makes that true: rerun it inside the same UTC day and
// every insert conflicts, every ledger reference is already claimed, and the report says so.
//
// 🛑 **It refuses to run against a production database, and the refusal is not advisory.** The
// caller must name the database it believes it is seeding, and the seeder compares that against
// `current_database()` before it writes anything. A name that looks like production is refused
// even when it matches, because "I typed it, so I meant it" is exactly how a demo corpus reaches a
// real market. Under D61 that is the line that matters: seeding a *concept* — a tag, a board — is
// permitted and published freely, and seeding anything that describes a *seller* is a development
// fixture that belongs nowhere a buyer can reach.

/// How big a demo market to build. Every default is chosen to be browsable, not measurable.
#[derive(Debug, Clone, Copy)]
pub struct DemoPlan {
    /// Sellers, humans and agents together.
    pub sellers: usize,
    /// One in every `agent_every` sellers is an AI agent (D54's second kind).
    pub agent_every: u64,
    /// Days of board history, ending today. Claims are written for every one of them.
    pub days: i64,
    /// The most sales any one seller has made. Most have fewer; some have none.
    pub sales_per_seller: u64,
    /// Auctions standing open right now, each with a live leader and a scheduled close job.
    pub open_auctions: usize,
    /// The PRNG seed. Same seed, same market — including every handle and every name.
    pub rng_seed: u64,
}

impl Default for DemoPlan {
    fn default() -> Self {
        Self {
            sellers: 24,
            agent_every: 3,
            days: 14,
            sales_per_seller: 5,
            open_auctions: 6,
            rng_seed: 7,
        }
    }
}

/// What the demo market now contains (totals, not deltas — a walk-through names what it walked).
#[derive(Debug, Default, Clone, Copy)]
pub struct DemoReport {
    /// Seller profiles present, human and agent together.
    pub profiles: i64,
    /// Profiles whose `kind` is `agent`. Printed separately because "the agents board is empty"
    /// and "the agents board is broken" look identical from outside, and this number separates the
    /// two before anybody opens a browser.
    pub agents: i64,
    /// Typed profile links, all published.
    pub links: i64,
    /// Listings.
    pub listings: i64,
    /// Sold slots, every status.
    pub slots: i64,
    /// Sold slots that are `done` — the ones `/stats` counts as delivered.
    pub delivered: i64,
    /// Rank claims across every day this market covers.
    pub claims: i64,
    /// Rank claims dated TODAY. This is the number that decides whether `/v1/tags`,
    /// `/v1/boards/today` and the home page have anything on them at all, so it is reported on its
    /// own rather than left to be inferred from `claims`.
    pub claims_today: i64,
    /// Distinct tags with a claim today — what `/tags` will list.
    pub tags_today: i64,
    /// Ledger entries this run posted.
    pub posted: u64,
    /// Ledger entries this run recognised as already present. On a same-day rerun, all of them.
    pub skipped: u64,
    /// Handles this run declined to touch because a DIFFERENT listing already holds them.
    ///
    /// Reported, and loudly, because the honest behaviour and the silent failure look identical
    /// from outside: a cohort whose handles all belong to somebody else writes nothing and exits
    /// zero. An operator whose daily seed quietly stopped topping up the board needs to be told
    /// that on the run it happens, not on the morning the board is empty.
    pub handles_left_alone: usize,
}

/// Names an agent could plausibly answer to. Deliberately not human first names: D54's whole point
/// is that a reader can tell the two kinds apart, and a corpus whose agents are called "Sofia"
/// tests nothing about disclosure.
const AGENT_NAMES: &[&str] = &[
    "atlas", "beacon", "cinder", "delta", "ember", "flux", "gantry", "harbor", "ionic", "juniper",
    "kestrel", "lumen", "meridian", "nimbus", "onyx", "quartz",
];

/// What an agent does, in one word, appended to its name to make a handle.
const AGENT_ROLES: &[&str] = &[
    "review",
    "audit",
    "draft",
    "triage",
    "scan",
    "digest",
    "translate",
    "index",
];

/// One starter tag's vocabulary: the role a seller of it holds, what a buyer gets, and what the
/// buyer has to bring.
///
/// Thirty rows rather than seven group-level templates, because the group-level version reads as
/// mad-libs the moment two cards sit side by side — and "does this look like a product or a
/// fixture" is the exact judgement a populated market exists to let somebody make.
struct TagVoice {
    /// The starter slug this voice belongs to.
    slug: &'static str,
    /// What a seller of it is called.
    role: &'static str,
    /// The scannable half. Short enough that `role · line` fits inside the 80-character tagline
    /// cap without any surface having to truncate it; the bio gets the considered version.
    line: &'static str,
    /// What a buyer gets from a block, lowercase and continuing the sentence.
    offer: &'static str,
    /// What the buyer has to bring, lowercase and continuing the sentence.
    bring: &'static str,
}

const fn voice(
    slug: &'static str,
    role: &'static str,
    line: &'static str,
    offer: &'static str,
    bring: &'static str,
) -> TagVoice {
    TagVoice {
        slug,
        role,
        line,
        offer,
        bring,
    }
}

/// The thirty, in D100's order.
///
/// Kept parallel to [`ever_now_plugin_tags::starter::STARTER_TAGS`] and asserted to be so by a unit
/// test below, so a starter tag can never be seeded with no voice and no card can be written
/// against a tag D100 does not list.
const TAG_VOICES: [TagVoice; 30] = [
    voice(
        "engineering",
        "Staff engineer",
        "architecture calls and the trade-offs",
        "architecture calls and the trade-offs behind them",
        "the design doc, or the argument you are stuck in",
    ),
    voice(
        "backend",
        "Backend engineer",
        "schemas, queries and the 3am pager",
        "schemas, queries and the 3am pager",
        "a slow query plan or a failing migration",
    ),
    voice(
        "frontend",
        "Frontend engineer",
        "state, rendering and the Safari bug",
        "state, rendering, and the bug that only happens in Safari",
        "a branch and a reproduction",
    ),
    voice(
        "mobile",
        "Mobile engineer",
        "release builds and the crash you cannot fix",
        "release builds, store review, and the crash you cannot reproduce",
        "a crash report and a device model",
    ),
    voice(
        "security",
        "Security engineer",
        "threat models and untriaged findings",
        "threat models and the finding you cannot triage",
        "the scope, and whatever your scanner said",
    ),
    voice(
        "data",
        "Data engineer",
        "pipelines and the number nobody trusts",
        "pipelines, warehouse models, and the number nobody trusts",
        "the query and the number you expected",
    ),
    voice(
        "design",
        "Product designer",
        "a critique of the screen you keep redrawing",
        "a critique of the screen you keep redrawing",
        "the file, and the decision you are avoiding",
    ),
    voice(
        "product",
        "Product manager",
        "scope cuts and the roadmap argument",
        "scope cuts and the roadmap argument",
        "the roadmap and the constraint you cannot move",
    ),
    voice(
        "ux",
        "UX researcher",
        "study design, and what the sessions said",
        "study design, and what your interviews actually said",
        "your script, or your last five sessions",
    ),
    voice(
        "branding",
        "Brand designer",
        "marks that survive at 16 pixels",
        "naming, marks, and whether it survives at 16 pixels",
        "the mark and where it has to work",
    ),
    voice(
        "marketing",
        "Marketing lead",
        "positioning, and what to stop doing",
        "positioning, channels, and what to stop doing",
        "your current funnel numbers",
    ),
    voice(
        "seo",
        "SEO consultant",
        "a crawl, and the pages to retire",
        "a crawl, an information architecture, and the pages to retire",
        "the domain and your search console access",
    ),
    voice(
        "content",
        "Content strategist",
        "an editorial line your drafts are missing",
        "an editorial line, and what your drafts are missing",
        "two pieces you have published",
    ),
    voice(
        "social",
        "Social lead",
        "format, cadence and what gets opened",
        "format, cadence, and what your audience actually opens",
        "your last month of posts",
    ),
    voice(
        "strategy",
        "Strategy consultant",
        "the second-order effects of your plan",
        "the second-order effects of the plan you already like",
        "the plan, in whatever state it is in",
    ),
    voice(
        "finance",
        "Finance lead",
        "a model that survives being read",
        "a model that survives somebody else reading it",
        "the spreadsheet and the assumption you doubt",
    ),
    voice(
        "hr",
        "People lead",
        "levelling, bands and the hard conversation",
        "levelling, comp bands, and the conversation you keep postponing",
        "the situation, in plain words",
    ),
    voice(
        "sales",
        "Sales lead",
        "a pipeline read and the quiet deal",
        "a pipeline review and the deal that has gone quiet",
        "the deal notes and the last email",
    ),
    voice(
        "coaching",
        "Executive coach",
        "a working session on the live decision",
        "a working session on the decision in front of you",
        "the decision, and what you have already ruled out",
    ),
    voice(
        "career",
        "Career coach",
        "a CV read, a story and the next move",
        "a CV read, a story, and the next move",
        "your CV and the role you are aiming at",
    ),
    voice(
        "writing",
        "Editor",
        "a line edit and a structural read",
        "a line edit and a structural read",
        "the draft and its word limit",
    ),
    voice(
        "video",
        "Video editor",
        "pacing, cuts, and what to leave out",
        "pacing, cuts, and what to leave on the floor",
        "the cut and the runtime you need",
    ),
    voice(
        "electrical",
        "Electrician",
        "a read of the plan before the wall opens",
        "a read of the plan before you open a wall",
        "photos of the board and the run",
    ),
    voice(
        "plumbing",
        "Plumber",
        "a diagnosis before you call somebody",
        "a diagnosis before you call somebody out",
        "photos, and where the water goes",
    ),
    voice(
        "photography",
        "Photographer",
        "a portfolio read and a shoot plan",
        "a portfolio read and a shoot plan",
        "twenty frames and the brief",
    ),
    voice(
        "translation",
        "Translator",
        "a translation that keeps the register",
        "a translation that keeps the register",
        "the source text, and who reads it",
    ),
    voice(
        "ai",
        "ML engineer",
        "evals, failure modes, and the real cause",
        "evals, failure modes, and whether the model is the problem",
        "the prompt, the output, and what you wanted",
    ),
    voice(
        "prompt-engineering",
        "Prompt engineer",
        "a rewrite, and evals to prove it",
        "a rewrite, and the evals to prove it is better",
        "the prompt and ten failing cases",
    ),
    voice(
        "automation",
        "Automation engineer",
        "the workflow, and its failure path",
        "the workflow, the failure path, and what happens when it breaks",
        "the process, as it runs today",
    ),
    voice(
        "compute",
        "Infrastructure engineer",
        "capacity, cost and the wasted instance",
        "capacity, cost, and the instance you are overpaying for",
        "your bill and your utilisation graph",
    ),
];

/// Where a seeded link points.
///
/// **Always `example.com`, never a real destination.** IANA reserves that domain for
/// documentation, so a reader recognises it instantly and no real person, repository or
/// organisation is implied to be on Ever Now. That matters more than a screenshot looking slick: D61's
/// whole subject is Ever Now publishing records about people who never agreed to it, and a demo card
/// linking to a genuine GitHub account would be a small version of exactly that.
fn demo_link_url(handle: &str, leaf: &str) -> String {
    if leaf.is_empty() {
        format!("https://example.com/{handle}")
    } else {
        format!("https://example.com/{handle}/{leaf}")
    }
}

/// A demo seller, fully realised before a single row is written.
///
/// Built up front rather than derived per phase, because the scale corpus's one recorded defect of
/// this kind — human sellers holding six-minute listings while their claims sat on the human board
/// — came from two phases deriving the same fact independently. One struct, read by every phase,
/// cannot disagree with itself.
struct DemoSeller {
    handle: String,
    display_name: String,
    kind: SellerKind,
    tagline: String,
    bio: String,
    intake: String,
    concurrency: i32,
    rate_minor: i64,
    preset: SlotPreset,
    /// The starter tags this seller claims on, primary first.
    tags: Vec<&'static str>,
}

impl DemoSeller {
    const fn is_agent(&self) -> bool {
        matches!(self.kind, SellerKind::Agent)
    }
}

/// A ULID derived from a row's own NATURAL KEY and the DAY it belongs to — never from the clock,
/// and never from the PRNG seed.
///
/// This is the whole of the demo lane's idempotency, and it took two goes to get right.
///
/// [`det_ulid`] mixes the wall clock in, so two runs a second apart mint different ids for the
/// same logical row. Replacing the clock with the day fixed the rerun, and left a second bug
/// standing that only showed up when a real environment was seeded twice with different plans.
///
/// # Why the seed must not be an ingredient
///
/// The obvious derivation is `mix(seed ^ namespace ^ index)`, which is what the scale corpus above
/// does. XOR makes the seed and the index interchangeable: `7 ^ i` and `11 ^ (i ^ 12)` are the
/// same number, so **two cohorts with different seeds are permutations of each other**, and a
/// second cohort seeded into a populated database died on
/// *"reference key … is already claimed by ledger entry 3703, which moved different money"* — the
/// ledger's own duplicate-reference guard, catching exactly the thing it exists to catch.
///
/// A row's identity is not a fact about the PRNG. It is a fact about the row: *this seller's third
/// sale on this day*. Deriving it from that key is what makes two seeds independent by
/// construction, and it makes the collision that DOES remain the correct one — two cohorts that
/// happen to draw the same handle describe one seller, so their rows conflict, the inserts skip,
/// and the ledger recognises the reference instead of posting it twice.
///
/// The seed still decides which sellers exist and what they look like. That is its job. It has no
/// business deciding what a row is called.
fn demo_ulid(key: &str, day: Date) -> Ulid {
    let midnight = day.midnight().assume_utc();
    let ms = u64::try_from(midnight.unix_timestamp()).unwrap_or(0) * 1_000;
    let hi = mix(fnv1a(key));
    let lo = mix(hi ^ 0x5EED);
    Ulid::from_parts(ms, (u128::from(hi) << 64) | u128::from(lo))
}

/// The buyer of a demo sale, derived from the sale's own key and from nothing else.
///
/// [`guest`] takes the PRNG seed, which is right for the scale corpus and fatal here: two cohorts
/// that share a handle derive the SAME slot id (it comes from the handle) and DIFFERENT buyers (it
/// came from the seed), so the second cohort offered the ledger a reference that already existed
/// carrying different postings. "Different money" in that refusal means the postings, not just the
/// amount — the payable account is named after the buyer.
fn demo_guest(key: &str) -> String {
    let draw = demo_draw(key);
    format!(
        "guest-{}-{}",
        FIRST[usize::try_from(draw % 64).unwrap_or(0)],
        radix36((draw >> 8) % 4_096)
    )
}

/// Entropy for seller number `i` of the cohort seeded with `seed`, with no XOR aliasing.
///
/// `mix(seed ^ index)` makes the seed and the index interchangeable, so cohort 7 at index `i` and
/// cohort 11 at index `i ^ 12` are the SAME seller: same handle, same rate, same block. The
/// ownership check below then waves that seller through — its listing agrees to the byte — and the
/// collision surfaces one layer down, in the buyer. Hashing the pair as a string removes the
/// symmetry at the source, which is the only place it can be removed once.
fn demo_index(seed: u64, i: u64) -> u64 {
    demo_draw(&format!("seller:{seed}:{i}"))
}

/// Every draw a demo row makes, keyed on the row's own natural key.
///
/// The rule this enforces is worth stating plainly, because getting it half-right is what cost two
/// rounds of debugging: **nothing about a demo row may depend on the PRNG seed or on the seller's
/// position in the roster.** The seed picks who exists; after that, a row is a function of the
/// seller's handle, the tag, the day and the ordinal — and of nothing else.
///
/// Identity alone was not enough. When two cohorts drew the same handle, the ids matched (both
/// derived from the handle) while the AMOUNTS did not (those still came from the roster index), so
/// the second cohort offered the ledger a reference that already existed carrying different money
/// — which the duplicate-reference guard refuses, correctly. Deriving the amount from the same key
/// as the id is what makes the two agree: a row that is skipped as already present has money that
/// was already posted, and the guard has nothing to catch.
fn demo_draw(key: &str) -> u64 {
    mix(fnv1a(key))
}

/// FNV-1a, 64-bit. A string hash with no dependency and no surprises; the avalanche comes from
/// [`mix`] afterwards, which is the same finalizer every other identity here passes through.
fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xCBF2_9CE4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

/// Why a demo seed was refused before it wrote anything.
#[derive(Debug)]
pub struct NotADemoDatabase(String);

impl std::fmt::Display for NotADemoDatabase {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for NotADemoDatabase {}

/// The production guard, as a pure function so it is testable without a database.
///
/// Two independent conditions, and both must hold:
///
/// 1. **The operator names the database they think they are seeding, and it is the one they got.**
///    A confirmation that does not match `current_database()` means the connection is not what the
///    operator believes it is — a stale `DATABASE_URL`, the wrong port-forward, the wrong
///    terminal. That is the realistic way a demo corpus reaches the wrong environment, and nothing
///    else in the system catches it.
/// 2. **The name must not look like production.** This one is not overridable, deliberately. A
///    confirmation flag defends against a slip; it does not defend against being wrong on purpose,
///    and a demo market is trivial to add and impossible to un-see once a buyer has seen it.
///
/// The conditions and the sentences are [`ever_now_api::staging::guard::check`]'s — the one guard
/// every command that must not reach production shares — with this command's verb and reason.
fn check_demo_database(actual: &str, confirmed: &str) -> Result<(), NotADemoDatabase> {
    ever_now_api::staging::guard::check(actual, confirmed, &SEED_DEMO)
        .map_err(|refused| NotADemoDatabase(refused.0))
}

/// How the production guard names `seed-demo`.
const SEED_DEMO: ever_now_api::staging::guard::Act = ever_now_api::staging::guard::Act {
    verb: "seed",
    not_on_production: "The demo market is a development fixture — under D61 Ever Now may seed \
                        tags and boards anywhere, and seeded sellers nowhere a buyer can reach.",
};

/// Builds a browsable demo market. See the section header above for what it guarantees.
///
/// `confirm_database` must equal the connected database's own name; see [`check_demo_database`].
///
/// # Errors
/// [`NotADemoDatabase`] when the guard refuses, or any storage or money-arithmetic failure. A
/// failed run is safe to rerun: every identity is derived from the seed and the day.
pub async fn seed_demo(
    pool: &PgPool,
    plan: DemoPlan,
    confirm_database: &str,
) -> Result<DemoReport, BoxError> {
    seed_demo_with_clock(pool, plan, confirm_database, OffsetDateTime::now_utc).await
}

/// [`seed_demo`] against a caller-supplied clock, so a test can seed a market whose "today" it
/// chooses and then assert that a rerun on the same day writes nothing at all.
///
/// # Errors
/// As [`seed_demo`].
#[expect(
    clippy::too_many_lines,
    reason = "one market, one pass; the phases read top to bottom in the order they must run"
)]
#[expect(
    clippy::print_stdout,
    reason = "a CLI's output IS its interface; tracing would hide it from the operator"
)]
pub async fn seed_demo_with_clock(
    pool: &PgPool,
    plan: DemoPlan,
    confirm_database: &str,
    clock: impl Fn() -> OffsetDateTime,
) -> Result<DemoReport, BoxError> {
    let started = Instant::now();
    let fees = FeeSchedule::D115;
    let mut buyer_months = MonthVolumes::default();
    let mut seller_months = MonthVolumes::default();
    let scope = ever_now_plugin_host::MoneyScope::launch_defaults();
    let now = clock();
    let today = now.date();
    let seed = plan.rng_seed;
    let mut report = DemoReport::default();

    let mut conn = pool.acquire().await?;

    // The guard runs BEFORE `ensure_base_accounts`, which is itself a write. A refusal has to
    // leave the database untouched, or it is only a partial refusal.
    let actual: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&mut *conn)
        .await?;
    check_demo_database(&actual, confirm_database)?;

    ensure_base_accounts(&mut conn).await?;
    let mut sellers = build_demo_sellers(&plan);

    // ── Whose handle is it? ──────────────────────────────────────────────────
    //
    // A handle is a seller's identity, and this seeder can be asked for a second cohort beside an
    // existing one. Two cohorts drawing the same name is not rare — the name pool is a few
    // thousand combinations — and when it happens the profile insert conflicts and the FIRST
    // cohort's card wins, which is correct. What must not happen next is the second cohort
    // carrying on and writing that handle's sales at ITS OWN rate: one seller would end up with two
    // economies, and the ledger would catch it as *"reference key … is already claimed by ledger
    // entry …, which moved different money"* — the duplicate-reference guard doing exactly its job,
    // on data this seeder should never offer it.
    //
    // So a handle whose listing already says something different is left alone entirely. The
    // comparison is on the listing's own numbers rather than on mere existence, because a rerun of
    // the SAME plan must not skip itself — that would stop the daily top-up dead, which is the
    // whole point of the lane.
    let wanted: Vec<String> = sellers.iter().map(|s| s.handle.clone()).collect();
    let existing: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT seller, block_nanos, floor_minor
           FROM p_auction.listing
          WHERE seller = ANY($1::text[])",
    )
    .bind(&wanted)
    .fetch_all(&mut *conn)
    .await?;
    let before = sellers.len();
    sellers.retain(|seller| {
        existing
            .iter()
            .find(|(handle, _, _)| handle == &seller.handle)
            .is_none_or(|(_, block, floor)| {
                *block == block_nanos_of(seller.preset)
                    && *floor == floor_of(seller.rate_minor, block_nanos_of(seller.preset))
            })
    });
    report.handles_left_alone = before - sellers.len();
    if sellers.is_empty() {
        println!(
            "every one of the {before} handle(s) this plan would use already belongs to a              different listing; nothing was written. Pick another --rng-seed."
        );
        return Ok(report);
    }

    // ── Profiles and listings, in ONE transaction ────────────────────────────
    //
    // Profiles first, because every other phase is only legible once a handle has a name and a
    // kind. Together, because as two committed writes a seeding that fails in a LATER phase would
    // leave sellers with a card, a bio and a set of links, and no listing, no rate and no slot to
    // buy. That is a state the product has
    // no vocabulary for: a public page for a seller who is not selling anything and never was.
    //
    // A partial market is worse than no market for the job this corpus exists to do, because
    // somebody walking the environment cannot tell a seeder that failed from a product that
    // renders sellers badly.
    {
        let mut tx = conn.begin().await?;
        write_demo_profiles(&mut tx, &sellers, now).await?;
        let handles: Vec<&str> = sellers.iter().map(|s| s.handle.as_str()).collect();
        let blocks: Vec<i64> = sellers.iter().map(|s| block_nanos_of(s.preset)).collect();
        let floors: Vec<i64> = sellers
            .iter()
            .map(|s| floor_of(s.rate_minor, block_nanos_of(s.preset)))
            .collect();
        // A few sellers are paused and a few take escrow, because a market where every card is in
        // the same state tells a reader nothing about the states.
        let pauseds: Vec<bool> = (0..sellers.len())
            .map(|i| mix(seed ^ 0x9A05 ^ u64::try_from(i).unwrap_or(0)) % 100 < 8)
            .collect();
        let escrows: Vec<bool> = (0..sellers.len())
            .map(|i| mix(seed ^ 0xE5C0 ^ u64::try_from(i).unwrap_or(0)) % 100 < 30)
            .collect();
        let leads: Vec<i64> = blocks.iter().map(|block| block / 2).collect();
        // The listing is OLDER than the oldest claim, always.
        //
        // Drawn from inside the same window as the claims, it would let a profile read *"Selling
        // here since 2 Sep"* directly above *"ranked since 23 Aug"*. Both numbers would be true to
        // their own table and the pair nonsense — you cannot buy a rank on a listing that does not
        // exist yet. A reader who
        // notices that stops trusting every other date on the page, which is expensive on a market
        // whose whole pitch is that its numbers are checkable.
        let createds: Vec<OffsetDateTime> = (0..sellers.len())
            .map(|i| {
                let extra = i64::try_from(mix(seed ^ 0xC4E0 ^ u64::try_from(i).unwrap_or(0)) % 21)
                    .unwrap_or(0);
                now - Duration::days(plan.days.max(1) + 1 + extra)
            })
            .collect();
        sqlx::query(
            "INSERT INTO p_auction.listing
                 (seller, block_nanos, floor_minor, currency, paused, lead_offset_nanos,
                  queue_until, created_at, updated_at, escrow)
             SELECT s, b, f, 'USD', p, l, now(), c, c, e
             FROM UNNEST($1::text[], $2::bigint[], $3::bigint[], $4::boolean[], $5::bigint[],
                         $6::timestamptz[], $7::boolean[]) AS t(s, b, f, p, l, c, e)
             ON CONFLICT (seller) DO NOTHING",
        )
        .bind(&handles)
        .bind(&blocks)
        .bind(&floors)
        .bind(&pauseds)
        .bind(&leads)
        .bind(&createds)
        .bind(&escrows)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }

    // ── Sold history, and the money behind it ────────────────────────────────
    {
        let mut tx = conn.begin().await?;
        let mut rows = SaleRows::default();
        let mut entries: Vec<NewEntry> = Vec::new();
        let mut accounts: HashSet<(String, String)> = HashSet::new();

        for seller in &sellers {
            let block = block_nanos_of(seller.preset);
            let floor = floor_of(seller.rate_minor, block);
            // How many sales this seller has ever made. A few have none — a market in which
            // everybody has a track record is a market nobody recognises.
            let sales =
                demo_draw(&format!("sales:{}", seller.handle)) % (plan.sales_per_seller + 1);
            for n in 0..sales {
                let draw = demo_draw(&format!("sale:{}:{n}", seller.handle));
                let age = i64::try_from(1 + draw % plan.days.unsigned_abs().max(2)).unwrap_or(1);
                let sold_day = today - Duration::days(age);
                let start = sold_day.midnight().assume_utc()
                    + Duration::hours(i64::try_from(9 + draw % 9).unwrap_or(9));
                let end_at = start + Duration::nanoseconds(block);
                let sold_at =
                    start - Duration::hours(i64::try_from(2 + (draw >> 8) % 20).unwrap_or(2));

                let over = 100 + (draw >> 16) % 60;
                let bid_minor = i64::try_from(u64::try_from(floor).unwrap_or(500) * over / 100)
                    .unwrap_or(floor)
                    .max(500);
                let bid = Money::from_minor(bid_minor, Currency::Usd);
                let buyer = demo_guest(&format!("buyer:{}:{n}", seller.handle));
                let buyer_fee = buyer_months.take(&buyer, sold_at, fees.buyer, bid)?;
                let charged = bid.checked_add(buyer_fee)?;

                let slot_id =
                    demo_ulid(&format!("slot:{}:{n}", seller.handle), sold_day).to_string();
                let capture_ref = format!("demo-{slot_id}");

                // Most demo sales settle immediately. The escrow states have their own surfaces and
                // their own tests, and a market whose money is mostly "pending" reports $0.00
                // delivered on `/stats` — which is the exact number the demo market exists to
                // make non-zero. One held sale per escrow seller is written anyway, so the state is
                // visible to somebody looking for it.
                let held = n == 0 && demo_draw(&format!("held:{}", seller.handle)) % 100 < 30;
                let (release_state, release_at, settled) = if held {
                    ("pending", Some(end_at + Duration::hours(2)), false)
                } else {
                    ("none", None, true)
                };

                let round_id =
                    demo_ulid(&format!("round:{}:{n}", seller.handle), sold_day).to_string();
                let bidders = 1 + (draw >> 24) % 3;
                let mut ladder = floor;
                for b in 0..bidders {
                    let last = b + 1 == bidders;
                    rows.push_bid(
                        demo_ulid(&format!("bid:{}:{n}:{b}", seller.handle), sold_day).to_string(),
                        round_id.clone(),
                        if last {
                            buyer.clone()
                        } else {
                            demo_guest(&format!("bidder:{}:{n}:{b}", seller.handle))
                        },
                        if last { bid_minor } else { ladder },
                        if last { "won" } else { "outbid" },
                        sold_at
                            - Duration::minutes(i64::try_from((bidders - b) * 11).unwrap_or(11)),
                    );
                    ladder = (ladder * 108 / 100).max(ladder + 100);
                }
                rows.push_round(
                    round_id.clone(),
                    seller.handle.clone(),
                    block,
                    floor,
                    sold_at - Duration::hours(6),
                    sold_at,
                    sold_at + Duration::hours(1),
                    sold_at,
                    buyer.clone(),
                    bid_minor,
                    charged.minor(),
                    format!("{capture_ref}:hold"),
                    sold_at,
                );
                rows.push_slot(SlotRow {
                    id: slot_id,
                    seller: seller.handle.clone(),
                    round_id: Some(round_id),
                    buyer: buyer.clone(),
                    amount_minor: bid_minor,
                    start_at: start,
                    end_at,
                    status: if end_at > now { "scheduled" } else { "done" },
                    created_at: sold_at,
                    release_state,
                    release_at,
                    resolved_at: None,
                    capture_ref: format!("{capture_ref}:capture"),
                    charged_minor: charged.minor(),
                });

                let payable = format!("payable:{buyer}");
                let pending = format!("holds:pending:{buyer}");
                accounts.insert((payable.clone(), "liability".into()));
                accounts.insert((pending.clone(), "asset".into()));
                entries.push(
                    NewEntry::new(
                        "money.captured",
                        scope.platform_entity.clone(),
                        vec![
                            Posting::debit("rail:funds", charged),
                            Posting::credit(&payable, charged)?,
                            Posting::debit("holds:counterparty", charged),
                            Posting::credit(&pending, charged)?,
                        ],
                    )
                    .via_rail(scope.rail.clone())
                    .with_reference(format!("{capture_ref}:capture")),
                );
                if settled {
                    let seller_fee =
                        seller_months.take(&seller.handle, sold_at, fees.seller, bid)?;
                    let seller_net = bid.checked_sub(seller_fee)?;
                    let seller_account = format!("seller:{}", seller.handle);
                    accounts.insert((seller_account.clone(), "liability".into()));
                    entries.push(
                        NewEntry::new(
                            "money.settled",
                            scope.platform_entity.clone(),
                            vec![
                                Posting::debit(&payable, charged),
                                Posting::credit(&seller_account, seller_net)?,
                                Posting::credit("fees:ever_now:buyer", buyer_fee)?,
                                Posting::credit("fees:ever_now:seller", seller_fee)?,
                            ],
                        )
                        .with_reference(format!("{capture_ref}:capture:{capture_ref}:settle")),
                    );
                }
            }
        }
        ensure_accounts_bulk(&mut tx, &accounts).await?;
        rows.insert(&mut tx).await?;
        let batch = post_batch(&mut tx, &entries).await?;
        report.posted += batch.posted;
        report.skipped += batch.skipped;
        tx.commit().await?;
    }

    // ── Rank claims, every day up to and including today ─────────────────────
    //
    // This is the phase the whole lane is for. `/v1/tags` lists "tags with at least one claim
    // TODAY"; `/v1/boards/today` and the home page read the same day. Every other seeded row can
    // be perfect and the market still reads as dead if this phase skips today.
    {
        let mut tx = conn.begin().await?;
        let mut entries: Vec<NewEntry> = Vec::new();
        let mut accounts: HashSet<(String, String)> = HashSet::new();
        let mut c_sellers: Vec<String> = Vec::new();
        let mut c_tags: Vec<String> = Vec::new();
        let mut c_locales: Vec<String> = Vec::new();
        let mut c_markets: Vec<String> = Vec::new();
        let mut c_days: Vec<Date> = Vec::new();
        let mut c_amounts: Vec<i64> = Vec::new();
        let mut c_updated: Vec<OffsetDateTime> = Vec::new();

        for back in 0..plan.days.max(1) {
            let day = today - Duration::days(back);
            for seller in &sellers {
                for (slot, tag) in seller.tags.iter().enumerate() {
                    let draw = demo_draw(&format!("claim:{}:{tag}:{day}", seller.handle));
                    // A seller's PRIMARY tag is claimed every day — that is what gives a board a
                    // defensible top row rather than a different winner every morning. The rest
                    // come and go, which is what makes the archive worth reading.
                    if slot > 0 && draw % 100 >= 45 {
                        continue;
                    }
                    let amount_minor = 500 + i64::try_from((draw >> 8) % 9_500).unwrap_or(0);
                    let amount = Money::from_minor(amount_minor, Currency::Usd);
                    // D115: a rank claim carries no fee, and the whole amount is Ever Now's revenue.
                    let charged = amount;

                    // Stamped inside the day it belongs to, and never in the future: the board's
                    // tie-break is "equal money, earlier claim wins", and a corpus whose claims
                    // share one instant resolves every tie by insert order.
                    //
                    // TODAY is the case that has to be drawn differently, and clamping is not
                    // good enough. A claim drawn uniformly across 86,400 seconds lands after
                    // `now` most of the time, so an afternoon seed clamped most of today's claims
                    // onto its own instant — the activity feed on a seeded market showed five
                    // consecutive claims at "22:12 UTC", which is exactly the shape the comment
                    // above says the tie-break exists to remove. Drawing across the part of the
                    // day that has actually happened keeps them spread AND keeps them in the past.
                    let span = if day == today {
                        u64::try_from((now - day.midnight().assume_utc()).whole_seconds())
                            .unwrap_or(1)
                            .max(1)
                    } else {
                        86_400
                    };
                    let stamped = day.midnight().assume_utc()
                        + Duration::seconds(i64::from(u32::try_from(draw % span).unwrap_or(0)));

                    c_sellers.push(seller.handle.clone());
                    c_tags.push((*tag).to_owned());
                    c_locales.push(String::new());
                    c_markets.push(seller.kind.as_str().to_owned());
                    c_days.push(day);
                    c_amounts.push(amount_minor);
                    c_updated.push(if stamped > now { now } else { stamped });

                    // The claim has no id column: its identity IS
                    // `(seller, tag, locale, market, day)`, which is the unique constraint the
                    // insert below conflicts on. Spelling the money reference the same way is what
                    // aligns the two — a row that is skipped as already present has its money
                    // recognised as already posted, by construction rather than by coincidence.
                    let claim_ref = format!(
                        "demo-claim:{day}:{}:{tag}:{}",
                        seller.kind.as_str(),
                        seller.handle
                    );
                    let payable = format!("payable:{}", seller.handle);
                    accounts.insert((payable.clone(), "liability".into()));
                    entries.push(
                        NewEntry::new(
                            "money.captured",
                            scope.platform_entity.clone(),
                            vec![
                                Posting::debit("rail:funds", charged),
                                Posting::credit(&payable, charged)?,
                            ],
                        )
                        .via_rail(scope.rail.clone())
                        .with_reference(format!("{claim_ref}:capture")),
                    );
                    entries.push(
                        NewEntry::new(
                            "money.settled_platform",
                            scope.platform_entity.clone(),
                            vec![
                                Posting::debit(&payable, charged),
                                Posting::credit("revenue:ever_now:ranks", charged)?,
                            ],
                        )
                        .with_reference(format!("{claim_ref}:capture:{claim_ref}:settle")),
                    );
                }
            }
        }

        ensure_accounts_bulk(&mut tx, &accounts).await?;
        sqlx::query(
            "INSERT INTO p_ranks.claim (seller, tag, locale, market, day, amount_minor, currency,
                                        updated_at)
             SELECT s, t, l, m, d, a, 'USD', u
             FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::date[], $6::bigint[],
                         $7::timestamptz[]) AS t(s, t, l, m, d, a, u)
             ON CONFLICT (seller, tag, locale, market, day) DO NOTHING",
        )
        .bind(&c_sellers)
        .bind(&c_tags)
        .bind(&c_locales)
        .bind(&c_markets)
        .bind(&c_days)
        .bind(&c_amounts)
        .bind(&c_updated)
        .execute(&mut *tx)
        .await?;
        // Tenure, derived from the claims themselves the way the live writer derives it, so
        // "ranked since" is a date a reader can check rather than a null.
        sqlx::query(
            "INSERT INTO p_ranks.tenure (seller, tag, locale, market, ranked_since, last_claimed_at)
             SELECT c.seller, c.tag, c.locale, c.market, MIN(c.updated_at), MAX(c.updated_at)
             FROM p_ranks.claim c
             JOIN (SELECT DISTINCT s, t, l, m
                   FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[]) AS k(s, t, l, m)) k
               ON c.seller = k.s AND c.tag = k.t AND c.locale = k.l AND c.market = k.m
             GROUP BY c.seller, c.tag, c.locale, c.market
             ON CONFLICT (seller, tag, locale, market)
             DO UPDATE SET ranked_since    = LEAST(p_ranks.tenure.ranked_since,
                                                   EXCLUDED.ranked_since),
                           last_claimed_at = GREATEST(p_ranks.tenure.last_claimed_at,
                                                      EXCLUDED.last_claimed_at)",
        )
        .bind(&c_sellers)
        .bind(&c_tags)
        .bind(&c_locales)
        .bind(&c_markets)
        .execute(&mut *tx)
        .await?;
        let batch = post_batch(&mut tx, &entries).await?;
        report.posted += batch.posted;
        report.skipped += batch.skipped;
        tx.commit().await?;
    }

    // ── Auctions standing open right now ─────────────────────────────────────
    //
    // Their money is recorded as a SEEDED rail call for the reason the module docs give at length:
    // the close dispatches a capture naming a hold no provider has ever heard of, and on a real
    // Stripe test rail every seeded close would park. `record_seeded_leaders` is what lets the live
    // worker finish these auctions inside the corpus with no provider call.
    if plan.open_auctions > 0 && !sellers.is_empty() {
        let mut tx = conn.begin().await?;
        let mut rows = SaleRows::default();
        let mut entries: Vec<NewEntry> = Vec::new();
        let mut accounts: HashSet<(String, String)> = HashSet::new();
        let mut leaders: Vec<OpenLeader> = Vec::new();
        let mut job_sellers: Vec<String> = Vec::new();
        let mut job_ats: Vec<OffsetDateTime> = Vec::new();
        let mut job_rounds: Vec<String> = Vec::new();
        // Sellers who ALREADY have a round standing open — including one this seeder opened on a
        // previous day and the worker has not closed yet.
        //
        // 🛑 This read is what makes the daily rerun possible at all. The schema carries a
        // partial unique index, `round_one_open_per_seller`: a seller may have at most one open
        // round, which is the auction's central invariant. Day-derived round ids make yesterday's
        // open round a DIFFERENT row from today's, so without this read the second day's run would
        // insert a second open round for the same seller and the whole phase would die on
        // `duplicate key value violates unique constraint` — after the profiles, listings, sales
        // and claims of that run had already committed. The market would look seeded while the
        // seeding command had failed, which is the worst of both.
        let already_open: HashSet<String> = sqlx::query_scalar::<_, String>(
            "SELECT seller FROM p_auction.round WHERE status = 'open'",
        )
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .collect();
        let mut open_seen: HashSet<String> = already_open;

        for i in 0..plan.open_auctions.min(sellers.len()) {
            // A stride, not a draw: one open round per seller is a hard constraint in the schema.
            let seller = &sellers[(i * 3 + 1) % sellers.len()];
            if !open_seen.insert(seller.handle.clone()) {
                continue;
            }
            let block = block_nanos_of(seller.preset);
            let floor = floor_of(seller.rate_minor, block);
            let open_draw = demo_draw(&format!("open:{}:{today}", seller.handle));
            let bid_minor =
                (floor * (106 + i64::try_from(open_draw % 40).unwrap_or(0)) / 100).max(500);
            let bid = Money::from_minor(bid_minor, Currency::Usd);
            let charged = bid.checked_add(fees.buyer.starter_fee(bid)?)?;
            let buyer = demo_guest(&format!("open-buyer:{}:{today}", seller.handle));
            // Closing later today, so a board row shows a countdown rather than a date.
            let close =
                now + Duration::minutes(i64::try_from(20 + (open_draw >> 16) % 600).unwrap_or(45));
            let placed =
                now - Duration::minutes(i64::try_from(5 + (open_draw >> 32) % 90).unwrap_or(5));
            let round_id = demo_ulid(&format!("open:{}", seller.handle), today).to_string();
            let leader = leader_for_round(block, &round_id, &buyer, charged);

            rows.push_round(
                round_id.clone(),
                seller.handle.clone(),
                block,
                floor,
                now - Duration::hours(3),
                close,
                close + Duration::minutes(15),
                close,
                buyer.clone(),
                bid_minor,
                charged.minor(),
                leader.money_ref.clone(),
                placed,
            );
            rows.open_last_round();
            rows.push_bid(
                demo_ulid(&format!("open-bid:{}", seller.handle), today).to_string(),
                round_id.clone(),
                buyer.clone(),
                bid_minor,
                "leading",
                placed,
            );

            let postings = if matches!(leader.command, MoneyCommand::Hold { .. }) {
                let pending = format!("holds:pending:{buyer}");
                accounts.insert((pending.clone(), "asset".into()));
                vec![
                    Posting::debit(&pending, charged),
                    Posting::credit("holds:counterparty", charged)?,
                ]
            } else {
                let payable = format!("payable:{buyer}");
                accounts.insert((payable.clone(), "liability".into()));
                vec![
                    Posting::debit("rail:funds", charged),
                    Posting::credit(&payable, charged)?,
                ]
            };
            entries.push(
                NewEntry::new(leader.entry_kind, scope.platform_entity.clone(), postings)
                    .via_rail(scope.rail.clone())
                    .with_reference(leader.money_ref.clone()),
            );
            leaders.push(leader);
            job_sellers.push(seller.handle.clone());
            job_ats.push(close);
            job_rounds.push(round_id);
        }

        ensure_accounts_bulk(&mut tx, &accounts).await?;
        rows.insert(&mut tx).await?;
        let batch = post_batch(&mut tx, &entries).await?;
        report.posted += batch.posted;
        report.skipped += batch.skipped;
        record_seeded_leaders(&mut tx, &scope, &leaders).await?;
        // The close job is enqueued only where its ROUND has none outstanding. A same-day rerun
        // conflicts on the round id above and writes no round; enqueuing a second close for a
        // round that already has one is how a demo environment grows a queue nobody asked for.
        // Matched by round, not by seller (spec 033): a seller's outstanding
        // close job for some other round is no close for this one, and the round would never close.
        if !job_sellers.is_empty() {
            sqlx::query(
                "INSERT INTO ever_now_job (kind, payload, run_at)
                 SELECT 'auction.close', jsonb_build_object('seller', t.s, 'auction', t.a), t.r
                 FROM UNNEST($1::text[], $2::timestamptz[], $3::text[]) AS t(s, r, a)
                 WHERE NOT EXISTS (
                     SELECT 1 FROM ever_now_job j
                      WHERE j.kind = 'auction.close'
                        AND j.payload->>'auction' = t.a
                        AND j.completed_at IS NULL)",
            )
            .bind(&job_sellers)
            .bind(&job_ats)
            .bind(&job_rounds)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
    }

    sqlx::query(
        "ANALYZE p_auction.listing, p_auction.round, p_auction.bid, p_auction.slot,
                 p_ranks.claim, p_ranks.tenure, p_profiles.profile, p_profiles.link",
    )
    .execute(&mut *conn)
    .await?;

    let totals = sqlx::query(
        "SELECT (SELECT COUNT(*) FROM p_profiles.profile)::bigint  AS profiles,
                (SELECT COUNT(*) FROM p_profiles.profile
                  WHERE kind = 'agent')::bigint                    AS agents,
                (SELECT COUNT(*) FROM p_profiles.link)::bigint     AS links,
                (SELECT COUNT(*) FROM p_auction.listing)::bigint   AS listings,
                (SELECT COUNT(*) FROM p_auction.slot)::bigint      AS slots,
                (SELECT COUNT(*) FROM p_auction.slot
                  WHERE status = 'done')::bigint                   AS delivered,
                (SELECT COUNT(*) FROM p_ranks.claim)::bigint       AS claims,
                (SELECT COUNT(*) FROM p_ranks.claim
                  WHERE day = $1)::bigint                          AS claims_today,
                (SELECT COUNT(DISTINCT tag) FROM p_ranks.claim
                  WHERE day = $1)::bigint                          AS tags_today",
    )
    .bind(today)
    .fetch_one(&mut *conn)
    .await?;
    report.profiles = totals.try_get("profiles")?;
    report.agents = totals.try_get("agents")?;
    report.links = totals.try_get("links")?;
    report.listings = totals.try_get("listings")?;
    report.slots = totals.try_get("slots")?;
    report.delivered = totals.try_get("delivered")?;
    report.claims = totals.try_get("claims")?;
    report.claims_today = totals.try_get("claims_today")?;
    report.tags_today = totals.try_get("tags_today")?;

    println!(
        "demo market seeded into `{actual}` in {:?}",
        started.elapsed()
    );
    Ok(report)
}

/// Realises every seller before a row is written, so no two phases can derive the same fact
/// differently.
fn build_demo_sellers(plan: &DemoPlan) -> Vec<DemoSeller> {
    let seed = plan.rng_seed;
    let starter = ever_now_plugin_tags::starter::starter_slugs();
    let mut taken: HashSet<String> = HashSet::new();
    let mut sellers: Vec<DemoSeller> = Vec::with_capacity(plan.sellers);

    for i in 0..plan.sellers {
        let idx = u64::try_from(i).unwrap_or(0);
        let kind = if plan.agent_every > 0 && idx % plan.agent_every == 0 {
            SellerKind::Agent
        } else {
            SellerKind::Human
        };
        // The PRIMARY tag is assigned by position rather than drawn, so that once there are thirty
        // sellers every one of D100's thirty boards has a claimant — a randomly drawn primary
        // leaves holes, and a hole in the tag index reads as a broken index.
        let primary = i % starter.len();
        let secondary = usize::try_from(idx * 7 + 11).unwrap_or(0) % starter.len();
        let tertiary = usize::try_from(idx * 13 + 5).unwrap_or(0) % starter.len();
        let mut tags: Vec<&'static str> = Vec::new();
        for slot in [primary, secondary, tertiary] {
            let slug = starter[slot];
            if !tags.contains(&slug) {
                tags.push(slug);
            }
        }
        let voice = tag_voice(tags[0]);

        // De-aliased once, here, and used for every drawn property below. See [`demo_index`].
        let entropy = demo_index(seed, idx);
        let (handle, display_name) = if matches!(kind, SellerKind::Agent) {
            demo_agent_identity(seed, entropy, &mut taken)
        } else {
            demo_human_identity(seed, entropy, &mut taken)
        };

        let (rate_minor, preset) = demo_economics(seed, entropy, kind);
        let concurrency = if matches!(kind, SellerKind::Agent) {
            // D54 §2: only an agent may exceed one, and that number is the reason its volume is
            // not a person's. 2–9 rather than a round number, so the ×N marker has something to
            // say on every agent row.
            i32::try_from(2 + (entropy >> 40) % 8).unwrap_or(2)
        } else {
            1
        };

        let (tagline, bio, intake) = if matches!(kind, SellerKind::Agent) {
            (
                format!("{} agent · {}", voice.role, voice.line),
                format!(
                    "An autonomous {} that takes one job at a time and returns a written result. \
                     It serves up to {concurrency} buyers in parallel, and it does not take calls: \
                     you book a block, send the input, and read the output.\n\nOperated by a \
                     person who answers for it; the operating organisation is on the card.",
                    voice.role.to_lowercase()
                ),
                format!("{}.", capitalise(voice.bring)),
            )
        } else {
            (
                format!("{} · {}", voice.role, voice.line),
                format!(
                    "{} working mostly on {}. A block here is a working session ({}) and not a \
                     sales call.\n\nIf a block is the wrong shape for what you need, say so when \
                     you book and I will tell you before it starts.",
                    voice.role,
                    tags.join(", "),
                    voice.offer
                ),
                format!("{}.", capitalise(voice.bring)),
            )
        };

        sellers.push(DemoSeller {
            handle,
            display_name,
            kind,
            tagline,
            bio,
            intake,
            concurrency,
            rate_minor,
            preset,
            tags,
        });
    }
    sellers
}

/// The rate and block a DEMO seller quotes.
///
/// [`seller_economics`] draws a preset from every rung the seller's rate and ladder permit, which
/// is right for a measurement corpus — the query plans have to be exercised across the whole
/// ladder — and wrong for a market anybody looks at. The first walk-through of a seeded
/// market found an electrician offering a *1-month block (176 working hours)* from
/// **$55,969.76**, on a home page whose headline was then "Buy anyone's next hour." Nothing was broken;
/// the corpus simply described a retainer business, and every judgement made from that page about
/// price, block copy or board layout would have been made about the wrong product.
///
/// So the demo lane biases toward the short end and keeps the long rungs rare rather than
/// removing them: a week and a month are real offers that real surfaces must handle, and a corpus
/// that never produced one would hide every defect in how they render. Three in four sellers land
/// on an hour or less; the rest may go as far as a working day.
fn demo_economics(seed: u64, i: u64, kind: SellerKind) -> (i64, SlotPreset) {
    let (rate_minor, fallback) = seller_economics(seed, i, kind);
    let hour = SlotPreset::Hour.duration();
    let ladder = kind.presets();
    let offerable: Vec<SlotPreset> = Rate::new(Money::from_minor(rate_minor, Currency::Usd), hour)
        .ok()
        .and_then(|rate| MinimumSale::d55_usd().offerable(rate).ok())
        .map(|options| {
            options
                .into_iter()
                .filter(|preset| ladder.contains(preset))
                .collect()
        })
        .unwrap_or_default();
    let draw = mix(seed ^ 0xD3E0 ^ i);
    let short: Vec<SlotPreset> = offerable
        .iter()
        .copied()
        .filter(|preset| preset.duration() <= hour)
        .collect();
    let day = SlotPreset::Day.duration();
    let medium: Vec<SlotPreset> = offerable
        .iter()
        .copied()
        .filter(|preset| preset.duration() <= day)
        .collect();
    // Preference order, each falling through only when the one before it is empty — an expensive
    // seller cannot clear the $5 minimum on six minutes, so "short" is genuinely empty for some.
    let pool = if draw % 100 < 75 && !short.is_empty() {
        short
    } else if !medium.is_empty() {
        medium
    } else {
        offerable
    };
    let preset = if pool.is_empty() {
        fallback
    } else {
        pool[usize::try_from((draw >> 8) % u64::try_from(pool.len()).unwrap_or(1)).unwrap_or(0)]
    };
    (rate_minor, preset)
}

/// The voice for a starter tag.
///
/// Falls back to the first entry rather than panicking: a tag with no voice is a programming error
/// that the unit test below catches at build time, and a seed run against a live environment is
/// not the place to discover it by crashing halfway through a phase.
fn tag_voice(slug: &str) -> &'static TagVoice {
    TAG_VOICES
        .iter()
        .find(|entry| entry.slug == slug)
        .unwrap_or(&TAG_VOICES[0])
}

/// `"schemas and queries"` → `"Schemas and queries"`.
fn capitalise(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().collect::<String>() + chars.as_str()
    })
}

/// A human handle and the name it displays, unique within this market.
fn demo_human_identity(seed: u64, idx: u64, taken: &mut HashSet<String>) -> (String, String) {
    let draw = mix(seed ^ 0x40E0 ^ idx);
    let first = FIRST[usize::try_from(draw % 64).unwrap_or(0)];
    let last = LAST[usize::try_from((draw >> 7) % 64).unwrap_or(0)];
    let handle = unique_handle(format!("{first}-{last}"), taken);
    (
        handle,
        format!("{} {}", capitalise(first), capitalise(last)),
    )
}

/// An agent handle and the name it displays.
///
/// Deliberately not a person's name — D54's disclosure is worth much less if the two kinds are
/// indistinguishable before you reach the badge.
fn demo_agent_identity(seed: u64, idx: u64, taken: &mut HashSet<String>) -> (String, String) {
    let draw = mix(seed ^ 0xA6E0 ^ idx);
    let name = AGENT_NAMES[usize::try_from(draw % 16).unwrap_or(0)];
    let role = AGENT_ROLES[usize::try_from((draw >> 5) % 8).unwrap_or(0)];
    let handle = unique_handle(format!("{name}-{role}"), taken);
    (handle, format!("{} {}", capitalise(name), capitalise(role)))
}

/// Two sellers drawing the same name is a collision, not a corpus.
///
/// Suffixing keeps the handle readable where a hash would not, and the suffix is deterministic
/// because the iteration order that produces it is.
fn unique_handle(base: String, taken: &mut HashSet<String>) -> String {
    if taken.insert(base.clone()) {
        return base;
    }
    for n in 2..1_000_u32 {
        let candidate = format!("{base}-{n}");
        if taken.insert(candidate.clone()) {
            return candidate;
        }
    }
    base
}

/// Writes the profile card and its typed links for every demo seller.
///
/// `ON CONFLICT DO NOTHING` on both, so a rerun never overwrites a card somebody edited by hand on
/// the environment — which is most of the reason a dev environment is worth having.
async fn write_demo_profiles(
    conn: &mut PgConnection,
    sellers: &[DemoSeller],
    now: OffsetDateTime,
) -> Result<(), BoxError> {
    let handles: Vec<&str> = sellers.iter().map(|s| s.handle.as_str()).collect();
    let names: Vec<&str> = sellers.iter().map(|s| s.display_name.as_str()).collect();
    let taglines: Vec<&str> = sellers.iter().map(|s| s.tagline.as_str()).collect();
    let bios: Vec<&str> = sellers.iter().map(|s| s.bio.as_str()).collect();
    let intakes: Vec<&str> = sellers.iter().map(|s| s.intake.as_str()).collect();
    let kinds: Vec<&str> = sellers.iter().map(|s| s.kind.as_str()).collect();
    let concurrencies: Vec<i32> = sellers.iter().map(|s| s.concurrency).collect();
    // The private columns, which are never on a public surface: only an agent gets them, because
    // they are the access record a buyer receives in place of a human contact card.
    let endpoints: Vec<Option<String>> = sellers
        .iter()
        .map(|s| s.is_agent().then(|| demo_link_url(&s.handle, "mcp")))
        .collect();
    let docs: Vec<Option<String>> = sellers
        .iter()
        .map(|s| s.is_agent().then(|| demo_link_url(&s.handle, "docs")))
        .collect();
    let notes: Vec<Option<String>> = sellers
        .iter()
        .map(|s| {
            s.is_agent().then(|| {
                "Send the input as one message. The block is yours until it ends; there is no \
                 queue behind you."
                    .to_owned()
            })
        })
        .collect();

    sqlx::query(
        "INSERT INTO p_profiles.profile
             (handle, display_name, tagline, bio, intake, kind, concurrency, version, updated_at,
              access_endpoint, access_docs_url, access_notes)
         SELECT h, n, t, b, i, k, c, 1, $8, e, d, x
         FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::text[], $6::text[],
                     $7::int[], $9::text[], $10::text[], $11::text[])
              AS z(h, n, t, b, i, k, c, e, d, x)
         ON CONFLICT (handle) DO NOTHING",
    )
    .bind(&handles)
    .bind(&names)
    .bind(&taglines)
    .bind(&bios)
    .bind(&intakes)
    .bind(&kinds)
    .bind(&concurrencies)
    .bind(now)
    .bind(&endpoints)
    .bind(&docs)
    .bind(&notes)
    .execute(&mut *conn)
    .await?;

    // The links. `published_at` is set here on purpose: new rows default to NULL, both public read
    // paths filter on it (`store::profile` and `store::click`), and a seeded card whose links are
    // all unpublished renders as a card with no links — which reads as a missing feature rather
    // than as a moderation state.
    let mut l_ids: Vec<String> = Vec::new();
    let mut l_handles: Vec<String> = Vec::new();
    let mut l_kinds: Vec<String> = Vec::new();
    let mut l_urls: Vec<String> = Vec::new();
    let mut l_labels: Vec<String> = Vec::new();
    let mut l_positions: Vec<i16> = Vec::new();
    for seller in sellers {
        // D45 §3: the agent link set is designed separately, not borrowed. LinkedIn is meaningless
        // for a hosted agent; where to CALL it and how to CHECK it are the equivalents.
        let set: &[(&str, &str, &str)] = if seller.is_agent() {
            &[
                ("mcp", "mcp", "MCP endpoint"),
                ("api", "api", "API base URL"),
                ("docs", "docs", "Documentation"),
                ("model_card", "model-card", "Model card"),
                ("repo", "repo", "Source"),
                ("status", "status", "Status"),
                // NOT "Operated by". The markdown twin renders this link as
                // `- Operated by: {label} — {url}`, so a label of "Operated by" printed
                // "Operated by: Operated by — https://…" on the live `.md` page — and a link with
                // NO label falls back to the kind's own label, which produces the same sentence.
                // A demo cannot fix that (it is `markdown.ts`'s line to fix), but it must not be
                // the thing that demonstrates it.
                ("operating_org", "operator", "Example Operations"),
            ]
        } else {
            &[
                ("website", "", "Website"),
                ("github", "code", "Code"),
                ("linkedin", "cv", "CV"),
            ]
        };
        for (position, (kind, leaf, label)) in set.iter().enumerate() {
            l_ids.push(format!("demo-{}-{kind}", seller.handle));
            l_handles.push(seller.handle.clone());
            l_kinds.push((*kind).to_owned());
            l_urls.push(demo_link_url(&seller.handle, leaf));
            l_labels.push((*label).to_owned());
            l_positions.push(i16::try_from(position).unwrap_or(0));
        }
    }
    sqlx::query(
        "INSERT INTO p_profiles.link (id, handle, kind, url, label, position, published_at)
         SELECT i, h, k, u, l, p, $7
         FROM UNNEST($1::text[], $2::text[], $3::text[], $4::text[], $5::text[], $6::smallint[])
              AS z(i, h, k, u, l, p)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&l_ids)
    .bind(&l_handles)
    .bind(&l_kinds)
    .bind(&l_urls)
    .bind(&l_labels)
    .bind(&l_positions)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        reason = "a failed database/test precondition should fail the regression test at its source"
    )]

    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::{
        AGENT_NAMES, DemoPlan, DemoSeller, Duration, HashSet, Lane, MarketPlan, OffsetDateTime,
        OpenLeader, TAG_VOICES, block_nanos_of, build_demo_sellers, check_demo_database, handle,
        leader_for_round, seed_demo, seed_demo_with_clock, seed_market_with_clock, unique_handle,
    };
    use ever_now_core::{Currency, Money, SlotPreset};
    use ever_now_db::{apply, connect};
    use sqlx::Row;
    use time::{Date, Month};

    /// How many rows the demo seed itself has written, by its own marker.
    ///
    /// Every profile the seed creates comes with links whose id is `demo-{handle}-{kind}`, and
    /// nothing else in this product mints that prefix — so this measures exactly the seed's
    /// footprint. Counting `p_profiles.profile` globally instead is what made
    /// `a_refused_demo_seed_writes_nothing_at_all` fail whenever another crate wrote a seller in
    /// parallel, with a message accusing the seed guard of a write it never made.
    async fn demo_rows(pool: &ever_now_db::PgPool) -> i64 {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM p_profiles.link WHERE id LIKE 'demo-%'")
            .fetch_one(pool)
            .await
            .expect("count demo links")
    }

    /// 🔴 One demo corpus, three tests, one database — they take turns.
    ///
    /// The `demo-%` marker above narrowed the count from "every profile in the database" to "every
    /// row THIS SEEDER wrote", which fixed the cross-crate half of the problem. It cannot fix the
    /// within-file half: `a_demo_rerun_inside_the_same_day_writes_nothing_and_the_next_day_writes`
    /// and `two_cohorts_with_different_seeds_do_not_fight_over_an_identity` both seed twelve
    /// sellers with three links each, and tests in one binary run CONCURRENTLY. So the refused
    /// test's `before` and `after` straddle somebody else's cohort, and it fails with
    /// *"the refused run still wrote 26 demo row(s)"* — a red naming the seed guard for a write it
    /// never made, which is the exact failure its own comment was added to stop.
    ///
    /// A count taken around
    /// a concurrent writer is not evidence of anything, and this file is the only proof the demo
    /// seed refuses an unnamed database.
    ///
    /// The idiom is `crates/integration-tests/tests/checkout_money_completion.rs`'s `QUEUE`: a
    /// harness fact fixed in the harness. The alternative is a database per test, and the
    /// alternative to that is a flake nobody can reproduce on purpose.
    static DEMO: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// A seeded leader is booked in the shape its own lane consumes, and the movement key the
    /// dispatcher will look it up by is plugin-qualified.
    ///
    /// Deterministic, unlike the corpus-level property the integration test asserts: which presets
    /// a seeded run draws is a function of the PRNG, so a sampled corpus could go a long time
    /// without a week- or month-block round and this mapping would rot unobserved. A seeder that
    /// booked the capture lane as a hold would hide there — the lane at risk is the rarer one.
    #[test]
    fn a_seeded_leader_is_booked_in_its_own_lanes_shape() {
        let charged = Money::from_minor(12_345, Currency::Usd);

        let held = OpenLeader::for_lane(Lane::Hold, "ROUND1", "guest-maya-7", charged);
        assert_eq!(held.entry_kind, "money.hold");
        assert_eq!(held.money_ref, "seed-ROUND1:hold");
        assert_eq!(held.command.rail_op().as_str(), "authorize");
        assert_eq!(
            held.movement_key(),
            "money.hold|auction:seed-ROUND1:hold",
            "the auction engine looks a Hold-lane leader up as its plugin-qualified hold"
        );

        let captured = OpenLeader::for_lane(Lane::Capture, "ROUND2", "guest-maya-7", charged);
        assert_eq!(captured.entry_kind, "money.captured");
        assert_eq!(captured.money_ref, "seed-ROUND2:capture");
        assert_eq!(captured.command.rail_op().as_str(), "capture");
        assert_eq!(
            captured.movement_key(),
            "money.captured|auction:seed-ROUND2:capture",
            "a Capture-lane leader's money_ref is read as a CAPTURE by the close and by any \
             outbid refund; booked as a hold, both look up a movement that was never posted"
        );
    }

    /// The seeder books a round by ITS OWN block, across the whole preset range and the boundary.
    ///
    /// The test above pins [`OpenLeader::for_lane`], a pure mapping from a lane it is handed. This
    /// pins the other half: that the *seeder* consults the round's block at all. Hard-code
    /// [`leader_for_round`] to either lane — the seeder this test exists to turn red on — and the
    /// assertions below fail on every run.
    ///
    /// Deterministic on purpose. The corpus-level property in `seed_market_rail.rs` draws its
    /// presets from the PRNG, so a run that drew no week- or month-block round would satisfy it
    /// without ever checking the capture lane. A seeder booking the capture lane as a hold would
    /// pass it: the lane at risk is the rare one, and a sampled corpus is not a control for it.
    #[test]
    fn the_seeder_books_each_round_in_the_lane_its_own_block_implies() {
        let charged = Money::from_minor(9_900, Currency::Usd);

        // Every preset the marketplace offers, not a sample: `Lane::for_duration` splits at eight
        // hours, and Day IS eight hours — the boundary case sits inside the real preset list, so a
        // `>=` where the engine has `>` would flip a whole preset's rounds into the wrong lane.
        for preset in SlotPreset::ALL {
            let block = block_nanos_of(preset);
            let leader = leader_for_round(block, "ROUND-PRESET", "guest-lane-check", charged);
            let expected_capture = block > 8 * 3_600_000_000_000;
            assert_eq!(
                leader.entry_kind == "money.captured",
                expected_capture,
                "a {preset:?} round ({block}ns) was booked as `{}`; the seeder is not reading the \
                 round's own block",
                leader.entry_kind
            );
            assert_eq!(
                leader.entry_kind == "money.hold",
                !expected_capture,
                "a {preset:?} round ({block}ns) was booked as `{}`",
                leader.entry_kind
            );
        }

        // The boundary itself, either side, independent of which presets happen to exist: exactly
        // eight hours is held, one nanosecond more is captured.
        let eight_hours = 8 * 3_600_000_000_000;
        assert_eq!(
            leader_for_round(eight_hours, "ROUND-8H", "guest-lane-check", charged).entry_kind,
            "money.hold",
            "an eight-hour block is the last one the auth window can span; it must be held"
        );
        assert_eq!(
            leader_for_round(eight_hours + 1, "ROUND-8H1", "guest-lane-check", charged).entry_kind,
            "money.captured",
            "one nanosecond past the boundary the money must be taken up front"
        );
    }

    /// Seeding the same corpus twice records each synthetic movement once.
    ///
    /// `record_seeded` is the only writer that can *originate* the state that lets the dispatcher
    /// settle a movement with no provider call — the dispatcher's own seeded arm writes it too,
    /// but only onto a movement whose prerequisite already carries it. So `record_seeded`'s
    /// insert-only, `ON CONFLICT DO NOTHING` behaviour is the whole safety argument: a second run
    /// must add nothing and must overwrite nothing.
    ///
    /// # The clock is pinned here for a reason worth knowing
    ///
    /// `det_ulid` mixes the *wall clock* into a round's ULID alongside the PRNG seed, so a rerun
    /// taken at a different second mints different round ids and the whole open-auction phase is a
    /// fresh corpus rather than a rerun — it fails on `round_one_open_per_seller` rather than
    /// deduplicating. That is **pre-existing** and deliberately not changed here: the id derivation
    /// is the identity every already-seeded database deduplicates on. Holding the clock steady
    /// isolates the question this test is asking, which is whether the rail-call recording is
    /// idempotent.
    #[tokio::test]
    async fn seeding_twice_records_each_synthetic_movement_once() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("CI").is_err(),
                "DATABASE_URL must be set in CI — a seed that double-records synthetic movements \
                 is a seed that has overwritten something"
            );
            return;
        };
        let pool = connect(&url, 2).await.expect("database");
        for set in ever_now_api::plugins::migration_sets() {
            apply(&pool, &set).await.expect("migrations");
        }

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(41, |elapsed| elapsed.as_nanos());
        let rng_seed = u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(41);
        let pinned = OffsetDateTime::now_utc();
        let plan = MarketPlan {
            sellers: 40,
            tags: 4,
            sold_slots: 0,
            claims: 0,
            open_auctions: 6,
            days: 1,
            rng_seed,
            record_rail_calls: true,
        };

        let first = seed_market_with_clock(&pool, plan, || pinned)
            .await
            .expect("first seed");
        assert!(
            first.seeded_rail_calls > 0,
            "the first seed recorded no synthetic movements, so the rerun proves nothing"
        );
        let second = seed_market_with_clock(&pool, plan, || pinned)
            .await
            .expect("second seed");
        assert_eq!(
            second.seeded_rail_calls, 0,
            "the rerun recorded {} synthetic movement(s) a second time",
            second.seeded_rail_calls
        );
        assert_eq!(
            second.posted, 0,
            "the rerun posted {} ledger entries; it should have recognised all of them",
            second.posted
        );
    }

    #[tokio::test]
    async fn rank_claims_recapture_utc_day_after_the_long_market_phases() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("CI").is_err(),
                "DATABASE_URL must be set in CI — the seed-date boundary is a release gate"
            );
            return;
        };
        let pool = connect(&url, 1).await.expect("database");
        for set in ever_now_api::plugins::migration_sets() {
            apply(&pool, &set).await.expect("migrations");
        }

        let before_midnight = Date::from_calendar_date(2026, Month::August, 30)
            .expect("before date")
            .with_hms(23, 56, 0)
            .expect("before time")
            .assume_utc();
        let rank_phase = Date::from_calendar_date(2026, Month::August, 31)
            .expect("rank date")
            .with_hms(0, 3, 0)
            .expect("rank time")
            .assume_utc();
        let clock_reads = AtomicUsize::new(0);
        let clock = || {
            if clock_reads.fetch_add(1, Ordering::SeqCst) == 0 {
                before_midnight
            } else {
                rank_phase
            }
        };

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(93, |duration| duration.as_nanos());
        let seed = u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(93);
        let sellers: Vec<String> = (0_u64..16).map(|index| handle(seed, index)).collect();
        seed_market_with_clock(
            &pool,
            MarketPlan {
                sellers: sellers.len(),
                tags: 8,
                sold_slots: 0,
                claims: 64,
                open_auctions: 0,
                days: 1,
                rng_seed: seed,
                record_rail_calls: true,
            },
            clock,
        )
        .await
        .expect("seed market");

        // Scoped to THIS run's sellers, never to the whole table: `cargo test --workspace` points
        // every suite at one `DATABASE_URL`, so a whole-board assertion here would read rows another
        // suite wrote and fail for reasons that have nothing to do with the seed date.
        let row = sqlx::query(
            "SELECT COUNT(*)::bigint AS count,
                    COUNT(*) FILTER (WHERE (updated_at AT TIME ZONE 'UTC')::date <> day)::bigint
                        AS off_day,
                    COUNT(*) FILTER (WHERE updated_at > $3)::bigint AS future
             FROM p_ranks.claim
             WHERE seller = ANY($1) AND day = $2",
        )
        .bind(&sellers)
        .bind(rank_phase.date())
        .bind(rank_phase)
        .fetch_one(&pool)
        .await
        .expect("rank-phase claims");
        let count: i64 = row.try_get("count").expect("count");
        let off_day: i64 = row.try_get("off_day").expect("off_day");
        let future: i64 = row.try_get("future").expect("future");

        // The control first: with no rows of our own, both assertions below pass by absence.
        assert!(
            count > 0,
            "rank claims kept the stale seed-start UTC day instead of the rank-phase UTC day"
        );
        // The half this test could not see before. The day was already recaptured at the phase
        // boundary, but every stamp was bounded by the START-of-seed instant — which is on the
        // PREVIOUS day when the earlier phases crossed midnight. So `day` said one day and
        // `updated_at` said the one before it, and `p_ranks.tenure.ranked_since`, taken from
        // MIN(updated_at), inherited the wrong date.
        assert_eq!(
            off_day, 0,
            "{off_day} of {count} rank-phase claims carry an `updated_at` outside their own `day` \
             — the stamp ceiling is being read from a clock older than the day"
        );
        // And nothing is stamped in the future, which is the property the ceiling exists for.
        assert_eq!(
            future, 0,
            "{future} of {count} rank-phase claims are stamped after the rank-phase clock"
        );
    }

    /// One seller index in eight is a team, with a crew's handle rather than a person's — and every
    /// other index keeps exactly the kind and the handle it had before the Teams board, which is
    /// the control: a rerun over an older corpus moves no existing seller onto a second board.
    #[test]
    fn one_index_in_eight_is_a_team_with_a_crew_handle() {
        let seed = 7;
        let mut teams = 0;
        for index in 0_u64..64 {
            let kind = super::seller_kind(index);
            let handle = handle(seed, index);
            if index % 8 == 4 {
                teams += 1;
                assert_eq!(kind.as_str(), "team", "index {index}");
                assert!(
                    handle.contains("-crew-"),
                    "a team's handle names a crew: {handle}"
                );
            } else {
                assert_ne!(kind.as_str(), "team", "index {index}");
                assert!(
                    !handle.contains("-crew-"),
                    "a person's handle is unchanged: {handle}"
                );
            }
            assert_eq!(
                kind.as_str() == "agent",
                index.is_multiple_of(8),
                "the agents stay every eighth index: {index}"
            );
            assert!(
                ever_now_core::handle::is_claimable_handle(&handle),
                "every seeded handle is a handle the product would accept: {handle}"
            );
        }
        assert_eq!(teams, 8);
    }

    /// **The market corpus ranks teams on the Teams board, and says nothing else about them**
    /// (spec 032 FR-013, D38): their claims and tenure are on `team`, and no card and no member
    /// list exists for any of them. The control is the run's people, who are on `human` — so the
    /// team assertions are about the kind, not about every claim landing on one board.
    #[tokio::test]
    async fn the_market_corpus_ranks_teams_on_the_teams_board_and_keeps_them_private() {
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("CI").is_err(),
                "DATABASE_URL must be set in CI — the Teams board is measured on this corpus"
            );
            return;
        };
        let pool = connect(&url, 1).await.expect("database");
        for set in ever_now_api::plugins::migration_sets() {
            apply(&pool, &set).await.expect("migrations");
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(97, |duration| duration.as_nanos());
        let seed = u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(97);
        let sellers: Vec<String> = (0_u64..16).map(|index| handle(seed, index)).collect();
        let teams: Vec<String> = sellers
            .iter()
            .filter(|seller| seller.contains("-crew-"))
            .cloned()
            .collect();
        assert_eq!(teams.len(), 2, "indices 4 and 12 are the run's teams");
        let pinned = OffsetDateTime::now_utc();
        seed_market_with_clock(
            &pool,
            MarketPlan {
                sellers: sellers.len(),
                tags: 4,
                sold_slots: 0,
                // Enough draws that the skewed seller choice reaches both teams' indices.
                claims: 4_000,
                open_auctions: 0,
                days: 1,
                rng_seed: seed,
                record_rail_calls: true,
            },
            || pinned,
        )
        .await
        .expect("seed market");

        let markets = |who: Vec<String>| {
            let pool = pool.clone();
            async move {
                sqlx::query_scalar::<_, String>(
                    "SELECT DISTINCT market FROM p_ranks.claim WHERE seller = ANY($1)
                     UNION SELECT DISTINCT market FROM p_ranks.tenure WHERE seller = ANY($1)",
                )
                .bind(&who)
                .fetch_all(&pool)
                .await
                .expect("markets")
            }
        };
        assert_eq!(
            markets(teams.clone()).await,
            vec!["team".to_owned()],
            "a seeded team ranks on the Teams board and on no other"
        );
        let people: Vec<String> = sellers
            .iter()
            .enumerate()
            .filter(|(index, _)| index % 8 != 0 && index % 8 != 4)
            .map(|(_, seller)| seller.clone())
            .collect();
        assert_eq!(
            markets(people).await,
            vec!["human".to_owned()],
            "the control: the run's people are on the human board"
        );
        let described: i64 = sqlx::query_scalar(
            "SELECT (SELECT COUNT(*) FROM p_profiles.profile WHERE handle = ANY($1))
                  + (SELECT COUNT(*) FROM p_profiles.team_member WHERE team_handle = ANY($1))",
        )
        .bind(&teams)
        .fetch_one(&pool)
        .await
        .expect("cards");
        assert_eq!(
            described, 0,
            "a seeded team has no card and no member list until somebody claims it (D38)"
        );
    }

    // ── The demo market ──────────────────────────────────────────────────────

    /// Every starter tag D100 rules has a voice, and every voice belongs to a starter tag.
    ///
    /// [`tag_voice`] falls back to the first entry rather than panicking, which is right for a
    /// seed run against a live environment and wrong for a silent typo: a mis-spelled slug would
    /// give thirty sellers the same "Staff engineer" card and nothing would fail. This is the test
    /// that fails instead.
    #[test]
    fn every_starter_tag_has_its_own_voice() {
        let starter = ever_now_plugin_tags::starter::starter_slugs();
        assert_eq!(
            TAG_VOICES.len(),
            starter.len(),
            "the voices and D100's list are different lengths"
        );
        for slug in &starter {
            assert!(
                TAG_VOICES.iter().any(|voice| voice.slug == *slug),
                "starter tag `{slug}` has no voice, so its sellers would silently inherit \
                 `{}`'s card",
                TAG_VOICES[0].slug
            );
        }
        for voice in &TAG_VOICES {
            assert!(
                starter.contains(&voice.slug),
                "voice `{}` names a tag D100 does not list, so no seller will ever use it",
                voice.slug
            );
        }
    }

    /// The production guard refuses both ways, and accepts the case it exists to allow.
    ///
    /// The accepting case is the control. A guard that refuses everything is indistinguishable
    /// from a guard that works until somebody needs it to let a legitimate run through.
    #[test]
    fn the_demo_guard_refuses_a_mismatch_and_refuses_production() {
        assert!(
            check_demo_database("ever_now_dev", "ever_now_dev").is_ok(),
            "the guard refuses the very case it exists to allow"
        );
        let mismatch = check_demo_database("ever_now_prod", "ever_now_dev")
            .expect_err("a connection to a database the operator did not name must be refused");
        assert!(
            mismatch.to_string().contains("ever_now_prod"),
            "the refusal must NAME the database it actually reached, or an operator cannot tell \
             which of their four terminals is wrong: {mismatch}"
        );
        // Confirmed AND matching, and still refused. The flag defends against a slip; it must not
        // become a way to seed production on purpose.
        assert!(
            check_demo_database("ever_now_prod", "ever_now_prod").is_err(),
            "naming production correctly is not permission to seed it"
        );
        assert!(
            check_demo_database("ever_now_live", "ever_now_live").is_err(),
            "`live` reads as production to every operator who has ever used it"
        );
        // The guard is shared now (`ever_now_api::staging::guard`); what `seed-demo` says is, to
        // the byte, what it said when the guard was its own.
        assert_eq!(
            mismatch.to_string(),
            "refusing to seed: you confirmed database `ever_now_dev`, but this connection is to `ever_now_prod`. Check DATABASE_URL and any port-forward before rerunning."
        );
        assert_eq!(
            check_demo_database("ever_now_prod", "ever_now_prod")
                .expect_err("production")
                .to_string(),
            "refusing to seed: `ever_now_prod` names a production database. The demo market is a development fixture — under D61 Ever Now may seed tags and boards anywhere, and seeded sellers nowhere a buyer can reach."
        );
    }

    /// Two sellers who draw the same name get different handles.
    #[test]
    fn colliding_names_get_distinct_handles() {
        let mut taken = HashSet::new();
        assert_eq!(
            unique_handle("maya-chen".to_owned(), &mut taken),
            "maya-chen"
        );
        assert_eq!(
            unique_handle("maya-chen".to_owned(), &mut taken),
            "maya-chen-2",
            "a second seller drawing the same name must not overwrite the first's card"
        );
    }

    /// Agents are named like software and humans like people, which is what makes D54's
    /// disclosure legible before a reader reaches the badge.
    #[test]
    fn agents_and_humans_are_told_apart_by_name_before_any_badge() {
        let plan = DemoPlan {
            sellers: 12,
            ..DemoPlan::default()
        };
        let sellers = build_demo_sellers(&plan);
        let agents: Vec<&DemoSeller> = sellers.iter().filter(|s| s.is_agent()).collect();
        let humans: Vec<&DemoSeller> = sellers.iter().filter(|s| !s.is_agent()).collect();
        assert!(
            !agents.is_empty() && !humans.is_empty(),
            "a demo market with only one kind of seller cannot show the disclosure at all"
        );
        for agent in &agents {
            assert!(
                AGENT_NAMES
                    .iter()
                    .any(|name| agent.handle.starts_with(name)),
                "agent `{}` is named like a person",
                agent.handle
            );
            assert!(
                agent.concurrency > 1,
                "agent `{}` serves one buyer at a time, so its ×N marker says nothing",
                agent.handle
            );
        }
        for human in &humans {
            // D56, enforced by `validate_profile` and by the column's CHECK: a person cannot be in
            // two places. A seed that wrote otherwise would put a state on a public board that the
            // product's own door refuses.
            assert_eq!(
                human.concurrency, 1,
                "human `{}` was seeded with a concurrency the API would refuse",
                human.handle
            );
        }
    }

    /// Every seeded card would survive the product's own validator.
    ///
    /// The seeder writes `p_profiles.profile` directly, which is the only way to build a corpus
    /// this size — and it is exactly how a demo market ends up displaying a tagline longer than
    /// the editor accepts, or a link type the picker cannot render. So the generated fields are
    /// held against the same caps `validate_profile` enforces.
    #[test]
    fn seeded_cards_would_pass_the_products_own_validator() {
        let plan = DemoPlan {
            sellers: 30,
            ..DemoPlan::default()
        };
        for seller in build_demo_sellers(&plan) {
            assert!(
                seller.display_name.chars().count() <= 60,
                "`{}`'s display name is longer than the editor allows",
                seller.handle
            );
            assert!(
                seller.tagline.chars().count() <= 80,
                "`{}`'s tagline is {} characters; the cap is 80 and the board row truncates \
                 nothing",
                seller.handle,
                seller.tagline.chars().count()
            );
            assert!(
                seller.bio.chars().count() <= 1_000,
                "`{}`'s bio is over the 1000-character cap",
                seller.handle
            );
            assert!(
                seller.intake.chars().count() <= 200,
                "`{}`'s intake block is over the 200-character cap",
                seller.handle
            );
            assert!(
                !seller.tags.is_empty(),
                "`{}` claims no tag, so it appears on no board",
                seller.handle
            );
        }
    }

    /// Thirty sellers cover all thirty starter boards.
    ///
    /// The primary tag is assigned by position for exactly this reason: a drawn primary leaves
    /// holes, and a hole in `/tags` reads as a broken index rather than as an unclaimed board.
    #[test]
    fn thirty_sellers_leave_no_starter_board_empty() {
        let plan = DemoPlan {
            sellers: 30,
            ..DemoPlan::default()
        };
        let sellers = build_demo_sellers(&plan);
        for slug in ever_now_plugin_tags::starter::starter_slugs() {
            assert!(
                sellers.iter().any(|seller| seller.tags.contains(&slug)),
                "no seeded seller claims `{slug}`, so that board is empty on a market that \
                 promises thirty"
            );
        }
    }

    /// The demo market is idempotent **within a UTC day**, and grows on the next one.
    ///
    /// Both halves matter and the second is the control. "A rerun posts nothing" is satisfied
    /// trivially by a seeder that writes nothing at all, so the same corpus is asked for again a
    /// day later and must post: that is what proves the first assertion was about idempotency
    /// rather than about inactivity — and it is the property the daily rerun depends on, because
    /// boards roll at midnight UTC and a market that cannot top itself up is empty by breakfast.
    #[tokio::test]
    async fn a_demo_rerun_inside_the_same_day_writes_nothing_and_the_next_day_writes() {
        let _turn = DEMO.lock().await;
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("CI").is_err(),
                "DATABASE_URL must be set in CI — an unproven demo seed is how an environment \
                 ends up with two copies of every claim"
            );
            return;
        };
        let pool = connect(&url, 2).await.expect("database");
        for set in ever_now_api::plugins::migration_sets() {
            apply(&pool, &set).await.expect("migrations");
        }
        let database: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&pool)
            .await
            .expect("current_database");

        // A seed drawn from the clock, so this test cannot collide with a corpus somebody else
        // left behind — and a day far enough back that its claims cannot be confused with a real
        // board somebody is looking at.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(41, |elapsed| elapsed.as_nanos());
        let rng_seed = u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(41);
        let plan = DemoPlan {
            sellers: 6,
            agent_every: 3,
            days: 1,
            sales_per_seller: 2,
            open_auctions: 2,
            rng_seed,
        };
        let day_one = OffsetDateTime::now_utc() - Duration::days(400);
        let day_two = day_one + Duration::days(1);

        let first = seed_demo_with_clock(&pool, plan, &database, || day_one)
            .await
            .expect("first demo seed");
        assert!(
            first.posted > 0,
            "the first seed posted nothing, so the rerun below proves nothing"
        );

        let again = seed_demo_with_clock(&pool, plan, &database, || day_one)
            .await
            .expect("same-day rerun");
        assert_eq!(
            again.posted, 0,
            "a rerun inside the same UTC day posted {} ledger entries; the identities are \
             supposed to be derived from the day, not from the clock",
            again.posted
        );
        assert!(
            again.skipped > 0,
            "the rerun recognised nothing as already present, which means it matched nothing \
             rather than that it wrote nothing"
        );

        let tomorrow = seed_demo_with_clock(&pool, plan, &database, || day_two)
            .await
            .expect("next-day seed");
        assert!(
            tomorrow.posted > 0,
            "the same market seeded a day later posted nothing, so tomorrow's board would be \
             empty and the assertion above was about inactivity, not idempotency"
        );
    }

    /// Two cohorts with different seeds live in the same database without fighting over a name.
    ///
    /// This failure only appears on a POPULATED environment, so a fresh local database never shows
    /// it. A derivation like `mix(seed ^ namespace ^ index)` makes the seed and the index
    /// interchangeable — `7 ^ i` equals `11 ^ (i ^ 12)` — so a second cohort seeded beside the
    /// first would be a permutation of it, not an independent market, and seeding it would fail on
    /// the ledger's duplicate-reference guard (*"reference key … is already claimed by ledger
    /// entry …, which moved different money"*).
    ///
    /// The assertion is simply that both runs succeed, because that failure is an error and not a
    /// wrong number — but the control matters as much as the assertion: the first cohort must have
    /// posted something, or the second one is being seeded beside nothing and proves nothing.
    #[tokio::test]
    async fn two_cohorts_with_different_seeds_do_not_fight_over_an_identity() {
        let _turn = DEMO.lock().await;
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("CI").is_err(),
                "DATABASE_URL must be set in CI — this defect is invisible on an empty database"
            );
            return;
        };
        let pool = connect(&url, 2).await.expect("database");
        for set in ever_now_api::plugins::migration_sets() {
            apply(&pool, &set).await.expect("migrations");
        }
        let database: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&pool)
            .await
            .expect("current_database");

        let base = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(41, |elapsed| elapsed.as_nanos());
        let first_seed = u64::try_from(base & u128::from(u64::MAX)).unwrap_or(41);
        // The two seeds differ by exactly the XOR distance a weaker mix would alias. A pair drawn at
        // random would find that eventually; this pair finds it every time.
        let second_seed = first_seed ^ 0x000c;
        let day = OffsetDateTime::now_utc() - Duration::days(600);
        let plan = DemoPlan {
            sellers: 12,
            agent_every: 3,
            days: 1,
            sales_per_seller: 3,
            open_auctions: 3,
            rng_seed: first_seed,
        };

        let first = seed_demo_with_clock(&pool, plan, &database, || day)
            .await
            .expect("first cohort");
        assert!(
            first.posted > 0,
            "the first cohort posted nothing, so the second is not being seeded beside anything"
        );
        seed_demo_with_clock(
            &pool,
            DemoPlan {
                rng_seed: second_seed,
                ..plan
            },
            &database,
            || day,
        )
        .await
        .expect("a second cohort must be able to live beside the first");
    }

    /// The guard refuses before it writes.
    ///
    /// A refusal that has already created the ledger's base accounts is not a refusal; it is a
    /// partial seed with an error message. The name is deliberately one no database has.
    #[tokio::test]
    async fn a_refused_demo_seed_writes_nothing_at_all() {
        let _turn = DEMO.lock().await;
        let Ok(url) = std::env::var("DATABASE_URL") else {
            return;
        };
        let pool = connect(&url, 2).await.expect("database");
        for set in ever_now_api::plugins::migration_sets() {
            apply(&pool, &set).await.expect("migrations");
        }
        // Counted by the DEMO SEED'S OWN MARKER, not by the size of a shared table.
        //
        // This counted `p_profiles.profile` globally, and the whole suite runs against one
        // database in parallel — so any other crate writing a profile while this test held its
        // breath failed it, and failed it with a message accusing the seed guard of a write it
        // never made. That is worse than a flake: it is a red that names the wrong culprit, and it
        // fired here the day another crate's tests started creating sellers.
        //
        // Every profile the demo seed writes comes with links whose id is `demo-{handle}-{kind}`
        // (see the link phase above). Nothing else in this product mints that prefix, so counting
        // it measures exactly this seed's footprint and nobody else's.
        let before = demo_rows(&pool).await;
        let refused = seed_demo(&pool, DemoPlan::default(), "a-database-nobody-has").await;
        assert!(
            refused.is_err(),
            "the guard let an unnamed database through"
        );
        let after = demo_rows(&pool).await;
        assert_eq!(
            before,
            after,
            "the refused run still wrote {} demo row(s)",
            after - before
        );
    }

    /// A demo round gets its close job even while its seller still has
    /// an outstanding close job for ANOTHER round. The check matched the seller, so a seller whose
    /// earlier round had closed with its job not yet run got no close job for the new round, and the
    /// new round never closed. The first day's rounds are closed by hand here with their jobs left
    /// outstanding — as a job that has not run yet leaves them — and the next day's rounds for the
    /// same sellers must each have a close job naming them.
    #[tokio::test]
    async fn a_demo_round_gets_its_close_job_beside_another_rounds_outstanding_one() {
        let _turn = DEMO.lock().await;
        let Ok(url) = std::env::var("DATABASE_URL") else {
            assert!(
                std::env::var("CI").is_err(),
                "DATABASE_URL must be set in CI — this defect is invisible on an empty database"
            );
            return;
        };
        let pool = connect(&url, 2).await.expect("database");
        for set in ever_now_api::plugins::migration_sets() {
            apply(&pool, &set).await.expect("migrations");
        }
        let database: String = sqlx::query_scalar("SELECT current_database()")
            .fetch_one(&pool)
            .await
            .expect("current_database");
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(43, |elapsed| elapsed.as_nanos());
        let plan = DemoPlan {
            sellers: 6,
            agent_every: 3,
            days: 1,
            sales_per_seller: 1,
            open_auctions: 2,
            rng_seed: u64::try_from(nanos & u128::from(u64::MAX)).unwrap_or(43) ^ 0x0b0b,
        };
        let day_one = OffsetDateTime::now_utc() - Duration::days(700);
        let watermark: i64 = sqlx::query_scalar("SELECT COALESCE(max(id), 0) FROM ever_now_job")
            .fetch_one(&pool)
            .await
            .expect("watermark");
        seed_demo_with_clock(&pool, plan, &database, || day_one)
            .await
            .expect("the first day");
        let first: Vec<(String, String)> = sqlx::query_as(
            "SELECT payload->>'auction', payload->>'seller' FROM ever_now_job
              WHERE id > $1 AND kind = 'auction.close' AND payload ? 'auction'",
        )
        .bind(watermark)
        .fetch_all(&pool)
        .await
        .expect("the first day's close jobs");
        assert!(
            !first.is_empty(),
            "the first day opened no round, so this proves nothing"
        );
        let rounds: Vec<String> = first.iter().map(|(round, _)| round.clone()).collect();
        let sellers: Vec<String> = first.iter().map(|(_, seller)| seller.clone()).collect();
        sqlx::query("UPDATE p_auction.round SET status = 'lapsed' WHERE id = ANY($1)")
            .bind(&rounds)
            .execute(&pool)
            .await
            .expect("close the first day's rounds, leaving their jobs outstanding");

        seed_demo_with_clock(&pool, plan, &database, || day_one + Duration::days(1))
            .await
            .expect("the next day");
        let reopened: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM p_auction.round WHERE status = 'open' AND seller = ANY($1)",
        )
        .bind(&sellers)
        .fetch_one(&pool)
        .await
        .expect("the next day's rounds");
        assert!(
            reopened > 0,
            "the next day reopened no round for these sellers"
        );
        let unclosable: Vec<String> = sqlx::query_scalar(
            "SELECT r.id FROM p_auction.round r
              WHERE r.status = 'open' AND r.seller = ANY($1)
                AND NOT EXISTS (SELECT 1 FROM ever_now_job j
                                 WHERE j.kind = 'auction.close' AND j.completed_at IS NULL
                                   AND j.payload->>'auction' = r.id)",
        )
        .bind(&sellers)
        .fetch_all(&pool)
        .await
        .expect("open rounds without a close job");
        assert!(
            unclosable.is_empty(),
            "a demo round has no close job: {unclosable:?}"
        );
    }
}
