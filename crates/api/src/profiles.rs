// SPDX-License-Identifier: Apache-2.0
//! The identity card's HTTP lanes: the public read, the owner's editor, and the click-through.
//!
//! Three audiences, three contracts:
//!  - `GET /v1/profiles/{handle}` — anyone; the card as the public page renders it. No click
//!    counts here: what a link earned is the seller's number, not the visitor's.
//!  - `PUT /v1/my/profile` — the session's own card only, like everything under `/v1/my`.
//!    "Whose" comes from the session, never from the body.
//!  - `GET /out/{id}` — the click-through: count, then 302 to the destination. `no-store`,
//!    because a cached redirect is a click that never counts and a stale destination after
//!    an edit.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, HeaderName, Method, StatusCode, header},
    response::IntoResponse,
};
use ever_now_core::Money;
use ever_now_moderation_api::Surface;
use ever_now_plugin_auction::fixed::{self, BillingMode};
use ever_now_plugin_auction::operator::StartRule;
use ever_now_plugin_auction::service::{StatedStart, stated_start};
use ever_now_plugin_moderation_ai::store::NewSubmission;
use ever_now_plugin_profiles::{
    store::{self, ClickCounts, LinkRow, NewLink, ProfileRow},
    verify,
};
use ever_now_plugin_trials::TrialPolicy;
use serde::Deserialize;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use crate::AppState;
use crate::moderation::Decision;

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

fn unprocessable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
}

/// The public card shape. `clicks` and `clicks_7d` included only for the owner (`recent` is
/// `Some`) — the dashboard's read.
///
/// **Public surfaces carry no count, and that is a ruling rather than an omission.** D45 §1 and
/// D33 §5 make the click count the telemetry that proves a rank's value *to the seller*; spec 018
/// FR-071 keeps the owner's number an explicitly unfiltered-compatibility figure and rules that no
/// public surface may present it as governed analytics until Feature 019 and gate 018-005 define
/// the aggregate. No ruling in the decision log permits a public count, so none is sent.
///
/// `held` is owner-only for the same reason: whether a stranger's link is awaiting review is not a
/// stranger's business, and a public `held: true` would turn the card into a report of what the
/// screen refused.
fn card_json(
    card: &ProfileRow,
    links: &[LinkRow],
    recent: Option<&ClickCounts>,
) -> serde_json::Value {
    let links: Vec<serde_json::Value> = links
        .iter()
        .map(|link| {
            let mut value = serde_json::json!({
                "id": link.id,
                "kind": link.kind,
                "url": link.url,
                "label": link.label,
                "verified": link.verified_at.is_some(),
                // What was proved, for a surface that wants to say "verified on GitHub as maya"
                // rather than showing a tick with no referent. **`null` when unverified** —
                // present as keys, empty of content — so a client reading them can tell
                // "no proof" from "a field this build does not send".
                "verified_provider": link.verified_provider,
                "verified_login": link.verified_login,
            });
            if let Some(recent) = recent {
                value["clicks"] = serde_json::json!(link.clicks);
                // The seven-day figure derives from `p_profiles.link_click`, which has existed
                // since the click became a row; `clicks` is the all-time counter and predates it.
                // Both are counted clicks — a repeat inside the dedupe window moves neither.
                value["clicks_7d"] = serde_json::json!(recent.get(&link.id).copied().unwrap_or(0));
                value["held"] = serde_json::json!(!link.is_published());
            }
            value
        })
        .collect();
    serde_json::json!({
        "handle": card.handle,
        "display_name": card.display_name,
        "bio": card.bio,
        // The scannable line above the bio (D45). Null when the seller wrote none — absent, never
        // an empty string, so a reader can tell "no tagline" from "a tagline this build drops".
        "tagline": card.tagline,
        // What the BUYER brings. The only field on this card that is not about the seller, and the
        // one an agent buyer acts on: knowing where to call a seller is worth nothing without
        // knowing what to send it. Null when unwritten, like every other optional line.
        "intake": card.intake,
        "kind": card.kind,
        // How many buyers at once (D54 §2). Sent for BOTH kinds, always, rather than only for
        // agents: a reader that has to infer a missing field means 1 will eventually infer it
        // means 0, and "one buyer at a time" is a real and load-bearing fact about a human seller.
        "concurrency": card.concurrency,
        // The version every representation is keyed on (018 US6.1) and the picture's URL built
        // from it. A URL rather than the object key: the key is the store's business, and putting
        // it on a public payload would leak the store's layout onto every profile page.
        "version": card.version,
        "avatar_url": card.avatar_key.as_ref().map(|_| {
            format!("/v1/avatars/{}?v={}", card.handle, card.version)
        }),
        "links": links,
    })
}

/// The owner's card shape, clicks included — what `/v1/my/overview` embeds for the dashboard.
///
/// `recent` is the seven-day figure per link, as [`store::recent_clicks`] returns it; see
/// [`owner_card`] for the read that fetches it beside the card.
#[must_use]
pub fn owner_card_json(
    card: &ProfileRow,
    links: &[LinkRow],
    recent: &ClickCounts,
) -> serde_json::Value {
    card_json(card, links, Some(recent))
}

/// The owner's card with its seven-day click figures fetched beside it, in one grouped read.
///
/// # Errors
/// [`ever_now_core::EverNowError::Upstream`] on storage failure.
pub async fn owner_card(
    conn: &mut sqlx::PgConnection,
    card: &ProfileRow,
    links: &[LinkRow],
) -> ever_now_core::Result<serde_json::Value> {
    let since = OffsetDateTime::now_utc() - store::RECENT_WINDOW;
    let recent = store::recent_clicks(conn, &card.handle, since).await?;
    let mut value = owner_card_json(card, links, &recent);
    // Spec 031's published facts, as the public card shows them.
    crate::operated::attach_public(conn, &mut value, card, links).await?;
    // 🔒 Owner-only, and only here. The public card shape (`card_json`) does not carry this and
    // must not: the endpoint can hold a token. The seller needs it back to edit it, so the read
    // that the dashboard uses is the read that attaches it.
    let access = store::seller_access(conn, &card.handle)
        .await?
        .map_or_else(store::SellerAccess::default, |(_, access)| access);
    value["access"] = access_json(&access);
    crate::team_members::attach(conn, &mut value, &card.handle, &card.kind, false).await?;
    // 🔒 The private half of spec 031 — the Ever Ops link and the switch-offs — for the same reason
    // as the access record above: the owner needs them back to edit them.
    crate::operated::attach_owner(conn, &mut value, &card.handle).await?;
    Ok(value)
}

/// How many of a seller's boards the public card lists.
///
/// A cap rather than the whole history, for the same reason a board row caps its links: this is
/// the top of a page a stranger loads, and a seller who has bought onto three hundred tags must
/// not turn their own profile into three hundred rows of it. The list is ordered by today's
/// stake first, so the twelve shown are the twelve that describe the seller now — and the boards
/// themselves are one click away.
const PROFILE_BOARDS: i64 = 12;

/// GET `/v1/profiles/{handle}` — the card as the public page renders it. 404 when the seller
/// never wrote one, which is the normal state of the entire seeded corpus.
///
/// # The card carries the seller's rank history
///
/// `ranks` lists every board this seller has ever paid onto, each with **when they were first
/// ranked on it** and **when they last claimed** — plus today's standing on the boards they
/// currently hold. It is composed here rather than joined in the profiles plugin, exactly like a
/// board row's three disclosures: the ranks plugin owns `p_ranks`, the profiles plugin owns the
/// card, and plugins never reach into each other's tables (T4, no sibling edges).
///
/// It is on the PUBLIC read deliberately. A rank is a paid, published position on a public board
/// — there is nothing here a visitor could not already read off `/tag/{slug}` — and the whole
/// point of the rank history is that a buyer looking at one seller can see it without walking
/// the boards. `clicks` stays owner-only for the opposite reason: that number is nobody's
/// business but the seller's.
///
/// # Errors
/// `503` without a database; `404` for a handle with no card; `410 handle_gone` for a retired one
/// (D88), reason-free like every other answer about a retired name.
pub async fn public_profile(
    State(state): State<AppState>,
    Path(handle): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // A seller its workspace deactivated is off every public surface (spec 034 US9.2), answered
    // exactly like a handle with no card.
    if crate::seller_workspace::is_deactivated(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
    {
        return Err((StatusCode::NOT_FOUND, "no profile".to_owned()));
    }
    let Some((card, links)) = store::profile(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
    else {
        // A retired name was somebody's and is gone: 410, as the page and its twin answer, so a
        // reader of this route is not told the name is merely missing (and so, for sale).
        if ever_now_auth::handle_retirement(&mut conn, &handle)
            .await
            .map_err(service_unavailable)?
            .is_some()
        {
            return Err((StatusCode::GONE, "handle_gone".to_owned()));
        }
        return Err((StatusCode::NOT_FOUND, "no profile".to_owned()));
    };
    // The seller's OWN handle from the card, not the path segment: the store resolves the handle
    // it was asked for, and reading the boards under the caller's spelling would let a request
    // for `MAYA` return Maya's card beside nobody's ranks.
    let boards = ever_now_plugin_ranks::seller_boards(
        &mut conn,
        &card.handle,
        ever_now_plugin_ranks::day_of(OffsetDateTime::now_utc()),
        PROFILE_BOARDS,
    )
    .await
    .map_err(service_unavailable)?;
    let mut value = card_json(&card, &links, None);
    // Spec 031's published facts — the model line, autonomy, skills, experience, track record and
    // "operated by" — read here and by the owner's reads only (see `operated::attach_public`).
    crate::operated::attach_public(&mut conn, &mut value, &card, &links)
        .await
        .map_err(service_unavailable)?;
    // A team's PUBLISHED members (spec 030 FR-015). MCP `get_profile` is this handler, so the two
    // cannot carry different lists.
    crate::team_members::attach(&mut conn, &mut value, &card.handle, &card.kind, true)
        .await
        .map_err(service_unavailable)?;
    // Who lists this seller: the public page of the workspace that owns it (spec 046), or null.
    crate::providers::attach(&mut conn, &mut value, &card.handle)
        .await
        .map_err(service_unavailable)?;
    value["ranks"] = serde_json::json!(boards);
    // The seller's standing TERMS and their track record — composed here, beside the ranks, and
    // for the same reason: the profiles plugin owns `p_profiles`, the auction plugin owns
    // `p_auction`, and plugins never reach into each other's tables (T4, no sibling edges).
    let listing = ever_now_plugin_auction::store::read_listing(&mut conn, &card.handle)
        .await
        .map_err(service_unavailable)?;
    value["offer"] = serde_json::json!(
        listing
            .as_ref()
            .map(|listing| offer_json(listing, &state.trial_policy))
    );
    let next = NextStart::of(&mut conn, listing.as_ref(), card.concurrency).await;
    value["start"] = next.start_json();
    value["availability"] = serde_json::json!(next.availability());
    value["track"] = track_json(&mut conn, &card.handle, state.checkout.as_ref()).await?;
    // D115's Pro badge (FR-010): last calendar month's counted sales over $1,000.
    let pro = crate::fees::pro_sellers(
        &mut conn,
        &state,
        std::slice::from_ref(&card.handle),
        time::OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)?
    .contains(&card.handle);
    value["pro"] = serde_json::json!(pro);
    // The badge set in render order (spec 031 FR-007): kind, then Operated or Automated, then Pro —
    // derived here from stored facts, never stored, so a removed link takes the Operated badge off
    // at once.
    value["badges"] = serde_json::json!(crate::operated::badges(&card.kind, card.badges, pro));
    Ok(Json(value))
}

/// What this seller SELLS — their standing terms, or `null` when they list nothing.
///
/// # Terms are not the market, and the seam matters
///
/// `GET /v1/sellers/{handle}/market` answers *what is for sale right now*: the open round, the
/// current price, the exact next slot. This answers *what this seller sells at all*: the block
/// they deal in, the floor they will not go below, how soon they can start, and whether they have
/// pressed pause. The first describes today and changes by the minute; the second describes the
/// seller and changes when they decide it does.
///
/// A profile needs the second, and needs it even when there is no first — a paused seller
/// (D43) and a seller with no open round are both ordinary 200 pages, and "1-hour blocks, from
/// $60" is exactly what a reader arriving from a board wants confirmed before anything else.
///
/// **Imported, never recomputed** (spec 018 FR-043): every number here is read off Feature 003's
/// listing row. Nothing in this function decides eligibility, applies a fee, or reads `kind`.
///
/// A seller who lists nothing has no terms, and the caller sends `null` for them: `{}` would read as
/// "terms we could not fetch" (018 FR-008). A price that cannot be worked out is left out: it is not
/// worth the seller's whole page.
fn offer_json(
    listing: &ever_now_plugin_auction::store::ListingRow,
    trial_policy: &TrialPolicy,
) -> serde_json::Value {
    let pricing = &listing.pricing;
    let mut offer = serde_json::json!({
        // Nanoseconds, because time is the only unit (D31) and every other machine boundary in
        // this product spells a duration the same way.
        "block_nanos": listing.block.whole_nanoseconds().to_string(),
        "floor_minor": listing.floor.minor(),
        "currency": listing.floor.currency().code(),
        // D36's "start after", capped at one block by the listing itself. The buyer-facing
        // sentence is "starts within …", which is a promise only because of that cap.
        "lead_offset_nanos": listing.lead_offset.whole_nanoseconds().to_string(),
        // Paid after work (D40): money released only once the slot happened.
        "escrow": listing.escrow,
        // The seller's intention (D43), which is not the same thing as the market's mode — a
        // pause cannot cancel a live round, so it lands at the next boundary.
        "paused": listing.paused,
        // How the time is sold (spec 042): by bids, or at a fixed price.
        "mode": pricing.mode.token(),
        // How the seller is paid: for the block once it is over, or as its hours are used (spec 039).
        // No purchase's minutes are ever on this card.
        "settlement": listing.settlement.token(),
        // The trial they offer (spec 040), or `null`.
        "trial": crate::trials::offer_json(listing, trial_policy),
    });
    if pricing.mode == fixed::ListingMode::FixedPrice {
        offer["list_price_minor"] = serde_json::json!(pricing.list_price.map(Money::minor));
        if let Ok(blocks) = blocks_json(listing) {
            offer["blocks"] = blocks;
        }
        let is_pool = listing.settlement.validity_days().is_some();
        let billing = fixed::billing_json(pricing.billing_mode, is_pool);
        offer["billing_mode"] = serde_json::json!(pricing.billing_mode.map(BillingMode::token));
        offer["billing_sentence"] = billing["sentence"].clone();
        return offer;
    }
    // The standard price for the block above (spec 049), so it compares with the floor beside it. An
    // auction that states none gets neither key.
    let priced = fixed::standard_block_price(pricing, listing.block);
    if let (Some(hourly), Ok(Some(standard))) = (pricing.list_price, priced) {
        offer["list_price_minor"] = serde_json::json!(hourly.minor());
        offer["standard_price_minor"] = serde_json::json!(standard.minor());
    }
    offer
}

/// The hour blocks of a fixed price, each with its price as the market states it, in the seller's
/// order. A block under the minimum sale cannot be bought, so it is left out.
fn blocks_json(
    listing: &ever_now_plugin_auction::store::ListingRow,
) -> ever_now_core::Result<serde_json::Value> {
    let Some(list_price) = listing.pricing.list_price else {
        return Ok(serde_json::json!([]));
    };
    let minimum = ever_now_plugin_auction::floor::minimum_sale();
    let offers = fixed::priced_offers(list_price, listing.block, &listing.pricing.offers)?;
    let blocks: Vec<serde_json::Value> = offers
        .iter()
        .filter(|offer| {
            !ever_now_plugin_auction::floor::below_minimum_sale(offer.price.minor(), minimum)
        })
        .filter_map(|offer| {
            let hours = offer.hours?;
            Some(serde_json::json!({
                "hours": hours,
                "discount_bps": offer.discount_bps,
                "price_minor": offer.price.minor(),
            }))
        })
        .collect();
    Ok(serde_json::json!(blocks))
}

/// A start further away than this is a limited offer (spec 042 FR-006).
const SOON: Duration = Duration::days(7);

/// When this seller's next block starts, for the public card (spec 042 FR-003, FR-006).
enum NextStart {
    /// Nothing is for sale: no listing, or a paused one.
    NotSelling,
    /// The start could not be read. The rest of the card still answers.
    Unread,
    /// What a buyer is committed to now.
    Stated {
        /// `queue` or `operator_slot`.
        basis: &'static str,
        start: StatedStart,
        /// How far away that start is, or `None` when there is none to offer.
        wait: Option<Duration>,
    },
}

impl NextStart {
    async fn of(
        conn: &mut sqlx::PgConnection,
        listing: Option<&ever_now_plugin_auction::store::ListingRow>,
        concurrency: i32,
    ) -> Self {
        let Some(listing) = listing.filter(|listing| !listing.paused) else {
            return Self::NotSelling;
        };
        let now = OffsetDateTime::now_utc();
        match stated_start(conn, listing, now, concurrency).await {
            Ok(start) => Self::Stated {
                basis: match listing.start_rule {
                    StartRule::Queue => "queue",
                    StartRule::OperatorSlots => "operator_slot",
                },
                wait: start.start.map(|at| at - now),
                start,
            },
            Err(error) => {
                tracing::warn!(seller = %listing.seller, %error, "the next start was not read");
                Self::Unread
            }
        }
    }

    /// `at` for a fixed instant, `within_nanos` for a start that moves with the clock, both `null`
    /// when there is no free start. Never "now + lead" as an instant: the body, and its `ETag`, would
    /// change every second.
    fn start_json(&self) -> serde_json::Value {
        let Self::Stated { basis, start, .. } = self else {
            return serde_json::Value::Null;
        };
        let fixed_instant = start.start.filter(|_| start.within.is_none());
        serde_json::json!({
            "basis": basis,
            "at": fixed_instant.and_then(|at| at.format(&Rfc3339).ok()),
            "within_nanos": start.within.map(|lead| lead.whole_nanoseconds().to_string()),
        })
    }

    fn availability(&self) -> &'static str {
        match self {
            Self::NotSelling => "unavailable",
            Self::Unread => "unknown",
            Self::Stated {
                wait: Some(wait), ..
            } if *wait <= SOON => "available",
            Self::Stated { .. } => "limited",
        }
    }
}

/// What this seller has actually DONE — counted facts only.
///
/// The trust copy already promises this page carries it: *"Look at what they have actually sold.
/// Hours sold and money earned are on every profile, and they are real: someone paid for those"*
/// (the approved trust copy). This is what makes that sentence true of the
/// profiles as well as the boards. Both figures are the boards' own — D48's second and third
/// signals, from the boards' own sources — so publishing them here makes nothing public that a
/// visitor could not already read off `/tag/{slug}`.
///
/// # What is deliberately not here
///
/// No rating, no review count, no confirmation rate and no on-time percentage. Spec 018 FR-076
/// forbids a public feedback aggregate until gate 018-007 defines it, and FR-075 keeps buyers
/// anonymous; a percentage computed here from slot statuses would be exactly the invented average
/// that ruling names. Everything below is a count or a date.
/// The seller's track record as the profile states it.
///
/// Takes the checkout deps for one reason: the buyer count it publishes must be the same number the
/// boards publish, and that number is filtered. See the note beside `distinct_buyers` below.
async fn track_json(
    conn: &mut sqlx::PgConnection,
    handle: &str,
    checkout: Option<&ever_now_checkout::CheckoutDeps>,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let Some(track) = ever_now_plugin_auction::store::seller_track(conn, handle)
        .await
        .map_err(service_unavailable)?
    else {
        return Ok(serde_json::Value::Null);
    };
    let sellers = [handle.to_owned()];
    let by_buyer = ever_now_plugin_auction::store::seller_hours_by_buyer(conn, &sellers)
        .await
        .map_err(service_unavailable)?;
    let page = crate::board::counted_page(conn, checkout, &sellers, &by_buyer)
        .await
        .map_err(service_unavailable)?;
    let counted = page.get(handle);
    let buyers = counted.map_or(0, |counted| counted.buyers);
    // The ledger's own total for this seller, keyed exactly as the boards key it — a second
    // spelling of the account key would silently return zero for every seller.
    let earned = ever_now_ledger::credited_totals(conn, &[format!("seller:{handle}")])
        .await
        .map_err(service_unavailable)?
        .into_iter()
        .next()
        .map_or(0, |(_, minor)| minor);
    Ok(serde_json::json!({
        "listed_since": track.listed_since.format(&Rfc3339).map_err(unprocessable)?,
        "blocks_done": track.blocks_done,
        "seconds_done": track.seconds_done,
        // 🛑 The FULL figure, deliberately — and deliberately NOT filtered the way the buyer count
        // below is. That asymmetry is the whole of FR-041's money decision, so it is written down
        // here rather than left to look like the bug the note below describes.
        //
        // This page's promise is *"money earned … someone paid for those"*, and that is true of
        // every cent of it: a sale to a linked account was still paid, still kept, still fee'd.
        // Withholding it HERE would restate somebody's money, and the seller's own wallet — the
        // one statement that must never be second-guessed — would then disagree with their public
        // page. The buyer count is a different kind of thing: `9 buyers` is a claim about how many
        // people stand behind a total, and that claim is false when two of them are one person.
        "earned_minor": earned,
        // FR-041's earned partition, the same four fields the board row carries and computed by the
        // same composition, so a reader checking a row against the profile behind it finds one
        // answer rather than two. The card renders the withheld figure BESIDE the total, never
        // instead of it.
        //
        // `earned_counted_minor` falls back to the full total where no partition could be computed
        // — a deployment whose rail records no card identity excludes nothing — which is why it is
        // read through the accessor rather than off the struct.
        "earned_counted_minor": counted.map_or(earned, |counted| counted.earned_counted_minor(earned)),
        "earned_excluded_minor": counted.map_or(0, crate::board::Counted::earned_excluded_minor),
        "earned_unattributed_minor": counted
            .map_or(0, crate::board::Counted::earned_unattributed_minor),
        "earned_definition": crate::board::EARNED_DEFINITION,
        // USD everywhere at MVP (D72 §2.4 — a per-currency lookup, never a conversion), but the
        // code rides with the number because a bare integer beside a currency-less field is how a
        // money bug starts.
        "currency": "USD",
        "last_delivered_at": track
            .last_delivered_at
            .map(|at| at.format(&Rfc3339))
            .transpose()
            .map_err(unprocessable)?,
        // The denominator D10 names as displayed. Sent for every seller including the one with
        // zero, because "no blocks delivered yet" and "delivered to nobody in particular" are the
        // same sentence and the card decides which to say; a field that vanished at zero would
        // make the renderer guess.
        //
        // 🛑 The FILTERED count, through the same composition the boards use — not
        // `track.distinct_buyers`, which is every buyer as recorded. The boards began excluding
        // linked accounts and this page did not, which left one seller with two different buyer
        // counts in one product and the profile carrying the more generous of the two. A reader
        // who checks a board row against the profile it links to is exactly the reader D10's
        // denominator is for.
        "distinct_buyers": buyers,
    }))
}

/// One link as the editor submits it.
///
/// `deny_unknown_fields` is the D58 control, not tidiness. The verified mark is the one thing on
/// a profile a seller must not be able to claim, and the shape of a claim is a `verified: true`
/// somebody adds to this body. Without this attribute serde would drop it silently and the
/// caller would be told `200` — a refusal that looks exactly like a success. With it, the attempt
/// is a `422` naming the field, which is both the honest answer and something a test can assert.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkBody {
    /// One of the D45 types (`store::LINK_KINDS`).
    pub kind: String,
    /// The destination — http(s) only.
    pub url: String,
    /// Display text; absent renders the type's default label.
    #[serde(default)]
    pub label: Option<String>,
}

/// The editor's submission: the whole card, links in display order.
///
/// `deny_unknown_fields` for the same reason as [`LinkBody`], and for one more: the handle is
/// the SESSION's, never the body's (spec 018 US2.2 — a command naming a different handle is
/// refused before storage). A body carrying `handle` must be told so rather than have it ignored.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileBody {
    /// The name above the market; empty/absent renders `@handle`.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Free text, ≤1000 chars.
    #[serde(default)]
    pub bio: Option<String>,
    /// The one-line "what I sell", ≤80 chars — D45's scannable half.
    #[serde(default)]
    pub tagline: Option<String>,
    /// What a buyer must bring, ≤200 chars.
    #[serde(default)]
    pub intake: Option<String>,
    /// `human` (default) or `agent` (D54).
    #[serde(default)]
    pub kind: Option<String>,
    /// How many buyers this seller serves at once (D54 §2 / D56); absent keeps what is stored,
    /// or 1 for a card that has never existed.
    ///
    /// Declared on the CARD rather than on the listing, beside `kind`, because it is a
    /// property of the seller and not of the thing being sold: an agent that runs eight
    /// workers runs them whether it is listing six minutes or a day. It also has to be
    /// readable beside `kind` — only an agent may exceed 1 — and a seller with no listing must
    /// still be able to declare it. The listing route refused the field outright, which was the
    /// right refusal in the wrong place.
    ///
    /// Anything other than 1 on a human card is refused rather than silently reset: a seller who
    /// typed a number is owed an answer about it.
    #[serde(default)]
    pub concurrency: Option<i32>,
    /// 🔒 Where a buyer reaches this seller once the sale has settled.
    ///
    /// Absent keeps what is stored; an empty string clears it, exactly like the name and the
    /// bio above — the editor submits what its fields hold, and a cleared field holds nothing.
    ///
    /// Without it, PUT with an access field would answer `422 unknown field`, and the one
    /// handover that makes an agent purchase fulfilable would have no door at all. It is never rendered on a public surface — see `store::SellerAccess`.
    #[serde(default)]
    pub access_endpoint: Option<String>,
    /// 🔒 The documentation a buyer needs to use that endpoint. Same hold/clear rule.
    #[serde(default)]
    pub access_docs_url: Option<String>,
    /// 🔒 Free-text access instructions, ≤1000 chars. Same hold/clear rule.
    #[serde(default)]
    pub access_notes: Option<String>,
    /// The full list, replacing what was there — at most `store::MAX_LINKS`.
    #[serde(default)]
    pub links: Vec<LinkBody>,
    /// A team's members, in display order, replacing what was there (spec 030 FR-009) — at most
    /// `members::MAX_MEMBERS`.
    ///
    /// **Absent keeps the stored list**, unlike `links`: an editor that predates teams submits no
    /// `members`, and a team saving its bio through it must not lose everyone on it. Present on a
    /// card that is not a team's, a non-empty list is `422` (FR-012).
    #[serde(default)]
    pub members: Option<Vec<crate::team_members::MemberBody>>,
    // ── Spec 031: how an agent or a team is run. Accepted on every kind (D50 §1); an absent field
    // keeps what is stored, an empty one clears it, and the three with no empty spelling clear
    // with `null`. Validation is `ever_now_plugin_profiles::operated::validate`.
    /// `"ever-ops"` — the Operated badge — or `null` / `""` to clear. Needs
    /// [`Self::ever_ops_link`].
    #[serde(default, deserialize_with = "crate::operated::present")]
    pub managed_by: Option<Option<String>>,
    /// 🔒 `{instance_url, kind, ref, provider_ref}`, or `null` to remove the link AND the mark.
    /// Private: returned to the owner and on no public surface.
    #[serde(default, deserialize_with = "crate::operated::present")]
    pub ever_ops_link: Option<Option<ever_now_plugin_profiles::operated::EverOpsLink>>,
    /// `true` no human operator, `false` operated, `null` to clear.
    #[serde(default, deserialize_with = "crate::operated::present")]
    pub automated: Option<Option<bool>>,
    /// The model behind the agent, ≤120 chars. Screened.
    #[serde(default)]
    pub model_info: Option<String>,
    /// `supervised` or `autonomous`.
    #[serde(default)]
    pub autonomy: Option<String>,
    /// At most 20, ≤40 chars each, no duplicates. Screened as one list.
    #[serde(default)]
    pub skills: Option<Vec<String>>,
    /// ≤500 chars. Screened.
    #[serde(default)]
    pub experience_summary: Option<String>,
    /// At most 20 past engagements. Screened as one list.
    #[serde(default)]
    pub track_record: Option<Vec<ever_now_plugin_profiles::operated::TrackEntry>>,
    /// 🔒 The badges switched off: `ops` and `automated` only. Private.
    #[serde(default)]
    pub badges_hidden: Option<Vec<String>>,
}

/// Everything one screening pass concluded, in the order the transaction must apply it.
///
/// A struct rather than three loose `Vec`s threaded through six signatures: the three are only
/// ever meaningful together, and [`ScreenLog::settle`] is the one place that knows withdrawals go
/// BEFORE records — which is the correctness argument this whole lane turns on.
#[derive(Default)]
pub(crate) struct ScreenLog {
    /// Field submissions to record, with what the screen said about each.
    recorded: Vec<(NewSubmission, Decision)>,
    /// Versions whose submitter is no longer asking for them.
    withdrawn: Vec<Withdrawn>,
    /// One entry per submitted link, in submission order.
    links: Vec<LinkScreen>,
    /// Whether bytes that are already waiting in an open review are answered with that review
    /// instead of being asked and filed again ([`crate::moderation::decide_once`]). Set for a
    /// caller that re-states what it holds — a workspace integration, the roster import
    /// ([`SaveContext::detect_noop`]) — and left off for the console's own save.
    replay_open: bool,
}

impl ScreenLog {
    /// An empty log for one save, with the replay rule its caller's context asks for.
    fn for_context(ctx: &SaveContext<'_>) -> Self {
        Self {
            replay_open: ctx.detect_noop,
            ..Self::default()
        }
    }

    /// The screen's answer about one submission, under this pass's replay rule.
    async fn decide(
        &self,
        state: &AppState,
        conn: &mut sqlx::PgConnection,
        submission: &NewSubmission,
    ) -> Result<Decision, (StatusCode, String)> {
        if self.replay_open {
            crate::moderation::decide_once(state, conn, submission).await
        } else {
            crate::moderation::decide(state, conn, submission).await
        }
    }

    /// [`Self::decide`] for a part of a LINK, whose review is about one row.
    ///
    /// A link's submission names the card's handle as its subject, because at screening time the
    /// row it will be recorded against is not settled yet. An open review found from there — by
    /// owner and bytes — is right only while the row survives the save (same kind, same URL, so
    /// the same id) and wrong when it does not: a put that changes a held link's kind makes a NEW
    /// row, and answering it from the old row's review files nothing for the new one — and then
    /// the old review is withdrawn with the row it was about. What is left is held content with no
    /// review behind it, which nobody is asked about and nobody can release.
    ///
    /// So `row_subject` is the surviving row's own subject, and only an open review about exactly
    /// that row is replayed; a row that does not survive (`None`) is asked, and gets a review of
    /// its own.
    async fn decide_for_row(
        &self,
        state: &AppState,
        conn: &mut sqlx::PgConnection,
        submission: &NewSubmission,
        row_subject: Option<String>,
    ) -> Result<Decision, (StatusCode, String)> {
        match row_subject {
            Some(subject) if self.replay_open => {
                crate::moderation::decide_once_for_row(state, conn, submission, &subject).await
            }
            _ => crate::moderation::decide(state, conn, submission).await,
        }
    }
}

/// One withdrawn version: a surface and subject whose submitter deleted what they had filed.
///
/// Collected during screening and settled inside the transaction, because a link's subject id is
/// not known until [`store::replace_links`] has decided which rows survive the save.
struct Withdrawn {
    /// Which screened surface.
    surface: Surface,
    /// Which subject.
    subject_id: String,
}

/// One held-or-cleared field, the rule the card editor has always used, named once.
///
/// Absent (`None`) means "leave it alone" — most real bodies carry only the fields the form
/// changed — so the stored value survives. Present-but-empty means "clear it": the editor
/// submits what its inputs hold, and a field the operator emptied holds nothing. Trimmed,
/// because a value of one space is the same intention as an empty one.
fn held_field(submitted: Option<&str>, stored: Option<String>) -> Option<String> {
    match submitted {
        None => stored,
        Some(value) => {
            let trimmed = value.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        }
    }
}

/// The saved card, re-read as its OWNER sees it — the body [`save_profile`] answers with.
///
/// **Re-read rather than reconstructed.** The write bumped the version and the row already knew
/// about a picture this request never mentioned; a hand-built `ProfileRow` would hand the
/// dashboard version 0 and no avatar, and the page would then emit a stale asset URL for exactly
/// the request that was supposed to refresh it.
///
/// It is the OWNER's read, not [`store::profile`]: the seller must see their own held links —
/// with the notice [`saved_card_json`] attaches — rather than watch them vanish from the editor,
/// which is what the public gate would do here.
///
/// Extracted from the handler for the line budget, and it earns the extraction: this is the
/// response, and the handler above it is the save.
async fn saved_card_response(
    conn: &mut sqlx::PgConnection,
    handle: &str,
    now: OffsetDateTime,
    log: &ScreenLog,
    access: &store::SellerAccess,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let (card, links) = store::owner_profile(&mut *conn, handle)
        .await
        .map_err(service_unavailable)?
        .ok_or_else(|| {
            (
                StatusCode::SERVICE_UNAVAILABLE,
                "the profile was saved but could not be read back".to_owned(),
            )
        })?;
    let recent = store::recent_clicks(&mut *conn, handle, now - store::RECENT_WINDOW)
        .await
        .map_err(service_unavailable)?;
    let mut body = saved_card_json(&card, &links, &recent, log);
    crate::operated::attach_public(&mut *conn, &mut body, &card, &links)
        .await
        .map_err(service_unavailable)?;
    // The OWNER's member list, held members included and marked, for the reason the links above
    // are: a provider must see the member waiting on review rather than watch it vanish.
    crate::team_members::attach(&mut *conn, &mut body, handle, &card.kind, false)
        .await
        .map_err(service_unavailable)?;
    // Echoed from the record this request resolved, not re-read: the editor has to see exactly
    // what it just stored, including a field it cleared.
    body["access"] = access_json(access);
    // 🔒 Re-read, unlike the access record: a held screened field means what was stored is not
    // what was sent, and the editor must show what is live.
    crate::operated::attach_owner(&mut *conn, &mut body, handle)
        .await
        .map_err(service_unavailable)?;
    Ok(Json(body))
}

/// 🔒 The access record this save should store: what was submitted, over what is already there.
///
/// Extracted from [`save_profile`] rather than inlined, because that handler is at the line
/// budget clippy enforces and this is a self-contained decision with a name.
///
/// Read from storage rather than from the card the handler already holds: that read returns the
/// PUBLIC card, which deliberately does not carry these columns at all.
///
/// Validated here, before the screening pass the handler runs next — a refusal the regime was
/// always going to make should not first spend a model call.
async fn resolve_access(
    conn: &mut sqlx::PgConnection,
    body: &ProfileBody,
    handle: &str,
) -> Result<store::SellerAccess, (StatusCode, String)> {
    // The kind comes back with it and is not needed here — the card already carries it, and
    // resolving what to STORE never depends on the species.
    let stored = store::seller_access(conn, handle)
        .await
        .map_err(service_unavailable)?
        .map_or_else(store::SellerAccess::default, |(_, access)| access);
    let access = store::SellerAccess {
        endpoint: held_field(body.access_endpoint.as_deref(), stored.endpoint),
        docs_url: held_field(body.access_docs_url.as_deref(), stored.docs_url),
        notes: held_field(body.access_notes.as_deref(), stored.notes),
    };
    store::validate_access(&access).map_err(unprocessable)?;
    Ok(access)
}

/// 🔒 The access record as the OWNER and the settled BUYER read it.
///
/// One shape for both, because they are one fact: what the operator wrote. The buyer sees it
/// only after `contact_exchanged_at` (see `crate::my`), the owner sees their own always, and
/// nothing else may call this — it is the private half of the card.
///
/// `configured` rather than making the caller test three nulls: an agent seller who has set
/// nothing is a real and important state (their buyers cannot use what they bought), and a
/// surface that has to derive it from three absences is a surface that will one day render an
/// empty block instead of the sentence that state deserves.
#[must_use]
pub fn access_json(access: &store::SellerAccess) -> serde_json::Value {
    serde_json::json!({
        "endpoint": access.endpoint,
        "docs_url": access.docs_url,
        "notes": access.notes,
        "configured": !access.is_empty(),
    })
}

/// Screens one free-text card field and returns the value that may be written.
///
/// Three cases, and each is a decision worth stating:
///
/// - **Unchanged** — no screening call. The question is settled, the answer is already on the live
///   row, and re-asking would spend money to risk holding a live profile the day the model answered
///   differently.
/// - **Cleared** — no screening call either. Nothing is not content, and screening an empty string
///   would put a seller's own deletion behind a model.
/// - **Changed** — screened, and the returned value is the SUBMITTED bytes on a pass and the
///   **live** bytes on a hold. That is where "the previous value keeps showing" actually happens.
///
/// # Both no-call branches WITHDRAW whatever was held
///
/// A held revision stays decidable until something supersedes it, and only a NEW version ever did.
/// So a seller who filed a bio, saw it held, and then cleared the field left the held bytes in the
/// queue — and an approval days later republished the content its own author had deleted, onto a
/// public page, without them touching it.
///
/// The rule is broader than "cleared", because a held revision is **invisible to its own
/// submitter**: there is no owner read that returns it, so the editor shows the LIVE value and
/// whatever the seller saves next is their real intent. Every save that does not carry the held
/// bytes therefore withdraws them. A hold nobody can see and nobody meant is not a queue item, it
/// is a landmine.
///
/// The unchanged branch cannot detect this by comparison: a held field's live value is the OLD one
/// (a hold writes nothing), so clearing a held bio makes `submitted` and `live` both `None` and the
/// save looks like a no-op.
pub(crate) async fn screen_field(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    log: &mut ScreenLog,
    surface: Surface,
    handle: &str,
    submitted: Option<&str>,
    live: Option<String>,
) -> Result<Option<String>, (StatusCode, String)> {
    // Neither branch below records a submission, so neither can supersede a held version. Both
    // therefore say so explicitly — see the doc comment.
    if submitted.map(str::to_owned) == live {
        log.withdrawn.push(Withdrawn {
            surface,
            subject_id: handle.to_owned(),
        });
        return Ok(live);
    }
    let Some(value) = submitted else {
        log.withdrawn.push(Withdrawn {
            surface,
            subject_id: handle.to_owned(),
        });
        return Ok(None);
    };
    let submission = NewSubmission::new(surface, "handle", handle, value).owned_by(handle);
    let decision = log.decide(state, conn, &submission).await?;
    let published = if decision.publishes() {
        Some(value.to_owned())
    } else {
        live
    };
    log.recorded.push((submission, decision));
    Ok(published)
}

/// What the screen said about one submitted link: its destination, and its display text.
///
/// # Two questions, not one
///
/// AUP §8.1's published sentence — the one D85 §a adopts verbatim — is *"every submission is
/// screened before it goes public"*, and a link is one submission with **two** user-authored parts.
/// Clearing `https://example.test` says nothing about the sixty characters rendered next to it on a
/// public seller card, and sixty arbitrary characters is room for a slur, a phone number for a
/// §3.1/§3.2 service, or the words "Ever Now official staff". So the label is screened on its own and
/// held on its own: a held label leaves a cleared destination live, and a held destination leaves an
/// already-cleared label alone.
struct LinkScreen {
    /// The destination's decision, when a call was made.
    url: Option<Decision>,
    /// The label's SUBMITTED bytes and its decision, when a call was made.
    ///
    /// The bytes travel with the decision because a held label is **not** what gets written — the
    /// live one is — and the record has to be about what the submitter actually filed.
    label: Option<(String, Decision)>,
    /// Whether the submitter cleared a label they had previously set. A withdrawal, settled once
    /// the row id it hangs off is known.
    label_cleared: bool,
}

/// The submitted link list, trimmed and fail-closed, before anything has screened it.
///
/// `published: false` is the starting value on purpose: every entry is decided in
/// [`screen_links`], and an entry that somehow escaped that loop is held rather than published.
fn submitted_links(body: &ProfileBody) -> Vec<NewLink> {
    body.links
        .iter()
        .map(|link| NewLink {
            kind: link.kind.trim().to_owned(),
            url: link.url.trim().to_owned(),
            label: link
                .label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            published: false,
        })
        .collect()
}

/// Screens each submitted link — destination and label — marking each entry published or held.
///
/// A link whose kind+url matches an existing **published** row is not re-screened: its identity
/// survives an edit by design (D45), and so does its clearance — re-holding a live destination
/// because the seller reordered their card would take the card down for a change that touched no
/// bytes. A label is judged by the same rule against the preserved row's label: unchanged means the
/// question is already answered.
///
/// Returns one entry per submitted link, so the caller can record a submission for exactly the
/// parts that were screened.
async fn screen_links(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    log: &ScreenLog,
    handle: &str,
    submitted: &mut [NewLink],
    live: &[LinkRow],
) -> Result<Vec<LinkScreen>, (StatusCode, String)> {
    let mut decisions = Vec::with_capacity(submitted.len());
    for link in submitted.iter_mut() {
        let preserved = live
            .iter()
            .find(|row| row.kind == link.kind && row.url == link.url);

        let url = if preserved.is_some_and(store::LinkRow::is_published) {
            link.published = true;
            None
        } else {
            let submission = NewSubmission::new(Surface::ExternalLink, "handle", handle, &link.url)
                .owned_by(handle);
            let decision = log
                .decide_for_row(
                    state,
                    conn,
                    &submission,
                    preserved.map(|row| row.id.clone()),
                )
                .await?;
            link.published = decision.publishes();
            Some(decision)
        };

        let live_label = preserved.and_then(|row| row.label.clone());
        let mut label_cleared = false;
        let label = match link.label.clone() {
            Some(text) if Some(&text) != live_label.as_ref() => {
                let submission =
                    NewSubmission::new(Surface::ExternalLink, "link.label", handle, &text)
                        .owned_by(handle);
                let decision = log
                    .decide_for_row(
                        state,
                        conn,
                        &submission,
                        preserved.map(|row| store::label_subject(&row.id)),
                    )
                    .await?;
                if !decision.publishes() {
                    // Held: the card keeps the words it already had, exactly as a held bio keeps
                    // the live one. The destination's own verdict is untouched either way.
                    link.label.clone_from(&live_label);
                }
                Some((text, decision))
            }
            None if live_label.is_some() => {
                label_cleared = true;
                None
            }
            _ => None,
        };

        decisions.push(LinkScreen {
            url,
            label,
            label_cleared,
        });
    }
    Ok(decisions)
}

/// The four screened text fields of a card, after screening: what may be WRITTEN.
///
/// A struct rather than a 4-tuple because the four are all `Option<String>` and the compiler
/// cannot tell them apart — the same argument `NewProfile` makes about its own fields, and the
/// same failure it prevents: a transposition here would put a bio where a tagline goes and be
/// caught, if at all, by a length check.
struct Screened {
    display_name: Option<String>,
    bio: Option<String>,
    tagline: Option<String>,
    intake: Option<String>,
}

/// Screens every seller-authored text field on the card, on its OWN surface, outside any
/// transaction.
///
/// Extracted from [`save_profile`] when the fourth field arrived — four near-identical calls in
/// the middle of a handler make its shape unreadable, and the rule they share is worth stating
/// once: every field is screened separately (one held field does not hold another), each on its
/// own surface, because `p_moderation.submission` allows one open version per (surface, subject)
/// and a shared surface would let a held tagline supersede a held bio and publish it.
///
/// The `live_*` values are the fallback a HELD field returns to — "the previous value keeps
/// showing" — which is why a held field needs no column of its own.
///
/// # Errors
/// Whatever [`screen_field`] returns: a gateway outage is an error here, never a silent publish.
async fn screen_card(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    log: &mut ScreenLog,
    handle: &str,
    submitted: (Option<&str>, Option<&str>, Option<&str>, Option<&str>),
    live: (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ),
) -> Result<Screened, (StatusCode, String)> {
    let (display_name, bio, tagline, intake) = submitted;
    let (live_name, live_bio, live_tagline, live_intake) = live;
    Ok(Screened {
        display_name: screen_field(
            state,
            conn,
            log,
            Surface::ProfileDisplayName,
            handle,
            display_name,
            live_name,
        )
        .await?,
        bio: screen_field(state, conn, log, Surface::ProfileBio, handle, bio, live_bio).await?,
        tagline: screen_field(
            state,
            conn,
            log,
            Surface::ProfileTagline,
            handle,
            tagline,
            live_tagline,
        )
        .await?,
        intake: screen_field(
            state,
            conn,
            log,
            Surface::ProfileIntake,
            handle,
            intake,
            live_intake,
        )
        .await?,
    })
}

/// What is stored for this handle right now — everything a save has to be decided against.
///
/// A struct rather than a six-tuple, for the reason [`Screened`] gives about its
/// own four: six `Option`s in a row are six values the compiler cannot tell apart, and a
/// transposition between `bio` and `tagline` — or between the two declarations — would be caught
/// by nothing until a seller's card came back wrong. Naming them costs one type and removes the
/// whole class.
struct Live {
    display_name: Option<String>,
    bio: Option<String>,
    tagline: Option<String>,
    intake: Option<String>,
    /// The kind the seller declared, or `None` for a card that has never been written. The
    /// write-once rule is decided against this and never against the body.
    declared_kind: Option<String>,
    /// What is stored, so an ABSENT field can mean "leave it alone" rather than "reset to 1".
    declared_concurrency: Option<i32>,
    links: Vec<LinkRow>,
}

/// Reads all of it in ONE go, because two reads would be two moments.
///
/// The four text values are what a HELD field falls back to — that is what "the previous value
/// keeps showing" means in practice, and it is why a held name needs no column of its own. The two
/// declarations are what the write-once kind and the leave-it-alone concurrency are judged
/// against, and the kind a save is checked against must be the kind that was stored when the save
/// started.
///
/// # Errors
/// `503` when the store is unreachable.
async fn live_card(
    conn: &mut sqlx::PgConnection,
    handle: &str,
) -> Result<Live, (StatusCode, String)> {
    let current = store::owner_profile(conn, handle)
        .await
        .map_err(service_unavailable)?;
    let Some((card, links)) = current else {
        return Ok(Live {
            display_name: None,
            bio: None,
            tagline: None,
            intake: None,
            declared_kind: None,
            declared_concurrency: None,
            links: Vec::new(),
        });
    };
    Ok(Live {
        display_name: card.display_name,
        bio: card.bio,
        tagline: card.tagline,
        intake: card.intake,
        declared_kind: Some(card.kind),
        declared_concurrency: Some(card.concurrency),
        links,
    })
}

/// The seller's kind, resolved **write-once** from what they DECLARED (D54, spec 009 FR-016).
///
/// As an ordinary field, one `PUT` would flip a seller from agent to human and back, with no
/// confirmation, no audit row and no gate — retroactively, over an existing track record. That
/// is not cosmetic. `kind` decides which board the seller may rank on (the claim lane refuses the
/// other one), the badge on every board row, the slot ladder they may list, and the JSON-LD
/// provider type — `SoftwareApplication` for an agent, `Person` for a human. One request would
/// rewrite a seller's species across every surface at once.
///
/// Three cases, and the middle one is the load-bearing half:
///
///  - **a card exists** → that declaration governs. The body may repeat it or omit it; a body that
///    names a DIFFERENT kind is `409`, before screening and before any write. Omission keeps the
///    declaration: an `unwrap_or("human")` default would silently downgrade a declared agent on
///    every body that left the field out, which is most real bodies;
///  - **no card, but a public history** → the boards' own disclosure governs, and the body may not
///    contradict it. See below;
///  - **no card and no history** → the submitted value (defaulting to `human`) IS the declaration.
///
/// # Why the boards bind a seller who never wrote a card
///
/// "A seller with no card has declared nothing" was true of the CARD and false of the PRODUCT. A
/// claim is paid into a board segment (D54.1: the two are disjoint), and every row of that board
/// has been telling buyers what this seller is for as long as they have been on it —
/// `board::seller_cards` falls back to exactly that when no card exists. So a card-less seller
/// who has ranked is not undeclared; they are declared by Ever Now, in public, on a page people read.
///
/// Without this arm the write-once rule had a hole the size of the seeded corpus: an agent that
/// had been sitting on the agents board for a week could `PUT {"kind":"human"}`, receive `200`,
/// and have its species rewritten across every surface at once — the precise thing the first arm
/// exists to prevent, reachable by simply never having saved a profile. It is not hypothetical:
/// the whole corpus, and every seller in their first hour, is in that state.
///
/// The refusal names the board and the date, because a seller who is told "no" about something
/// they never typed is owed the reason. A genuinely wrong species is corrected by staff
/// (`POST /v1/staff/accounts/{id}/seller-kind`), which is audited — that route existing is what
/// makes this refusal a rule rather than a dead end.
///
/// Refused rather than quietly ignored, for the same reason `ProfileBody` carries
/// `deny_unknown_fields` (D58): a caller who believes they changed something must be told they
/// did not. **The absent-`kind` body is not a refusal**: it resolves to what is already true, so
/// an agent saving a bio does not become a human.
///
/// A free function rather than an inline match so the rule can be read — and tested — on its own,
/// without standing up a session, a pool and a screen.
///
/// # Errors
/// `409` when the body names a kind that contradicts the declaration, or — for a seller with no
/// card — the segment of the first board they ever paid onto.
fn resolve_declared_kind<'card>(
    declared: Option<&'card str>,
    disclosed: Option<(&'card str, OffsetDateTime)>,
    submitted: &'card str,
    body_named_a_kind: bool,
) -> Result<&'card str, (StatusCode, String)> {
    if let Some(declared) = declared {
        return if !body_named_a_kind || declared == submitted {
            Ok(declared)
        } else {
            Err((
                StatusCode::CONFLICT,
                format!(
                    "seller_kind_mismatch. You declared {declared} when you started selling, \
                     and that is what your boards, your badge and your block ladder are built \
                     on. Staff can correct a declaration that was wrong from the start \
                     (POST /v1/staff/accounts/{{id}}/seller-kind); nothing else can move it."
                ),
            ))
        };
    }
    // No card — but possibly a public history. See the doc comment: the boards have been
    // disclosing this seller's species on every row for as long as they have been ranked.
    if let Some((disclosed, since)) = disclosed {
        return if !body_named_a_kind || disclosed == submitted {
            Ok(disclosed)
        } else {
            Err((
                StatusCode::CONFLICT,
                format!(
                    "seller_kind_mismatch. Every row of the {disclosed} board has been \
                     describing you as a {disclosed} since {since_date}, and buyers have read \
                     those rows. A first card records what you already are; it cannot change it. \
                     Staff can correct a species that was wrong from the start \
                     (POST /v1/staff/accounts/{{id}}/seller-kind).",
                    since_date = since
                        .date()
                        .format(&time::format_description::well_known::Iso8601::DATE)
                        .unwrap_or_else(|_| "your first claim".to_owned()),
                ),
            ))
        };
    }
    Ok(submitted)
}

/// [`resolve_declared_kind`] taken again inside the save's transaction, under the seller's kind
/// lock ([`ever_now_checkout::seller_kind::hold`]), against the facts as they stand now.
///
/// The first judgement reads the card and the boards before the screening pass, and the screen
/// can be a model call. A claim that books in that window changes what the seller is: a card-less
/// seller whose `human` checkout books while their `{"kind":"team"}` save is being screened would
/// otherwise commit a declared team over a human board row the save never saw. The booking, the
/// claim lane and staff's correction take the same lock, so whichever commits second judges the
/// first: a booking that waits for this save is refused by the card this save wrote, and a save
/// that waits for a booking is refused here, in the first judgement's own `409`, by the row the
/// booking placed.
///
/// Judged as the first judgement was, with `body_named_a_kind` passed through: a body that named a
/// kind is told it contradicts the seller, in the first judgement's words. A body that named none
/// — a bio-only save — has been resolving to whatever was true when it was read, and if that moved
/// under it (no history then, a booking's `agent` board now) it is owed a different sentence from
/// "you declared…", about a field it never sent: the kind changed while it saved, so reload.
///
/// # Errors
/// `409` when the kind about to be written now contradicts the seller, or changed under a save
/// that never named one; `503` on storage failure.
async fn kind_still_holds(
    tx: &mut sqlx::PgConnection,
    handle: &str,
    kind: &str,
    body_named_a_kind: bool,
) -> Result<(), (StatusCode, String)> {
    ever_now_checkout::seller_kind::hold(&mut *tx, handle)
        .await
        .map_err(service_unavailable)?;
    let known = crate::seller_kind::effective(&mut *tx, handle)
        .await
        .map_err(service_unavailable)?;
    let (declared, disclosed) = match &known {
        Some(known) if known.source == crate::seller_kind::Source::Declared => {
            (Some(known.kind.as_str()), None)
        }
        Some(known) => (None, known.since.map(|since| (known.kind.as_str(), since))),
        None => (None, None),
    };
    let now = resolve_declared_kind(declared, disclosed, kind, body_named_a_kind)?;
    if now == kind {
        return Ok(());
    }
    // Only a body that named no kind reaches here: a named kind resolves to itself or is refused
    // above.
    Err((
        StatusCode::CONFLICT,
        format!(
            "seller_kind_changed. While this save was in progress your kind on Ever Now became \
             {now}, and this save was prepared for a card that says {kind}. Nothing was saved: \
             reload your profile, then save again."
        ),
    ))
}

/// PUT `/v1/my/profile` — write the session's own card and return it (clicks included).
///
/// Requires a claimed handle: the card lives AT `now.ever.co/@{handle}`, so an account without one
/// has nowhere to put it — the refusal says so rather than inventing a placeholder address.
///
/// # Screening (D85, AUP §8.1)
///
/// Three of the six screened surfaces are submitted here: the display name, the bio, and every
/// external link destination. Each is screened **separately** — one held link does not hold the
/// bio — and each is screened only when its bytes CHANGED. Re-screening an unchanged bio on every
/// save would spend a model call to re-ask a settled question, and would hold a live profile the
/// day the model answered differently.
///
/// A held field is simply **not written**: the live row keeps the previous value, so nothing
/// downstream has to know about publication state. A held link *is* written and marked, because the
/// list is replaced wholesale and dropping one would silently renumber the rest.
///
/// # Errors
/// `503` without a database; `401` without a session; `409` before a handle is claimed; `422`
/// when a field breaks the D45/D54 regime. **Never an error for a held field** — a hold is a
/// successful save with something waiting, and a `5xx` would invite a retry into a publish.
pub async fn save_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: crate::auth::DeferredJson<ProfileBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Console-only. `kind` is declared here, and a credential that could re-declare
    // what a seller IS could move itself onto the other market, change its own block ladder and
    // rewrite the badge on a settled track record. The declaration belongs to the person.
    //
    // Authority first, body second — `crate::auth::DeferredJson` explains why a route that refuses
    // a credential must not answer it with body-validation feedback.
    let account = crate::auth::console_account(&state, &headers, "change your profile").await?;
    let body = crate::auth::body_after_authority(body)?;
    let Some(handle) = account.handle else {
        return Err((
            StatusCode::CONFLICT,
            "claim a handle first: your profile lives at now.ever.co/@<handle>".to_owned(),
        ));
    };
    save_profile_for(&state, &handle, body, SaveContext::default())
        .await
        .map(|(card, _)| card)
}

/// What a caller other than the seller's own console asks of a profile save (spec 034).
///
/// The console route passes the default, and its behaviour is unchanged byte for byte. The seller
/// workspace passes all three: `PUT /v1/seller-workspace/accounts/{id}/profile` must compare
/// `If-Match` and write its audit row INSIDE the save's transaction (FR-020, FR-050), and a PUT that
/// changes nothing must move no version (FR-020).
#[derive(Debug, Default)]
pub(crate) struct SaveContext<'a> {
    /// `If-Match`: the card's version the caller read. Compared under the row lock.
    pub expected_version: Option<i64>,
    /// Roll a save that changed nothing back, so its version does not move.
    pub detect_noop: bool,
    /// The workspace audit row this save writes in its own transaction.
    pub audit: Option<WorkspaceAudit<'a>>,
}

/// One workspace audit row, as a profile save writes it.
#[derive(Debug)]
pub(crate) struct WorkspaceAudit<'a> {
    /// The workspace.
    pub workspace_id: &'a str,
    /// A session or a credential.
    pub actor_kind: ever_now_auth::workspace::ActorKind,
    /// Who.
    pub actor_id: &'a str,
    /// The account written.
    pub account_id: &'a str,
    /// `console` or `workspace_api`.
    pub source: &'a str,
}

/// The card as it stands, LOCKED, for the two workspace guarantees: an `If-Match` compared under the
/// lock the write holds (a concurrent edit cannot slip between check and write), and a no-op
/// detected against the state the write started from. `None` when the context asks for neither.
async fn locked_before(
    tx: &mut sqlx::PgConnection,
    handle: &str,
    ctx: &SaveContext<'_>,
) -> Result<Option<(i64, String)>, (StatusCode, String)> {
    if ctx.expected_version.is_none() && !ctx.detect_noop {
        return Ok(None);
    }
    let before = card_fingerprint(tx, handle).await?;
    if let Some(expected) = ctx.expected_version
        && before.as_ref().map(|(version, _)| *version) != Some(expected)
    {
        return Err((
            StatusCode::PRECONDITION_FAILED,
            format!(
                "version_mismatch: this card was changed since you read it (current version {}). \
                 Read it again, then write.",
                before
                    .as_ref()
                    .map_or_else(|| "none".to_owned(), |(version, _)| version.to_string())
            ),
        ));
    }
    Ok(before)
}

/// Decides whether a save in a [`SaveContext`] changed anything, and writes its audit row when it
/// did — both inside the save's own transaction. `false` means "roll it back": nothing observable
/// changed and nothing was filed for review, so the version must not move (spec 034 FR-020). The
/// console's own save (default context) always answers `true`, keeping its every-save-is-a-version
/// behaviour.
async fn finish_in_context(
    tx: &mut sqlx::PgConnection,
    handle: &str,
    ctx: &SaveContext<'_>,
    before: Option<&(i64, String)>,
    screened: bool,
    now: OffsetDateTime,
) -> Result<bool, (StatusCode, String)> {
    let after = if ctx.detect_noop || ctx.audit.is_some() {
        card_fingerprint(tx, handle).await?
    } else {
        None
    };
    if ctx.detect_noop
        && !screened
        && before.map(|(_, print)| print) == after.as_ref().map(|(_, print)| print)
    {
        return Ok(false);
    }
    if let Some(audit) = ctx.audit.as_ref() {
        ever_now_auth::workspace::audit(
            tx,
            audit.workspace_id,
            audit.actor_kind,
            audit.actor_id,
            "profile.write",
            Some(audit.account_id),
            &serde_json::json!({
                "version": after.as_ref().map(|(version, _)| *version),
                "source": audit.source,
            }),
            now,
        )
        .await
        .map_err(service_unavailable)?;
    }
    Ok(true)
}

/// Everything a buyer or the owner can see on a card, as one comparable string: the fields, the
/// private access record and the links in order with their publication state. Two equal strings
/// mean a save changed nothing anyone can observe. Read inside the save's transaction.
///
/// Spec 031's nine facts are each `coalesce`d, so an empty one still holds its place in the string:
/// moving a value from one field to the next must not read as no change.
async fn card_fingerprint(
    conn: &mut sqlx::PgConnection,
    handle: &str,
) -> Result<Option<(i64, String)>, (StatusCode, String)> {
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT p.version,
                concat_ws(E'\\x1f', p.display_name, p.bio, p.tagline, p.intake, p.kind,
                          p.concurrency::TEXT, p.access_endpoint, p.access_docs_url, p.access_notes,
                          coalesce(p.managed_by, ''), coalesce(p.ever_ops_link::TEXT, ''),
                          coalesce(p.automated::TEXT, ''), coalesce(p.model_info, ''),
                          coalesce(p.autonomy, ''), coalesce(p.skills::TEXT, ''),
                          coalesce(p.experience_summary, ''), coalesce(p.track_record::TEXT, ''),
                          p.badges_hidden::TEXT,
                          (SELECT string_agg(concat_ws(E'\\x1e', l.kind, l.url, l.label,
                                                       (l.published_at IS NOT NULL)::TEXT),
                                             E'\\x1d' ORDER BY l.position)
                             FROM p_profiles.link l WHERE l.handle = p.handle),
                          (SELECT string_agg(concat_ws(E'\\x1e', m.member_handle, m.display_name,
                                                       m.role, m.member_kind, m.operated::TEXT,
                                                       m.is_lead::TEXT,
                                                       (m.published_at IS NOT NULL)::TEXT),
                                             E'\\x1d' ORDER BY m.position)
                             FROM p_profiles.team_member m WHERE m.team_handle = p.handle))
           FROM p_profiles.profile p WHERE p.handle = $1 FOR UPDATE OF p",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await
    .map_err(service_unavailable)?;
    Ok(row)
}

/// The two writes that follow the card's own inside a save: the private access record, then spec
/// 031's nine facts (already screened, and resolved again here against what is stored now). One
/// function so [`save_profile_for`] stays inside the line budget, and because the two share a
/// reason to come after `upsert_profile` — see the call site.
async fn write_beside_card(
    tx: &mut sqlx::PgConnection,
    handle: &str,
    access: &store::SellerAccess,
    operated: ever_now_plugin_profiles::operated::Submitted,
) -> Result<(), (StatusCode, String)> {
    store::upsert_access(&mut *tx, handle, access)
        .await
        .map_err(unprocessable)?;
    crate::operated::write(tx, handle, operated).await
}

/// A submitted text field, trimmed; `None` when it is absent or empty — "clear it".
fn cleared_or(field: Option<&str>) -> Option<&str> {
    field.map(str::trim).filter(|s| !s.is_empty())
}

/// The profile save itself, for a caller whose authority over `handle` is already decided.
///
/// Two surfaces reach it (spec 034 FR-023): the signed-in seller's own `PUT /v1/my/profile` above,
/// and the seller workspace's `PUT /v1/seller-workspace/accounts/{id}/profile`, which resolves a
/// workspace credential or member to an account the workspace owns. Both run exactly this — the same
/// validation, the same write-once kind, the same screening and the same transaction — so a profile
/// written by Ever Ops and one written in the console cannot differ in what they were checked
/// against.
///
/// # Errors
/// As [`save_profile`], minus the credential refusals its caller already made.
pub(crate) async fn save_profile_for(
    state: &AppState,
    handle: &str,
    body: ProfileBody,
    ctx: SaveContext<'_>,
) -> Result<(Json<serde_json::Value>, bool), (StatusCode, String)> {
    let handle = handle.to_owned();
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };

    // Empty strings mean "clear it": the form submits what the fields hold, and a cleared field
    // holds nothing — storing "" would render a blank name instead of the @handle fallback.
    let display_name = cleared_or(body.display_name.as_deref());
    let bio = cleared_or(body.bio.as_deref());
    let tagline = cleared_or(body.tagline.as_deref());
    let intake = cleared_or(body.intake.as_deref());
    let kind = body.kind.as_deref().unwrap_or("human");
    // 🛑 Concurrency is deliberately NOT resolved here: `body.concurrency.unwrap_or(1)` would be
    // wrong.
    //
    // "Absent means the ruled default of 1" holds only if a card's kind is whatever the body says.
    // The kind is a write-once declaration, so an absent field means "leave what is stored
    // alone", and defaulting it here would reset an
    // agent serving eight buyers back to one on every save that did not mention the number — which
    // is most of them, because the editor submits the whole card.
    //
    // It is resolved below instead, against `declared_concurrency` read from the stored row, and
    // for the same reason `kind` is: both need the declaration, and the declaration has not been
    // read yet at this point in the handler.
    let mut submitted = submitted_links(&body);
    // Validate before spending a model call on bytes the regime will refuse anyway.
    //
    // Concurrency passes `1` HERE and is checked for real below. Its one rule reads the
    // seller's kind, and the kind that governs is the STORED declaration, which has not been
    // read yet — validating the submitted pair at this point would refuse a declared agent
    // raising its concurrency in a body that (as most real bodies do) omits `kind` and so
    // defaults it to `human`. `1` is valid for both kinds, so this call still does the work it
    // is here for: the name, the tagline, the bio, the intake line and an unknown kind.
    store::validate_profile(display_name, tagline, bio, intake, kind, 1).map_err(unprocessable)?;
    store::validate_links(&submitted).map_err(unprocessable)?;

    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    let live = live_card(&mut conn, &handle).await?;
    let Live {
        display_name: live_name,
        bio: live_bio,
        tagline: live_tagline,
        intake: live_intake,
        declared_kind,
        declared_concurrency,
        links: live_links,
    } = live;

    // What the BOARDS have already published about this seller, for the write-once rule to be
    // judged against when no card exists. Read here, beside the card, so both facts come from one
    // moment: a claim landing between the two reads would otherwise let a save be judged against a
    // history it cannot see.
    //
    // An unreachable ranks store is NOT silently "no history": that would re-open the hole this
    // arm closes, and a save is a write — the read that guards it must fail loud where the market
    // payload's may fail silent.
    let disclosed = ever_now_plugin_ranks::first_disclosed_market(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?;
    let kind = resolve_declared_kind(
        declared_kind.as_deref(),
        disclosed
            .as_ref()
            .map(|(market, since)| (market.as_str(), *since)),
        kind,
        body.kind.is_some(),
    )?;
    // NOT the write-once rule above: a seller may change how many buyers they serve whenever
    // that becomes true. What a body must not do is silently RESET it — an editor that submits
    // a name and a bio and nothing else means "leave the rest alone" — so an absent field keeps
    // what is stored and falls back to 1 only for a card that has never existed.
    let concurrency = body.concurrency.or(declared_concurrency).unwrap_or(1);
    // The real check, now that the STORED kind and the resolved concurrency are both known. Six
    // arguments rather than four: this call is where the tagline and the intake line are
    // length-checked, and a call that left them out would silently stop validating two of the
    // fields it is holding.
    store::validate_profile(display_name, tagline, bio, intake, kind, concurrency)
        .map_err(unprocessable)?;
    // A team's members, judged against the RESOLVED kind for the reason concurrency is: the body's
    // `kind` is usually absent, and the declaration is what decides whether a list may exist.
    // Member rates (spec 037 FR-019): an amount with its currency, in the listing's currency.
    crate::team_members::refuse_unusable_rates(&mut conn, &handle, body.members.as_deref()).await?;
    let members = crate::team_members::MemberPass::prepare(
        state,
        &mut conn,
        &handle,
        kind,
        body.members.as_deref(),
    )
    .await?;
    // 🔒 The private access record, resolved under the SAME hold rule as the name and the bio:
    // an absent field keeps what is stored (an editor that submits a name and nothing else means
    // "leave the rest alone"), and an empty one clears it. Read from storage rather than from
    // `current` above because that read returns the public card, which deliberately does not
    // carry these columns at all.
    //
    // Validated HERE, before the screening pass, for the same reason the card fields are: a
    // refusal the regime was always going to make should not first spend a model call.
    let access = resolve_access(&mut conn, &body, &handle).await?;
    // Spec 031's nine facts, resolved and validated under the same rule, before any model call.
    let operated = crate::operated::OperatedPass::prepare(&mut conn, &body, &handle).await?;
    // ── the screening pass, OUTSIDE any transaction ───────────────────────────
    let mut log = ScreenLog::for_context(&ctx);
    let published = screen_card(
        state,
        &mut conn,
        &mut log,
        &handle,
        (display_name, bio, tagline, intake),
        (live_name, live_bio, live_tagline, live_intake),
    )
    .await?;
    log.links = screen_links(state, &mut conn, &log, &handle, &mut submitted, &live_links).await?;
    let operated = operated.screen(state, &mut conn, &mut log, &handle).await?;

    // ── one transaction ───────────────────────────────────────────────────────
    let mut tx = sqlx::Acquire::begin(&mut *conn)
        .await
        .map_err(service_unavailable)?;
    kind_still_holds(&mut tx, &handle, kind, body.kind.is_some()).await?;
    let before = locked_before(&mut tx, &handle, &ctx).await?;
    // The SCREENED values, not the submitted ones: a held name or bio never reaches the row at
    // all, so the card can only ever hold published bytes (D85 fail-closed). Writing the raw
    // values here and filtering on read would publish held text to anything that read the row
    // directly — which is the whole failure `store::profile`'s gate exists to prevent.
    store::upsert_profile(
        &mut tx,
        &handle,
        &store::NewProfile::new(
            kind,
            published.display_name.as_deref(),
            published.bio.as_deref(),
        )
        .with_tagline(published.tagline.as_deref())
        .with_intake(published.intake.as_deref())
        .with_concurrency(concurrency),
    )
    .await
    .map_err(unprocessable)?;
    // The access record and spec 031's facts ride the same transaction as the card they belong
    // to, and AFTER it: both are UPDATEs on a row `upsert_profile` may have just created, so a
    // seller configuring them on their very first save writes every half or none.
    write_beside_card(&mut tx, &handle, &access, operated).await?;
    // The returned rows are kept because `log.settle` pairs each screening
    // verdict with the row id `replace_links` just settled on — that pairing has to happen inside
    // this transaction. The RESPONSE is still built from the re-read below.
    let saved = store::replace_links(&mut tx, &handle, &submitted, now)
        .await
        .map_err(unprocessable)?;

    let withdrew = log
        .settle(state, &mut tx, &handle, &live_links, &saved, now)
        .await?;
    let members_filed = members.apply(state, &mut tx, &handle, kind, now).await?;
    let filed = log.filed() || withdrew > 0 || members_filed;
    if !finish_in_context(&mut tx, &handle, &ctx, before.as_ref(), filed, now).await? {
        tx.rollback().await.map_err(service_unavailable)?;
        let card = saved_card_response(&mut conn, &handle, now, &log, &access).await?;
        return Ok((card, false));
    }
    tx.commit().await.map_err(service_unavailable)?;

    // Re-read rather than reconstructed. The write bumped the version and the row already knew
    // about a picture this request never mentioned; a hand-built `ProfileRow` would hand the
    // dashboard version 0 and no avatar, and the page would then emit a stale asset URL for
    // exactly the request that was supposed to refresh it.
    //
    // This is the OWNER's read, not `store::profile`: the seller must see their own held links
    // (with the notice `saved_card_json` attaches) rather than watch them vanish from the editor,
    // which is what the public gate would do here.
    saved_card_response(&mut conn, &handle, now, &log, &access)
        .await
        .map(|card| (card, true))
}

/// Files one screening, or withdraws what it replaces when it is a replay and files nothing. Returns how
/// many versions were withdrawn.
async fn write_record(
    state: &AppState,
    tx: &mut sqlx::PgConnection,
    submission: &NewSubmission,
    decision: &Decision,
    now: OffsetDateTime,
) -> Result<usize, (StatusCode, String)> {
    if decision.is_replay() {
        return crate::moderation::withdraw_replaced(tx, submission, decision, now).await;
    }
    crate::moderation::record(state, tx, submission, decision, now).await?;
    Ok(0)
}

impl ScreenLog {
    /// Whether this pass FILED anything for review — a save that did is never a no-op, even when the
    /// card it leaves behind looks unchanged (a held field keeps the live value). Withdrawals are
    /// counted where they happen ([`Self::settle`]), because an unchanged field always asks for one
    /// and only an affected row means anything changed.
    ///
    /// A REPLAY files nothing ([`crate::moderation::record`] writes no row for one), so it does not
    /// count: bytes a person already rejected, or bytes already waiting in an open review, leave
    /// the queue exactly as it was. Counting them made a re-statement of a rejected field a new
    /// version and a new audit row on every put, for ever — and a replayed APPROVAL needs no help
    /// from this count, because it changes the card, which the fingerprint sees.
    fn filed(&self) -> bool {
        let fresh = |decision: &Decision| !decision.is_replay();
        self.recorded.iter().any(|(_, decision)| fresh(decision))
            || self.links.iter().any(|link| {
                link.url.as_ref().is_some_and(fresh)
                    || link
                        .label
                        .as_ref()
                        .is_some_and(|(_, decision)| fresh(decision))
                    || link.label_cleared
            })
    }

    /// Applies this pass inside the caller's transaction: **withdrawals first, records second**.
    ///
    /// The order is the whole correctness argument. `withdraw_open` supersedes every open version
    /// of a surface+subject, so running it after the records would supersede the revision this very
    /// save just filed. Both run INSIDE the transaction that performed the write, so a withdrawal
    /// that could not be recorded rolls the save back rather than leaving withdrawn bytes
    /// decidable.
    ///
    /// # Errors
    /// `503` on a storage failure, which the caller must let roll the whole save back.
    async fn settle(
        &self,
        state: &AppState,
        tx: &mut sqlx::PgConnection,
        handle: &str,
        live: &[LinkRow],
        saved: &[LinkRow],
        now: OffsetDateTime,
    ) -> Result<usize, (StatusCode, String)> {
        // How many held revisions this pass actually withdrew: a save that withdrew one changed the
        // review queue even when the card it leaves behind is the same, so it is never a no-op.
        let mut withdrew = 0;
        for item in &self.withdrawn {
            withdrew +=
                crate::moderation::withdraw(tx, item.surface, &item.subject_id, now).await?;
        }
        withdrew += self.withdraw_removed_links(tx, live, saved, now).await?;
        withdrew += self.record_all(state, tx, handle, saved, now).await?;
        Ok(withdrew)
    }

    /// Writes every screening record inside the caller's transaction, so a hold that could not be
    /// recorded rolls the whole save back rather than becoming a silent publish.
    ///
    /// A link's submission is keyed on the row id `replace_links` just settled on — **not** on the URL —
    /// so a staff approval publishes that exact row rather than searching for a destination that may
    /// since have moved position or been re-entered by somebody else. That id is not stable across a
    /// remove-and-re-add, which is why every record here also names its **owner**: the replay in
    /// [`crate::moderation::decide`] falls back to `(surface, subject_owner, digest)` when the exact
    /// subject is gone, and without it a reviewer's rejection would be undone by the seller
    /// re-typing the same URL.
    ///
    /// The label rides on a derived subject ([`store::label_subject`]) because
    /// `p_moderation.submission` permits one open version per `(surface, subject_id)` and a held label
    /// must not supersede a held destination.
    ///
    /// Returns how many waiting versions a replay withdrew.
    async fn record_all(
        &self,
        state: &AppState,
        tx: &mut sqlx::PgConnection,
        handle: &str,
        saved: &[LinkRow],
        now: OffsetDateTime,
    ) -> Result<usize, (StatusCode, String)> {
        let links = &self.links;
        let mut withdrew = 0;
        for (submission, decision) in &self.recorded {
            withdrew += write_record(state, tx, submission, decision, now).await?;
        }
        for (index, screen) in links.iter().enumerate() {
            let Some(row) = saved.get(index) else {
                continue;
            };
            if let Some(decision) = screen.url.as_ref() {
                let submission =
                    NewSubmission::new(Surface::ExternalLink, "link", &row.id, &row.url)
                        .owned_by(handle);
                withdrew += write_record(state, tx, &submission, decision, now).await?;
            }
            if let Some((text, decision)) = screen.label.as_ref() {
                let submission = NewSubmission::new(
                    Surface::ExternalLink,
                    "link.label",
                    store::label_subject(&row.id),
                    text.as_str(),
                )
                .owned_by(handle);
                withdrew += write_record(state, tx, &submission, decision, now).await?;
            }
        }
        Ok(withdrew)
    }

    /// Withdraws every open submission a link no longer has a submitter behind.
    ///
    /// Two cases, same reasoning as the fields:
    ///
    ///  - **a removed link.** `replace_links` deletes the row, so nothing downstream can publish it —
    ///    but the held submission stays `held`, keeps its review row, and burns an SLA on content that
    ///    no longer has anywhere to go. Both parts go: the destination and the label that hung off it.
    ///  - **a cleared label** on a link that survived. The seller deleted the words; a reviewer must
    ///    not put them back days later.
    async fn withdraw_removed_links(
        &self,
        tx: &mut sqlx::PgConnection,
        live: &[LinkRow],
        saved: &[LinkRow],
        now: OffsetDateTime,
    ) -> Result<usize, (StatusCode, String)> {
        let links = &self.links;
        let mut withdrew = 0;
        for row in live {
            if saved.iter().any(|kept| kept.id == row.id) {
                continue;
            }
            withdrew +=
                crate::moderation::withdraw(tx, Surface::ExternalLink, &row.id, now).await?;
            withdrew += crate::moderation::withdraw(
                tx,
                Surface::ExternalLink,
                &store::label_subject(&row.id),
                now,
            )
            .await?;
        }
        for (index, screen) in links.iter().enumerate() {
            let Some(row) = saved.get(index) else {
                continue;
            };
            if screen.label_cleared {
                withdrew += crate::moderation::withdraw(
                    tx,
                    Surface::ExternalLink,
                    &store::label_subject(&row.id),
                    now,
                )
                .await?;
            }
        }
        Ok(withdrew)
    }
}

/// The editor's response: the card as it now stands, plus which of the seller's own fields are
/// waiting on a review.
///
/// Which fields, and **not why** (spec 019 US3 AC4 / FR-026): no categories, no model, no queue
/// position. A submitter who could read the classifier's reasoning could iterate against it.
fn saved_card_json(
    card: &ProfileRow,
    saved: &[LinkRow],
    recent: &ClickCounts,
    log: &ScreenLog,
) -> serde_json::Value {
    let mut value = card_json(card, saved, Some(recent));
    let waiting: Vec<&str> = log
        .recorded
        .iter()
        .filter(|(_, decision)| !decision.publishes())
        .map(|(submission, _)| submission.surface.as_str())
        .chain(
            // A held LABEL is as much a waiting revision as a held destination, and the seller
            // who typed it is owed the same notice.
            log.links
                .iter()
                .flat_map(|screen| {
                    screen
                        .url
                        .iter()
                        .chain(screen.label.iter().map(|(_, decision)| decision))
                })
                .filter(|decision| !decision.publishes())
                .map(|_| Surface::ExternalLink.as_str()),
        )
        .collect();
    if let Some(first) = waiting.first() {
        let surface = Surface::parse(first).unwrap_or(Surface::ProfileBio);
        value["held"] = serde_json::json!(waiting);
        value["notice"] = serde_json::json!(crate::moderation::held_message(surface));
    }
    value
}

/// POST `/v1/my/links/{id}/verify` — begin Connect-to-verify for one of the session's links.
///
/// # Why this refuses rather than pretends
///
/// D58 makes the checkmark something a seller EARNS. On a deployment with no OAuth app there is
/// nothing to earn it through, and the only two honest answers are "go here" and "this is not
/// available" — never a mark issued locally so the flow can be demonstrated. The refusal names
/// the missing configuration, because the person who will read it is an operator.
///
/// There are TWO ways to be unable to finish, and this route refuses on both. The second is the
/// one that is easy to miss: a deployment that HAS an OAuth app still cannot complete, because
/// this build has no code exchange and no callback route ([`verify::ConnectConfig::can_complete`]).
/// Handing that deployment an authorize URL would send a seller to GitHub, take their consent,
/// and return them to a 404 — a round trip that spends trust and issues nothing. So readiness is
/// asked as well as configuration.
///
/// # Errors
/// `401` without a session; `409` before a handle is claimed; `404` when the link is not the
/// session's or is not a kind this provider verifies; `503` when the deployment has no OAuth app,
/// or has one this build cannot complete the flow against.
pub async fn start_verify(
    State(state): State<AppState>,
    Path(link_id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Console-only for the same reason as the save above: the verified mark is a claim about
    // identity made to every buyer who reads the card, and it is the person's to make.
    let account =
        crate::auth::console_account(&state, &headers, "verify a link on your profile").await?;
    let Some(handle) = account.handle else {
        return Err((
            StatusCode::CONFLICT,
            "claim a handle first: verification proves the links on your card".to_owned(),
        ));
    };
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };

    // The link must be the session's own AND of a kind a provider verifies. Checked before the
    // configuration is consulted, so a caller probing other people's link ids gets the same `404`
    // whether or not this deployment can verify anything.
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // The OWNER's read, not the public one. This is a `/v1/my` route, and a link whose screening
    // is still pending is the seller's own link — reading it through the published-only gate would
    // answer "no such link" for a row they can see in their editor, which reads as data loss
    // rather than as a hold. Proving you own a destination and publishing it are separate
    // questions: the badge still only renders on a card the gate lets through.
    let (_, links) = store::owner_profile(&mut conn, &handle)
        .await
        .map_err(service_unavailable)?
        .ok_or((StatusCode::NOT_FOUND, "no such link".to_owned()))?;
    let link = links
        .iter()
        .find(|row| row.id == link_id)
        .ok_or((StatusCode::NOT_FOUND, "no such link".to_owned()))?;
    if link.kind != verify::Provider::GitHub.link_kind() {
        return Err((
            StatusCode::NOT_FOUND,
            "only a GitHub link can be verified today".to_owned(),
        ));
    }

    let Some(config) = state.github_connect.as_ref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "connecting a GitHub account is not configured on this deployment, so no link can be \
             verified here. Nothing has been marked verified. An operator enables it by setting \
             EVER_NOW_GITHUB_CLIENT_ID and EVER_NOW_GITHUB_CLIENT_SECRET for an OAuth app whose callback \
             is this site's."
                .to_owned(),
        ));
    };

    // Configured is not the same as able. Asked BEFORE a state token is minted, because a token
    // minted for an attempt that cannot happen is a value nothing will ever compare.
    if !config.can_complete() {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            verify::ConnectConfig::incomplete_reason().to_owned(),
        ));
    }

    // The state token is minted per attempt and returned to the caller, which stores it against
    // the session and compares it on the way back. Minting it here and remembering it nowhere
    // would be a CSRF parameter that proves nothing.
    let state_token = ulid::Ulid::new().to_string();
    Ok(Json(serde_json::json!({
        "provider": config.provider().as_str(),
        "link_id": link.id,
        "state": state_token,
        "authorize_url": config.authorize_url(&state_token),
    })))
}

/// Why a request to `/out/{id}` is sent on its way WITHOUT being counted, when it is.
///
/// Three shapes of request are a fetch of the link rather than a reader arriving at the seller:
///
///  - `HEAD` — a client asking where the link goes without going there: a link checker, an
///    unfurler probing the content type before it commits to a download.
///  - A declared prefetch or prerender: `Sec-Purpose: prefetch` (Chromium's speculation rules),
///    `Purpose: prefetch` (Safari, and the routers that prefetch on hover), `X-Moz: prefetch`
///    (Firefox) and `X-Purpose: preview` (Safari's top-sites preview). The browser fetched the
///    redirect because the pointer paused over the link; nobody has necessarily clicked.
///  - A self-declared crawler or link-preview fetcher: an agent string naming itself a bot,
///    crawler or spider, or one of the chat unfurlers that do not (`facebookexternalhit`,
///    `WhatsApp`, `Embedly`, the `…Preview` fetchers). `robots.txt` already disallows `/out/`,
///    so a crawler here is one that ignored it, and an unfurler fetches every link pasted into a
///    chat window whether or not anybody follows it.
///
/// This decides only whether the ledger moves. Every one of these is redirected exactly as a
/// counted click is (D33 §3: the exit is never obstructed), and an agent buyer following the
/// link — `curl`, `python-requests`, `ChatGPT-User`, a headless browser — matches none of these
/// marks and counts like a person, which is the parity D62 asks for. The trade is written down so
/// it is not rediscovered: an agent that names itself a bot is redirected and not counted, a
/// seller loses that one count, and in exchange a rank's telemetry cannot be inflated by pasting
/// the link into Slack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Uncounted {
    /// `HEAD`: where does this go, not take me there.
    Head,
    /// A `Sec-Purpose` / `Purpose` / `X-Purpose` / `X-Moz` header declaring a speculative fetch.
    Prefetch,
    /// A user agent that names itself a crawler, spider, bot or link unfurler.
    Crawler,
}

/// The headers browsers declare a speculative fetch in, and the values that mean one.
const PURPOSE_HEADERS: [&str; 4] = ["sec-purpose", "purpose", "x-purpose", "x-moz"];
const PURPOSE_MARKS: [&str; 3] = ["prefetch", "prerender", "preview"];

/// Substrings (lower-case) of a user agent that mark a crawler or an unfurler.
///
/// Deliberately the self-declared set and nothing cleverer: `Googlebot`, `Bingbot`, `GPTBot`,
/// `ClaudeBot`, `Slackbot`, `Twitterbot`, `Discordbot`, `LinkedInBot`, `TelegramBot`, `Applebot`,
/// `Bytespider`, `Yahoo! Slurp`, `SkypeUriPreview`.
///
/// These marks are checked AFTER [`USER_TRIGGERED_MARKS`], and the order is the whole point: a
/// bare `bot` substring cannot tell `GPTBot` from the contact URL inside `ChatGPT-User`, which
/// really does read `…; ChatGPT-User/1.0; +https://openai.com/bot)`. Matching on this list first
/// silently discarded the clicks of the agent buyers D62 makes first-class.
/// Substrings (lower-case) that mark an agent fetching because a PERSON asked it to, right now.
///
/// These are exempt from [`CRAWLER_MARKS`] and counted like any other visitor. The distinction is
/// not vendor politeness, it is what the click MEANS: `GPTBot` is indexing the web and nobody is
/// waiting on it, while `ChatGPT-User` is fetching this link because a buyer just asked about this
/// seller. That second request is precisely the referral the rank lane sells (D33 §5), and D62
/// rules an agent buyer reads the same profile a person does — so it counts the same too.
///
/// The list is exact agent names, never a loose word: an unrecognised agent falls through to the
/// mark list, which is the safe direction. A vendor that adds a user-triggered agent gets added
/// here when we learn its name; until then its clicks are lost, which is the same trade the mark
/// list already makes in the other direction and is written down for the same reason.
const USER_TRIGGERED_MARKS: [&str; 3] = ["chatgpt-user", "claude-user", "perplexity-user"];

const CRAWLER_MARKS: [&str; 8] = [
    "bot",
    "crawl",
    "spider",
    "slurp",
    "facebookexternalhit",
    "whatsapp",
    "embedly",
    "preview",
];

/// The reason this request is not counted, or `None` for a click.
pub(crate) fn uncounted(method: &Method, headers: &HeaderMap) -> Option<Uncounted> {
    if method == Method::HEAD {
        return Some(Uncounted::Head);
    }
    let lower = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_ascii_lowercase)
    };
    let declared = PURPOSE_HEADERS.iter().any(|name| {
        lower(name).is_some_and(|value| PURPOSE_MARKS.iter().any(|mark| value.contains(mark)))
    });
    if declared {
        return Some(Uncounted::Prefetch);
    }
    let agent = lower(header::USER_AGENT.as_str()).unwrap_or_default();
    // Before the mark list, never after: several user-triggered agents carry a `+…/bot` contact
    // URL that the mark list would otherwise read as a self-declaration.
    if USER_TRIGGERED_MARKS.iter().any(|mark| agent.contains(mark)) {
        return None;
    }
    if CRAWLER_MARKS.iter().any(|mark| agent.contains(mark)) {
        return Some(Uncounted::Crawler);
    }
    None
}

/// GET `/out/{id}` — record the click, then 302 to the destination.
///
/// 302 rather than 301 on purpose: a permanent redirect gets cached by browsers and
/// intermediaries, and every cached hop is a click the counter never sees — plus a destination
/// that cannot be corrected after an edit. `no-store` for the same reason, `Pragma: no-cache` for
/// the intermediaries that predate it, and `X-Robots-Tag: noindex, nofollow` because a redirector
/// is not a page (spec 018 FR-067; `robots.txt` already disallows `/out/`).
///
/// # Every request redirects; not every request counts
///
/// D33 §3 forbids friction on the outbound click, so there is no `429` here and never will be.
/// What is governed is the COUNT, three ways, each of which redirects identically:
///
///  1. A request that is not a click at all — a `HEAD`, a declared prefetch, a self-declared
///     crawler ([`uncounted`]) — is answered from [`store::destination`], which writes nothing.
///  2. The visitor is identified for the dedupe window only — a day-scoped hash of the origin the
///     trusted proxy observed and the user agent, [`store::visitor_key`] — and a repeat inside
///     the window is sent on its way exactly as a counted click is.
///  3. A click above the per-link burst ceiling, likewise.
///
/// No cookie is set and no JavaScript is needed, so an agent following the link over `curl`
/// counts the same way a browser does.
///
/// The counting runs in a transaction because [`store::click`] locks the link row to make the
/// dedupe exact under a burst; the redirect is only answered once that commit lands, so "counted"
/// and "redirected" cannot disagree in the direction that inflates the seller's number.
///
/// # Errors
/// `503` without a database; `404` for an id that never existed, was since replaced, or is held
/// — the same answer for all three, so the route cannot be used to probe for held links.
pub async fn out(
    State(state): State<AppState>,
    Path(id): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Result<impl IntoResponse, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let url = if uncounted(&method, &headers).is_some() {
        // Owed the redirect, not the row: the same published-only read, and nothing written.
        store::destination(&mut conn, &id)
            .await
            .map_err(service_unavailable)?
    } else {
        let now = OffsetDateTime::now_utc();
        let visitor = store::visitor_key(
            now.date(),
            crate::checkout::client_origin(&headers).as_deref(),
            headers
                .get(header::USER_AGENT)
                .and_then(|value| value.to_str().ok()),
        );
        let mut tx = sqlx::Acquire::begin(&mut *conn)
            .await
            .map_err(service_unavailable)?;
        let through = store::click(&mut tx, &id, Some(&visitor), now)
            .await
            .map_err(service_unavailable)?;
        tx.commit().await.map_err(service_unavailable)?;
        through.map(|through| through.url)
    };
    let Some(url) = url else {
        return Err((StatusCode::NOT_FOUND, "no such link".to_owned()));
    };
    Ok((
        StatusCode::FOUND,
        [
            (header::LOCATION, url),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::PRAGMA, "no-cache".to_owned()),
            (
                HeaderName::from_static("x-robots-tag"),
                "noindex, nofollow".to_owned(),
            ),
        ],
    ))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        reason = "an unexpected value is the assertion under test"
    )]

    use axum::http::{HeaderMap, Method};

    use super::{Uncounted, uncounted};

    fn with(name: &'static str, value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(name, value.parse().expect("a header value the test wrote"));
        headers
    }

    fn agent(value: &str) -> HeaderMap {
        with("user-agent", value)
    }

    #[test]
    fn a_head_is_a_question_and_not_a_click() {
        let browser = agent("Mozilla/5.0 (X11; Linux x86_64) Chrome/128");
        assert_eq!(uncounted(&Method::HEAD, &browser), Some(Uncounted::Head));
        // THE CONTROL: the same headers under GET are a click.
        assert_eq!(uncounted(&Method::GET, &browser), None);
    }

    /// Every header a browser declares a speculative fetch in, in the value each one sends.
    #[test]
    fn a_declared_prefetch_is_not_a_click() {
        for (name, value) in [
            ("sec-purpose", "prefetch"),
            ("sec-purpose", "prefetch;prerender"),
            ("sec-purpose", "prefetch;anonymous-client-ip"),
            ("purpose", "prefetch"),
            ("x-moz", "prefetch"),
            ("x-purpose", "preview"),
            ("Sec-Purpose", "Prefetch"),
        ] {
            let mut headers = agent("Mozilla/5.0 hovering");
            headers.insert(name, value.parse().expect("a header value"));
            assert_eq!(
                uncounted(&Method::GET, &headers),
                Some(Uncounted::Prefetch),
                "{name}: {value}"
            );
        }
        // A purpose header with a value that means nothing here does not exempt the request.
        assert_eq!(uncounted(&Method::GET, &with("purpose", "navigate")), None);
    }

    /// The line the mark list is drawn on: self-declared crawlers and unfurlers on one side,
    /// people and the agents acting for them on the other.
    #[test]
    fn a_self_declared_crawler_is_not_a_click_and_an_agent_acting_for_a_user_is() {
        for crawler in [
            "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
            "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)",
            "Slackbot-LinkExpanding 1.0 (+https://api.slack.com/robots)",
            "Twitterbot/1.0",
            "Mozilla/5.0 (compatible; Discordbot/2.0; +https://discordapp.com)",
            "facebookexternalhit/1.1 (+http://www.facebook.com/externalhit_uatext.php)",
            "WhatsApp/2.23.20.0 A",
            "LinkedInBot/1.0 (compatible; Mozilla/5.0; Apache-HttpClient +http://www.linkedin.com)",
            "TelegramBot (like TwitterBot)",
            "Mozilla/5.0 (compatible; GPTBot/1.2; +https://openai.com/gptbot)",
            "Mozilla/5.0 (compatible; ClaudeBot/1.0; +claudebot@anthropic.com)",
            "Mozilla/5.0 (compatible; Bytespider; spider-feedback@bytedance.com)",
            "Mozilla/5.0 (compatible; Yahoo! Slurp; http://help.yahoo.com/help/us/ysearch/slurp)",
            "Mozilla/5.0 (Windows NT 6.1; WOW64) SkypeUriPreview Preview/0.5",
            "Embedly (+https://embed.ly)",
            "Mozilla/5.0 (compatible; AhrefsBot/7.0; +http://ahrefs.com/robot/)",
        ] {
            assert_eq!(
                uncounted(&Method::GET, &agent(crawler)),
                Some(Uncounted::Crawler),
                "{crawler}"
            );
        }
        for person_or_agent in [
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36",
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1",
            "Mozilla/5.0 (X11; Linux x86_64; rv:130.0) Gecko/20100101 Firefox/130.0",
            "curl/8.7.1",
            "Wget/1.21.4",
            "python-requests/2.32.3",
            "python-httpx/0.27.0",
            "node",
            "Go-http-client/2.0",
            "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; ChatGPT-User/1.0; +https://openai.com/bot)",
            "Claude-User/1.0",
            "Perplexity-User/1.0",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/128.0.0.0 Safari/537.36",
        ] {
            assert_eq!(
                uncounted(&Method::GET, &agent(person_or_agent)),
                None,
                "{person_or_agent}"
            );
        }
    }

    /// No agent string at all is a click: bots share the empty dedupe key and the window handles
    /// them, and refusing to count the anonymous would refuse the plainest `curl` there is.
    #[test]
    fn no_user_agent_at_all_still_counts() {
        assert_eq!(uncounted(&Method::GET, &HeaderMap::new()), None);
    }
}
