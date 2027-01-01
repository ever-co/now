// SPDX-License-Identifier: Apache-2.0
//! The seller market endpoints: what a purchase surface reads, and where a bid lands.
//!
//! Every response that could lead to money carries the **concrete slot datetime** (D36, spec 003
//! US0) — the control test below proves the field cannot quietly vanish. Bids run the whole loop
//! in one transaction: lock, decide, persist, apply the effects through the host, commit.
//!
//! **Authentication is required by D77.** A presented session pins listing mutations to the
//! session's own handle (`require_own_handle`), and every bid books to the authenticated account.
//! `EVER_NOW_REQUIRE_AUTH` is retained as a launch assertion, not an enable switch: absent or `1` is
//! closed; every other explicit value refuses boot. Tests may set state false only to preserve the
//! former anonymous behavior as a known-bad control.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use ever_now_core::{Currency, Money};
use ever_now_plugin_auction::engine::{AuctionPolicy, BidRequest};
use ever_now_plugin_auction::fixed::{BillingMode, HourOffer, ListingMode, Offer, Pricing};
use ever_now_plugin_auction::listing::Source;
use ever_now_plugin_auction::pool::{self, Settlement};
use ever_now_plugin_auction::{MANIFEST, floor, service, store};
use serde::Deserialize;
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};

use crate::AppState;
use crate::auth::{DeferredJson, body_after_authority};

/// A bid, as posted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BidBody {
    /// Who bids. Caller-supplied until auth lands — see the module note.
    pub bidder: String,
    /// The bid in minor units. Fees are computed on top (D32), never included here.
    pub amount_minor: i64,
    /// ISO-4217 code; must match the listing's currency (D72: no conversion anywhere).
    pub currency: String,
    /// The caller's idempotency key (FR-4). Reuse on retry, never regenerate.
    pub idempotency_key: String,
}

/// A listing, as created or updated by its seller.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListingBody {
    /// The slot length on offer, in whole minutes (the preset ladder is validated upstream by
    /// the UI; the API accepts any positive block the schema allows).
    pub block_minutes: i64,
    /// The floor in minor units.
    pub floor_minor: i64,
    /// ISO-4217 code.
    pub currency: String,
    /// "Start after" offset in minutes; capped at one block by the schema (D36).
    #[serde(default)]
    pub lead_minutes: i64,
    /// "Paid after work" (D40, spec 005): capture at sale, settle at release.
    #[serde(default)]
    pub escrow: bool,
    /// When a sold slot starts: `queue` (after the slots already sold) or `operator_slots` (at the
    /// first free window the seller pushed, spec 034 FR-038). Absent keeps what is stored.
    #[serde(default)]
    pub start_rule: Option<String>,
    /// How the listing is sold (spec 037): `auction` (the floor, ratcheted by every sale, D9) or
    /// `fixed_price` (an hourly list price and its offers, never ratcheted, D122). Absent keeps
    /// the stored mode and every term below; present, the four are written together, wholesale.
    #[serde(default)]
    pub mode: Option<String>,
    /// The hourly list price in minor units — required for `fixed_price`. For `auction` it is
    /// optional and is the seller's standard price, shown beside the floor and never sold at
    /// (spec 049).
    #[serde(default)]
    pub list_price_minor: Option<i64>,
    /// Up to five hour-block offers, replacing the stored ones; the one-block offer at list price
    /// is always there and is not listed. Every offer must reach the minimum sale (D55).
    #[serde(default)]
    pub offers: Option<Vec<OfferBody>>,
    /// `team_rate` (the list price is the team's rate) or `per_member` (each member's own rate —
    /// refused until reports can be paid by member, FR-020). Absent or `null` is none.
    #[serde(default)]
    pub billing_mode: Option<String>,
    /// Whether the listing offers a trial (spec 040). Absent keeps what is stored; `true` needs
    /// `trial_hours` beside it.
    #[serde(default)]
    pub trial_offered: Option<bool>,
    /// How many whole hours the trial lasts, 1–4.
    #[serde(default)]
    pub trial_hours: Option<i16>,
    /// `block` (the seller is paid the whole sale) or `pool` (paid as the hours are used and
    /// reported, spec 039). A pool needs a workspace, a fixed price and no escrow. Absent keeps what
    /// is stored.
    #[serde(default)]
    pub settlement: Option<String>,
    /// How many days a pool's hours can be used, 30–365; 90 when `settlement: pool` names none.
    #[serde(default)]
    pub pool_validity_days: Option<i32>,
}

/// One hour-block offer, as a seller writes it (spec 037 FR-006).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OfferBody {
    /// The block's length in whole hours, 1–1000.
    pub hours: i32,
    /// The seller's discount in basis points, 0–9000 (at most 90 %). Absent is none.
    #[serde(default)]
    pub discount_bps: i32,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// A listing mutation must be the session's OWN handle.
///
/// Launch is session-required by D77: a caller with no credential is `401`, and a signed-in user
/// still cannot mutate a listing that is not theirs. The state flag exists so tests can retain an
/// equal-and-opposite known-bad control; runtime configuration cannot select that posture.
async fn require_own_handle(
    state: &AppState,
    headers: &axum::http::HeaderMap,
    seller: &str,
) -> Result<(), (StatusCode, String)> {
    let Some(account) = crate::auth::request_account(state, headers).await? else {
        // A PRESENTED-but-dead session is a 401 in BOTH postures, never a fall-through to the open
        // path — the same rule the bid and claim lanes hold. Treating an expired cookie as "no
        // credential" would silently demote a signed-in seller to the anonymous lane and let the
        // edit land anyway, which is exactly the quiet demotion those lanes refuse.
        if crate::auth::presents_credential(headers) {
            return Err((
                StatusCode::UNAUTHORIZED,
                "your session has ended: sign in again".to_owned(),
            ));
        }
        if state.require_auth {
            return Err(crate::auth::gate_closed("manage a listing"));
        }
        return Ok(());
    };
    // D78 §2. A suspended seller may still READ their page; they may not change what it
    // offers, because a listing is an offer to take money.
    if let Some(refusal) = crate::auth::refuse_suspended(&account, "manage a listing") {
        return Err(refusal);
    }
    match account.handle.as_deref() {
        Some(handle) if handle == seller => Ok(()),
        Some(handle) => Err((
            StatusCode::FORBIDDEN,
            format!("you sell under `{handle}`, not `{seller}`"),
        )),
        None => Err((
            StatusCode::FORBIDDEN,
            "claim your handle before listing (POST /v1/handles/claim)".to_owned(),
        )),
    }
}

/// GET `/v1/sellers/{seller}/market` — the state any purchase surface renders.
///
/// # Errors
/// `503` without a database; `404` for an unknown seller.
pub async fn market(
    State(state): State<AppState>,
    Path(seller): Path<String>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    // A deactivated seller (spec 034 US9.2) lists nothing as far as any buyer can tell — the same
    // `404` as a seller with no listing.
    if crate::seller_workspace::is_deactivated(&mut conn, &seller)
        .await
        .map_err(service_unavailable)?
    {
        return Err((
            StatusCode::NOT_FOUND,
            format!("seller `{seller}` lists no time"),
        ));
    }
    // The seller's concurrency, handed to the auction plugin (spec 037 FR-017): a fixed-price
    // listing's next start is the earliest of that many lanes. The plugin reads no profile table.
    let concurrency = ever_now_plugin_profiles::store::concurrency(&mut conn, &seller)
        .await
        .map_err(service_unavailable)?;
    // Read path, but market_state locks the listing row briefly; acceptable at this stage and
    // correct under concurrent bids.
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let view = service::market_state_with(
        &mut tx,
        &seller,
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
        concurrency,
    )
    .await
    .map_err(service_unavailable)?;
    tx.commit().await.map_err(service_unavailable)?;

    let Some(mut value) = view else {
        return Err((
            StatusCode::NOT_FOUND,
            format!("seller `{seller}` lists no time"),
        ));
    };

    // **What the seller IS, on the payload every purchase surface renders (D54, D62).**
    //
    // This is the field whose absence let a seller page describe an agent as a `Person`. The
    // page's own JSON-LD, its HTML and its markdown twin all read the seller's kind off the
    // profile card — and `GET /v1/profiles/{handle}` answers 404 for a seller who never wrote
    // one, which is the entire seeded corpus and every seller in their first hour. The boards
    // knew (they fall back to the segment the claim was paid into); the seller's own page did
    // not, so the surface a buyer actually stands on was the one surface that could not disclose
    // it. `crate::seller_kind` is that fallback, made readable by everyone.
    //
    // Composed HERE rather than inside `service::market_state`: the auction plugin owns
    // `p_auction` and must not read `p_profiles` or `p_ranks` (T4, no sibling edges). The API is
    // the composition layer, exactly as it is for `ranks`, `offer` and `track` on the profile.
    //
    // **Omitted, never defaulted.** A seller nobody has described carries no `kind` key at all,
    // and every reader treats that as "not stated" rather than as `human` — a default here is the
    // bug this field exists to fix, one layer down.
    if let Some(resolved) = crate::seller_kind::effective_or_silent(&mut conn, &seller).await {
        value["kind"] = serde_json::json!(resolved.kind);
        // Which of the two statements it is (D62's traceability): the seller's own write-once
        // declaration, or the segment of the first board they bought onto. A machine reader
        // deciding whether to trust a species is entitled to know which.
        value["kind_source"] = serde_json::json!(resolved.source);
    }
    // The trial they offer (spec 040 FR-019). Absent when they offer none, so a reader that has
    // never heard of trials reads the payload it always did.
    if let Some(trial) = crate::trials::offered(&mut conn, &seller, &state.trial_policy).await? {
        value["trial"] = trial;
    }

    Ok(Json(value))
}

/// Books a placed bid against the operator's key, in the placement's own transaction.
///
/// A no-op for a session-authenticated person, who is uncapped.
///
/// A REJECTED bid books nothing: it committed no hold and moved no money, and counting it would
/// let a busy auction exhaust an agent's day on purchases it never made. Everything else counts —
/// a leading bid holds real money, and it keeps counting until the rolling window rolls even if it
/// is outbid a minute later. That is the conservative direction, and the alternative would let the
/// cap be evaded by bidding, being outbid, and bidding again.
///
/// # Errors
/// `503` on storage failure.
async fn book_bid_against_key(
    tx: &mut sqlx::PgConnection,
    actor: Option<&crate::auth::Actor>,
    response: &serde_json::Value,
    amount_minor: i64,
    currency: &str,
    idempotency_key: &str,
) -> Result<(), (StatusCode, String)> {
    let Some(actor) = actor else { return Ok(()) };
    if response.get("outcome").and_then(serde_json::Value::as_str) == Some("rejected") {
        return Ok(());
    }
    crate::auth::book_key_spend(
        tx,
        actor,
        amount_minor,
        currency,
        "bid",
        Some(idempotency_key),
    )
    .await
}

/// POST `/v1/sellers/{seller}/bids` — buy-now or ascending bid, decided by the engine.
///
/// # Errors
/// `503` without a database; `404` for an unknown seller; `422` for a malformed amount or
/// currency; `409` when the money path refuses the decision's effects.
pub async fn place_bid(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: axum::http::HeaderMap,
    // `DeferredJson`, not `Json`, and the two comments below are the reason. Axum runs a body
    // extractor BEFORE the handler's first line, so while this read `Json<BidBody>` the body was
    // parsed — and rejected — ahead of both gates, and the ordering both comments describe was not
    // the ordering that ran. Parsed first, a malformed body with no
    // credential would answer `422 unknown field`, which is precisely the leak the gate comment says
    // cannot happen. See `crate::auth::DeferredJson`.
    body: crate::auth::DeferredJson<BidBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // ── the payment door comes BEFORE the sign-in door, and the order is the whole point ──
    //
    // Under a real rail a bid is placed by paying for it, and this lane would book a hold with no
    // payment behind it. Refused before the body is read, like the gate below.
    //
    // 🛑 It is refused before the CREDENTIAL check too, and the order matters. With the launch gate
    // on, a caller carrying nothing would otherwise get `401 sign in to bid` — a dead end that
    // names no way forward, on a deployment where the way forward needs no credential at all. The
    // checkout is the door an account is born through, so telling an anonymous caller to sign in
    // first is telling them to do the thing this route exists to make unnecessary.
    //
    // What this does NOT change: a caller who presents a credential and is refused still hears
    // `401` from the resolution below, because a dead session or a revoked key is a different fact
    // from an absent one — and where no rail exists there is no door to point at, so the gate
    // below answers exactly as it did.
    if state.checkout_required {
        return Err(crate::checkout_required());
    }
    // The closed lane refuses next, before the body is looked at: a credential-free caller must
    // not be able to learn which bodies would have been well-formed by reading the difference
    // between a 401 and a 422. Header-only, so it costs no database round trip. The nuanced
    // identity work still happens below — this is the one case that needs nothing from it.
    if state.require_auth && !crate::auth::presents_credential(&headers) {
        return Err(crate::auth::gate_closed("bid"));
    }
    // Only now is the body looked at. An authorised caller's refusal for a genuinely bad body is
    // unchanged byte for byte — it is Axum's own rejection, reported with its own status and text.
    // Only the precedence moved, which is what the two comments above always claimed.
    let body = crate::auth::body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let currency = Currency::from_code(&body.currency)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    if body.amount_minor <= 0 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a bid must be positive".to_owned(),
        ));
    }
    if body.idempotency_key.is_empty() || body.idempotency_key.len() > 128 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "an idempotency key must be 1–128 bytes".to_owned(),
        ));
    }

    // The identity seam (my.rs): an authed buyer bids as their account ULID, NO MATTER what the
    // body claims — body-supplied identity survives only in the known-bad test posture, and it
    // must never be able to act as an account. Both credential shapes count (Bearer for agents, the forwarded
    // cookie for browsers); a presented-but-dead session is `401`, not a quiet demotion to
    // guest, because the buyer believes this money moves under their account.
    let actor = crate::auth::request_actor(&state, &headers).await?;
    let bidder = match actor.as_ref() {
        Some(actor) => {
            let account = &actor.account;
            // D78 §2: suspension stops the buyer buying. This is the lane that sentence names.
            if let Some(refusal) = crate::auth::refuse_suspended(account, "bid") {
                return Err(refusal);
            }
            account.id.clone()
        }
        None if crate::auth::presents_credential(&headers) => {
            return Err((
                StatusCode::UNAUTHORIZED,
                "your session has ended: sign in again".to_owned(),
            ));
        }
        None => {
            // The guest lane. The flag that closes it has already refused this caller at the top
            // of the handler; this restates the refusal so the lane cannot be reopened by someone
            // moving that early check without reading how the two fit together.
            if state.require_auth {
                return Err(crate::auth::gate_closed("bid"));
            }
            if body.bidder.is_empty() || body.bidder.len() > 128 {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "a bid must name its bidder".to_owned(),
                ));
            }
            body.bidder
        }
    };

    let request = BidRequest {
        bidder,
        amount: Money::from_minor(body.amount_minor, currency),
        idempotency_key: body.idempotency_key.clone(),
        // The direct lane never carries a payment: under a real rail it is shut above, and under
        // the demo fake the fake authorises against nothing.
        rail_hold: None,
        buyer_fee: None,
    };

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    crate::seller_workspace::refuse_closed_seller(&mut conn, &seller).await?;

    // ── the operator's caps (D4, D96 §2) ──────────────────────────────────────────────────
    //
    // A session-authenticated person is uncapped: caps belong to keys. A key spends
    // only what its operator allowed, and the refusal happens BEFORE the transaction opens so a
    // refused purchase never touches the auction at all.
    if let Some(actor) = actor.as_ref() {
        crate::auth::refuse_over_cap(&mut conn, actor, body.amount_minor, currency.code()).await?;
    }

    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let placed = service::place_bid(
        &mut tx,
        &seller,
        &request,
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
    )
    .await
    .map_err(|error| match error {
        ever_now_core::EverNowError::NotFound { .. } => (StatusCode::NOT_FOUND, error.to_string()),
        other => (StatusCode::CONFLICT, other.to_string()),
    })?;
    apply_bid(&mut tx, &state, placed.effects).await?;

    book_bid_against_key(
        &mut tx,
        actor.as_ref(),
        &placed.response,
        body.amount_minor,
        currency.code(),
        &body.idempotency_key,
    )
    .await?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(placed.response))
}

/// Applies a bid's effects in the caller's transaction — after filling the sale event's facts that
/// live in other plugins' tables (spec 033 FR-005), so the row that commits is the whole fact.
async fn apply_bid(
    tx: &mut sqlx::PgConnection,
    state: &AppState,
    effects: ever_now_plugin_api::Effects,
) -> Result<(), (StatusCode, String)> {
    let effects = ever_now_checkout::sale_facts::fill(tx, effects)
        .await
        .map_err(service_unavailable)?;
    ever_now_plugin_host::apply(
        tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &state.money_scope,
        &effects,
    )
    .await
    .map(|_| ())
    .map_err(|error| (StatusCode::CONFLICT, error.to_string()))
}

/// A pause toggle (D43).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PauseBody {
    /// Paused: no auction opens, buy-now unavailable; profile, rank and links stay live.
    pub paused: bool,
}

/// A floor reset (D9): effective at the next auction boundary, never under a committed bid.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloorBody {
    /// The new floor in minor units.
    pub floor_minor: i64,
    /// ISO-4217 code; must match the listing.
    pub currency: String,
}

/// PUT `/v1/sellers/{seller}/pause` — pause or resume selling (D43).
///
/// # Errors
/// `503` without a database.
pub async fn set_paused(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: axum::http::HeaderMap,
    // Deferred so the CALLER is judged before the body is. As a bare `Json<PauseBody>` the
    // extractor ran in front of `require_own_handle`, so a stranger posting `{}` at another
    // seller's pause switch was told `422 missing field paused` — the wire shape of a control
    // they may not touch — instead of `401`.
    body: DeferredJson<PauseBody>,
) -> Result<StatusCode, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    require_own_handle(&state, &headers, &seller).await?;
    let body = body_after_authority(body)?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let before = listing_before(&mut tx, &seller).await?;
    store::set_paused(&mut tx, &seller, body.paused)
        .await
        .map_err(service_unavailable)?;
    publish_listing_change(&mut tx, &seller, before.as_ref(), Source::Console).await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The listing a route is about to change, locked, as [`publish_listing_change`] compares it — or
/// `None` when there is none, or when it is priced in a currency this build cannot name: the pause
/// still lands on such a row and a floor reset is refused as a mixed write (D72 §2), exactly as they
/// were before the event existed, so reading it must not be what refuses them.
///
/// # Errors
/// `503` on storage failure.
async fn listing_before(
    tx: &mut sqlx::PgConnection,
    seller: &str,
) -> Result<Option<store::ListingRow>, (StatusCode, String)> {
    match store::lock_listing(&mut *tx, seller).await {
        Ok(listing) => Ok(listing),
        Err(ever_now_core::EverNowError::Invalid(_)) => Ok(None),
        Err(other) => Err(service_unavailable(other)),
    }
}

/// Publishes `listing.updated` for whatever the caller's transaction changed in `seller`'s listing
/// since it locked `before` (spec 033 FR-015), with the seller's workspace composed in — and nothing
/// for a write that changed nothing. Called once, after the transaction's last listing write, by
/// every route that writes one: the seller's listing, pause and floor routes here, and the
/// workspace's listing, pause and deactivation routes.
///
/// # Errors
/// `503` on storage failure.
pub(crate) async fn publish_listing_change(
    tx: &mut sqlx::PgConnection,
    seller: &str,
    before: Option<&store::ListingRow>,
    source: Source,
) -> Result<(), (StatusCode, String)> {
    let event = match ever_now_plugin_auction::listing::changed(&mut *tx, seller, before, source)
        .await
    {
        Ok(Some(event)) => event,
        Ok(None) => return Ok(()),
        // A listing priced in a currency this build cannot name cannot be described in an event
        // (its terms would have to be guessed). Only a row written outside the routes can be one,
        // and the write itself stands, as it did before the event existed.
        Err(ever_now_core::EverNowError::Invalid(reason)) => {
            tracing::warn!(seller, %reason, "listing.updated not published: the listing is unreadable");
            return Ok(());
        }
        Err(other) => return Err(service_unavailable(other)),
    };
    let effects = ever_now_checkout::sale_facts::fill(
        &mut *tx,
        ever_now_plugin_api::Effects::none().event(event),
    )
    .await
    .map_err(service_unavailable)?;
    for effect in effects.as_slice() {
        if let ever_now_plugin_api::Effect::Event(event) = effect {
            ever_now_db::OutboxWriter::append(&mut *tx, event)
                .await
                .map_err(service_unavailable)?;
        }
    }
    Ok(())
}

/// The minimum-sale refusal both floor writers answer with.
///
/// The $5 minimum sale (D55) is checked when a floor is WRITTEN, not at bid time (spec 003 US1.3):
/// a buyer must never reach a checkout that cannot complete. It is one function for
/// `upsert_listing` and `reset_floor` because for as long as the check was inline in the first,
/// the second skipped it — a floor the settings form refused was accepted one route over and
/// applied at the next boundary, which is D9's "even $1" surviving the ruling that replaced it.
///
/// The value and the comparison are the auction plugin's (`floor::below_minimum_sale`, read
/// through `settings::minimum_sale`, the function the settings matrix greys its ladder with), so
/// the picker, both writers and the boundary that spends a pending reset cannot disagree about
/// which floor is in force. The comparison is currency-naive; `ever_now_plugin_auction::floor` says
/// why that is recorded rather than decided here.
fn refuse_below_minimum_sale(floor_minor: i64) -> Result<(), (StatusCode, String)> {
    let minimum = crate::settings::minimum_sale();
    if !floor::below_minimum_sale(floor_minor, minimum) {
        return Ok(());
    }
    // Written for the seller who just had a save refused, not for the filing system: this string
    // is handed to the web app by `signedCall` and rendered VERBATIM into the alert box beside the
    // form, so a ruling number here is a cross-reference to a document the reader cannot open. The
    // number is in the comment above, where the other citations in this file already live. The
    // figure is named because a refusal a seller cannot act on is a dead end.
    Err((
        StatusCode::UNPROCESSABLE_ENTITY,
        format!(
            "your floor is below the {} minimum sale. Raise it to at least that and save again. \
             Your profile stays listed and your links stay live in the meantime.",
            minimum.amount()
        ),
    ))
}

/// PUT `/v1/sellers/{seller}/floor` — reset the floor, effective next boundary (D9).
///
/// A reset under the minimum sale is refused exactly as the listing route refuses the same floor
/// (D55 replaced D9's "even $1"), and a reset in a currency other than the listing's is refused
/// rather than re-denominated (D72 §2). Neither is a silent `204`.
///
/// # Errors
/// `503` without a database; `422` for malformed values, a floor under the minimum sale, or a
/// currency other than the listing's.
pub async fn reset_floor(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: axum::http::HeaderMap,
    // Deferred for the same reason as `set_paused`: the caller first, the body second.
    body: DeferredJson<FloorBody>,
) -> Result<StatusCode, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    require_own_handle(&state, &headers, &seller).await?;
    let body = body_after_authority(body)?;
    let currency = Currency::from_code(&body.currency)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    if body.floor_minor < 0 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "a floor cannot be negative".to_owned(),
        ));
    }
    refuse_below_minimum_sale(body.floor_minor)?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let before = listing_before(&mut tx, &seller).await?;
    let recorded = store::reset_floor(
        &mut tx,
        &seller,
        Money::from_minor(body.floor_minor, currency),
    )
    .await
    .map_err(service_unavailable)?;
    match recorded {
        store::FloorReset::Recorded => {
            publish_listing_change(&mut tx, &seller, before.as_ref(), Source::Console).await?;
        }
        // `NoListing` answers as it always has; the reset had nothing to attach to.
        store::FloorReset::NoListing => {}
        // Returning drops the transaction uncommitted, so nothing was written.
        store::FloorReset::CurrencyMismatch { listing } => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                format!(
                    "your listing is priced in {listing}, so a floor reset has to be in {listing} \
                     too. Nothing was changed."
                ),
            ));
        }
    }
    tx.commit().await.map_err(service_unavailable)?;
    Ok(StatusCode::NO_CONTENT)
}

/// PUT `/v1/sellers/{seller}/listing` — create or update a listing.
///
/// # Errors
/// `503` without a database; `422` for malformed values.
pub async fn upsert_listing(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: axum::http::HeaderMap,
    // Deferred for the same reason as `set_paused`: the caller first, the body second.
    body: DeferredJson<ListingBody>,
) -> Result<StatusCode, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    require_own_handle(&state, &headers, &seller).await?;
    let body = body_after_authority(body)?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let before = store::lock_listing(&mut tx, &seller)
        .await
        .map_err(service_unavailable)?;
    upsert_listing_for(&mut tx, &seller, &body).await?;
    crate::trials::write_offer(
        &mut tx,
        &seller,
        body.trial_offered,
        body.trial_hours,
        &state.trial_policy,
    )
    .await?;
    publish_listing_change(&mut tx, &seller, before.as_ref(), Source::Console).await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(StatusCode::NO_CONTENT)
}

/// The listing write itself, inside the caller's transaction, for a caller whose authority over
/// `seller` is already decided.
///
/// Two surfaces reach it (spec 034 FR-023): the seller's own `PUT /v1/sellers/{seller}/listing`
/// above and the seller workspace's `PUT /v1/seller-workspace/accounts/{id}/listing`. Both run this
/// — the minimum sale (D55), the round freeze (spec 017 FR-027) and the same store write — so a
/// price Ever Ops pushes and one the console saves are checked against exactly the same rules. The
/// transaction is the caller's so the workspace route can write its audit row in it (FR-050).
///
/// # Errors
/// `422` for malformed values or a floor under the minimum sale; `409` while a round owns the terms;
/// `503` on storage failure.
pub(crate) async fn upsert_listing_for(
    tx: &mut sqlx::PgConnection,
    seller: &str,
    body: &ListingBody,
) -> Result<(), (StatusCode, String)> {
    let currency = Currency::from_code(&body.currency)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    if body.block_minutes <= 0 || body.floor_minor < 0 || body.lead_minutes < 0 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "block, floor and lead must be non-negative (block positive)".to_owned(),
        ));
    }
    refuse_below_minimum_sale(body.floor_minor)?;

    let block = Duration::minutes(body.block_minutes);
    let floor = Money::from_minor(body.floor_minor, currency);
    let lead = Duration::minutes(body.lead_minutes);

    // A round people are already bidding in owns its terms (spec 017 US3.2, FR-027).
    //
    // `store::open_round` already refuses to READ the seller's newest listing for a round in
    // flight — `auction/tests/rounds.rs::a_listing_edit_cannot_rewrite_a_round_already_open`
    // proves the winner still gets the block and the escrow the bidders were shown. What that
    // leaves is a seller who edits mid-round, is told nothing, and reasonably believes the change
    // applied to the auction on their screen. Surfacing it means refusing the write and saying
    // which round is blocking it — and it has to be refused HERE, on the server, because the
    // settings page's disabled controls are one deleted attribute (or one `curl`) from gone.
    //
    // The lock is on the TERMS, not on the button: an identical re-save changes nothing and is
    // allowed through, and `paused` is a separate route precisely because pausing does not
    // rewrite anything a bidder was shown.
    //
    // `lock_listing` takes the row lock for the whole transaction, so the round cannot open
    // between the check and the write.
    let existing = store::lock_listing(&mut *tx, seller)
        .await
        .map_err(service_unavailable)?;
    let round = match existing.as_ref() {
        Some(listing) => store::open_round(&mut *tx, listing)
            .await
            .map_err(service_unavailable)?,
        None => None,
    };
    ever_now_plugin_auction::settings::refuse_frozen_rewrite(
        existing.as_ref(),
        round.as_ref(),
        block,
        floor,
        lead,
        body.escrow,
    )
    .map_err(|error| (StatusCode::CONFLICT, error.to_string()))?;
    // The mode and a fixed price's terms (spec 037). Judged after the round lock above for the
    // same reason: a mode switch while bidders are in a round is refused with that round's
    // sentence (FR-003, A5), and an identical re-save passes.
    let pricing = pricing_of(body, existing.as_ref(), currency)?;
    if let Some(pricing) = &pricing {
        ever_now_plugin_auction::settings::refuse_frozen_pricing(
            existing.as_ref(),
            round.as_ref(),
            pricing,
        )
        .map_err(|error| (StatusCode::CONFLICT, error.to_string()))?;
        refuse_unpriceable(pricing, block, currency)?;
        refuse_billing_mode(&mut *tx, seller, pricing, currency).await?;
    } else if let Some(stored) = existing
        .as_ref()
        .map(|listing| &listing.pricing)
        .filter(|stored| stored.list_price.is_some())
    {
        // A save that names no mode keeps the stored list price, and it is priced on the block this
        // save writes: a 60-minute fixed price re-saved with a 15-minute block must be refused if an
        // offer would fall under the minimum sale (FR-008).
        refuse_unpriceable(stored, block, currency)?;
    }

    let mode = pricing
        .as_ref()
        .or(existing.as_ref().map(|listing| &listing.pricing))
        .map_or(ListingMode::Auction, |pricing| pricing.mode);
    let settlement = settlement_of(&mut *tx, seller, body, existing.as_ref(), mode).await?;
    // A listing that stops being a pool may become an escrow one in the same save, and the stored row
    // is never both, not even between two statements.
    if settlement == Settlement::Block && existing.is_some() {
        store::set_settlement(&mut *tx, seller, settlement)
            .await
            .map_err(service_unavailable)?;
    }

    store::upsert_listing(&mut *tx, seller, block, floor, lead, body.escrow)
        .await
        .map_err(service_unavailable)?;
    if settlement != Settlement::Block {
        store::set_settlement(&mut *tx, seller, settlement)
            .await
            .map_err(service_unavailable)?;
    }
    if let Some(pricing) = &pricing {
        store::set_pricing(&mut *tx, seller, pricing)
            .await
            .map_err(service_unavailable)?;
    }
    if let Some(rule) = body.start_rule.as_deref() {
        let rule =
            ever_now_plugin_auction::operator::StartRule::parse(rule.trim()).ok_or_else(|| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("start_rule must be `queue` or `operator_slots`, not `{rule}`"),
                )
            })?;
        store::set_start_rule(&mut *tx, seller, rule)
            .await
            .map_err(service_unavailable)?;
    }
    Ok(())
}

/// How the listing pays its seller after this write (spec 039 FR-001, FR-002): what the body says, or
/// what is stored. A stored pool is judged again, because the same write may have turned its listing
/// into an auction or an escrow one.
///
/// # Errors
/// `422` for a settlement the listing cannot have; `503` on storage failure.
async fn settlement_of(
    conn: &mut sqlx::PgConnection,
    seller: &str,
    body: &ListingBody,
    existing: Option<&store::ListingRow>,
    mode: ListingMode,
) -> Result<Settlement, (StatusCode, String)> {
    let unprocessable = |message: &str| (StatusCode::UNPROCESSABLE_ENTITY, message.to_owned());
    let stored = existing.map_or(Settlement::Block, |listing| listing.settlement);
    let settlement = match body.settlement.as_deref() {
        Some(token) => pool::parse_settlement(token.trim(), body.pool_validity_days)
            .map_err(|refusal| unprocessable(&refusal))?,
        None if body.pool_validity_days.is_some() => {
            return Err(unprocessable(
                "send `pool_validity_days` with `settlement: pool`: the two are written together",
            ));
        }
        None => stored,
    };
    if settlement == Settlement::Block {
        return Ok(settlement);
    }
    if mode != ListingMode::FixedPrice {
        return Err(unprocessable(pool::FIXED_PRICE_ONLY));
    }
    if body.escrow {
        return Err(unprocessable(pool::NOT_WITH_ESCROW));
    }
    let workspace = ever_now_auth::workspace::workspace_of_account(conn, seller)
        .await
        .map_err(service_unavailable)?;
    if workspace.is_none() {
        return Err(unprocessable(pool::NEEDS_WORKSPACE));
    }
    Ok(settlement)
}

/// The pricing a listing body writes (spec 037 FR-023): `None` when the body names no mode, which
/// keeps what is stored — except that a fixed price is never silently re-denominated: a currency
/// change on a fixed-price listing has to carry its list price again (D72 §2).
///
/// # Errors
/// `422` for a field the mode does not take, an unknown mode or billing mode, or a currency change
/// that leaves a fixed price behind.
fn pricing_of(
    body: &ListingBody,
    existing: Option<&store::ListingRow>,
    currency: Currency,
) -> Result<Option<Pricing>, (StatusCode, String)> {
    let unprocessable = |message: String| (StatusCode::UNPROCESSABLE_ENTITY, message);
    let Some(mode) = body.mode.as_deref() else {
        if body.list_price_minor.is_some() || body.offers.is_some() || body.billing_mode.is_some() {
            return Err(unprocessable(
                "name the listing's `mode` (`auction` or `fixed_price`) with its list price, \
                 offers and billing mode: the four are written together"
                    .to_owned(),
            ));
        }
        if let Some(listing) = existing
            && listing.pricing.list_price.is_some()
            && listing.floor.currency() != currency
        {
            return Err(unprocessable(format!(
                "your list price is in {}. To sell in {}, send the mode and the list price in {} \
                 in the same save; nothing was changed",
                listing.floor.currency().code(),
                currency.code(),
                currency.code()
            )));
        }
        return Ok(None);
    };
    let mode = ListingMode::parse(mode.trim()).ok_or_else(|| {
        unprocessable(format!(
            "mode must be `auction` or `fixed_price`, not `{mode}`"
        ))
    })?;
    let billing_mode = match body.billing_mode.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(token) => Some(BillingMode::parse(token).ok_or_else(|| {
            unprocessable(format!(
                "billing_mode must be `team_rate` or `per_member`, not `{token}`"
            ))
        })?),
    };
    Ok(Some(Pricing {
        mode,
        list_price: body
            .list_price_minor
            .map(|minor| Money::from_minor(minor, currency)),
        offers: body
            .offers
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|offer| HourOffer {
                hours: offer.hours,
                discount_bps: offer.discount_bps,
            })
            .collect(),
        billing_mode,
    }))
}

/// D55 and the offer rules on a fixed price's terms (FR-002, FR-006–FR-008, FR-022): refused with
/// the sentence the seller reads, never adjusted.
///
/// # Errors
/// `422` with the first rule the pricing breaks.
fn refuse_unpriceable(
    pricing: &Pricing,
    block: Duration,
    currency: Currency,
) -> Result<(), (StatusCode, String)> {
    match ever_now_plugin_auction::fixed::validate(
        pricing,
        block,
        currency,
        crate::settings::minimum_sale(),
    ) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(refusal)) => Err((StatusCode::UNPROCESSABLE_ENTITY, refusal)),
        Err(error) => Err((StatusCode::UNPROCESSABLE_ENTITY, error.to_string())),
    }
}

/// The billing mode, judged against the team's PUBLISHED members' rates and the settlement it
/// needs (FR-020) — never against anybody's kind (D50 §1). "Billed per member" is refused, in
/// US4.2's words, until a usage report can say which member each minute was.
///
/// # Errors
/// `422` with the refusal; `503` on storage failure.
async fn refuse_billing_mode(
    conn: &mut sqlx::PgConnection,
    seller: &str,
    pricing: &Pricing,
    currency: Currency,
) -> Result<(), (StatusCode, String)> {
    if pricing.billing_mode.is_none() {
        return Ok(());
    }
    let rates = crate::team_members::member_rates(conn, seller)
        .await
        .map_err(service_unavailable)?;
    match ever_now_plugin_auction::fixed::billing_refusal(
        pricing.billing_mode,
        ever_now_plugin_auction::fixed::POOL_SETTLEMENT_AVAILABLE,
        currency,
        &rates,
    ) {
        None => Ok(()),
        Some(refusal) => Err((StatusCode::UNPROCESSABLE_ENTITY, refusal)),
    }
}

/// A fixed-price purchase, as posted on the direct lane (spec 037 FR-012).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PurchaseBody {
    /// `block` (one block at list price) or `hours:<n>` (one of the seller's hour-block offers).
    pub offer: String,
    /// The caller's idempotency key (FR-015). Reuse on retry, never regenerate.
    pub idempotency_key: String,
    /// The most this purchase may charge, buyer fee included, in the listing's minor units. A
    /// seller can change the price between the caller's read and this write; with this set, a
    /// purchase that would cost more is refused and nothing moves.
    #[serde(default)]
    pub max_total_minor: Option<i64>,
}

/// POST `/v1/sellers/{seller}/purchases` — take one offer of a fixed-price listing (spec 037
/// FR-012): a signed-in buyer or an Operator's key, charged on the saved instrument, under the
/// key's caps (D96 §2) and every refusal a buy-now bid meets. One capture, one sale, settled and
/// transferred exactly as a buy-now (FR-014).
///
/// # Errors
/// `402` where a payment rail makes the checkout the only lane; `401` without a live credential;
/// `404` for an unknown seller; `422` for a malformed offer or key; `409` for a key spent on a
/// different request (`idempotency_mismatch`) or a money-path refusal; `503` without a database.
pub async fn place_purchase(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: axum::http::HeaderMap,
    body: DeferredJson<PurchaseBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // The same doors, in the same order, as `place_bid` — and for the same reasons.
    if state.checkout_required {
        return Err(crate::checkout_required());
    }
    if state.require_auth && !crate::auth::presents_credential(&headers) {
        return Err(crate::auth::gate_closed("buy"));
    }
    let body = body_after_authority(body)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let offer = Offer::parse(body.offer.trim()).ok_or_else(|| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "offer must be `block` or `hours:<n>` naming one of the seller's offers".to_owned(),
        )
    })?;
    if body.idempotency_key.is_empty() || body.idempotency_key.len() > 128 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "an idempotency key must be 1–128 bytes".to_owned(),
        ));
    }
    // A purchase always books to an account: there is no guest lane here, in any posture.
    let Some(actor) = crate::auth::request_actor(&state, &headers).await? else {
        return Err((
            StatusCode::UNAUTHORIZED,
            if crate::auth::presents_credential(&headers) {
                "your session has ended: sign in again".to_owned()
            } else {
                "sign in to buy time".to_owned()
            },
        ));
    };
    if let Some(refusal) = crate::auth::refuse_suspended(&actor.account, "buy") {
        return Err(refusal);
    }

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    crate::seller_workspace::refuse_closed_seller(&mut conn, &seller).await?;
    let concurrency = ever_now_plugin_profiles::store::concurrency(&mut conn, &seller)
        .await
        .map_err(service_unavailable)?;
    let workspace = ever_now_auth::workspace::workspace_of_account(&mut conn, &seller)
        .await
        .map_err(service_unavailable)?;

    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    // The caps (D4, D96 §2) on the price the engine will charge: the listing is locked first, so a
    // price edit cannot land between the cap and the sale. An unknown seller
    // or offer falls through to the engine's own refusal.
    let listing = store::lock_listing(&mut tx, &seller)
        .await
        .map_err(service_unavailable)?;
    let price = match listing
        .as_ref()
        .map(|listing| service::priced_offer(listing, offer))
    {
        Some(Ok(Ok(priced))) => Some(priced.price),
        Some(Err(error)) => return Err(service_unavailable(error)),
        _ => None,
    };
    // A replay answers the sale already made under this key: neither the cap nor the bound judges
    // it again (a retry whose first try spent the cap still gets its sale, FR-015).
    let replay: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM p_auction.bid_claim WHERE idempotency_key = $1)",
    )
    .bind(&body.idempotency_key)
    .fetch_one(&mut *tx)
    .await
    .map_err(service_unavailable)?;
    if let (Some(price), false) = (price, replay) {
        crate::auth::refuse_over_cap(&mut tx, &actor, price.minor(), price.currency().code())
            .await?;
    }
    let placed = service::place_purchase(
        &mut tx,
        &seller,
        &service::Purchase {
            buyer: actor.account.id.clone(),
            offer,
            idempotency_key: body.idempotency_key.clone(),
            rail_hold: None,
            frozen: None,
        },
        OffsetDateTime::now_utc(),
        &AuctionPolicy::defaults(),
        service::SellerFacts {
            concurrency,
            workspace: workspace.as_deref(),
        },
    )
    .await
    .map_err(|error| match error {
        ever_now_core::EverNowError::NotFound { .. } => (StatusCode::NOT_FOUND, error.to_string()),
        other => (StatusCode::CONFLICT, other.to_string()),
    })?;
    // Returning here drops the transaction, which undoes the sale and its money commands.
    refuse_over_max_total(body.max_total_minor, &placed.response, replay)?;
    apply_bid(&mut tx, &state, placed.effects).await?;
    if let (Some(price), Some(amount)) = (price, placed.response["amount_minor"].as_i64()) {
        book_purchase_against_key(&mut tx, &actor, &placed.response, amount, price, &body).await?;
    }
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(placed.response))
}

/// The caller's bound on a new purchase's total (`max_total_minor`): a sale
/// that would cost more is refused with `409 price_changed`. A replay answers the sale already
/// made, so it is never judged again.
fn refuse_over_max_total(
    max: Option<i64>,
    response: &serde_json::Value,
    replay: bool,
) -> Result<(), (StatusCode, String)> {
    match (max, response["total_minor"].as_i64()) {
        (Some(max), Some(total)) if !replay && response["outcome"] == "won" && total > max => {
            Err((
                StatusCode::CONFLICT,
                format!(
                    "price_changed: this purchase now costs {total} (minor units), more than the \
                     max_total_minor {max} you sent. Nothing was bought and no money moved; read \
                     the offer again and decide."
                ),
            ))
        }
        _ => Ok(()),
    }
}

/// Books a purchase against the operator's key — a no-op for a person, and nothing for a refusal or
/// a replay, which bought nothing new (D96 §2).
async fn book_purchase_against_key(
    tx: &mut sqlx::PgConnection,
    actor: &crate::auth::Actor,
    response: &serde_json::Value,
    amount_minor: i64,
    price: Money,
    body: &PurchaseBody,
) -> Result<(), (StatusCode, String)> {
    if response.get("outcome").and_then(serde_json::Value::as_str) != Some("won") {
        return Ok(());
    }
    // A replay answers the stored sale; the spend row it booked the first time is under this key.
    let already: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM api_key_spend WHERE lane = 'purchase' AND reference = $1)",
    )
    .bind(&body.idempotency_key)
    .fetch_one(&mut *tx)
    .await
    .map_err(service_unavailable)?;
    if already {
        return Ok(());
    }
    crate::auth::book_key_spend(
        tx,
        actor,
        amount_minor,
        price.currency().code(),
        "purchase",
        Some(&body.idempotency_key),
    )
    .await
}

/// One operator window as the availability routes take and give it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowBody {
    /// RFC 3339, aligned to the minute.
    #[serde(with = "time::serde::rfc3339")]
    pub start: OffsetDateTime,
    /// RFC 3339, aligned to the minute; 15 minutes to 24 hours after `start`.
    #[serde(with = "time::serde::rfc3339")]
    pub end: OffsetDateTime,
    /// How many sales may start in it.
    pub capacity: i32,
}

/// The body of `PUT …/availability`: the windows for the next 14 days (spec 034 FR-041).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AvailabilityBody {
    /// At most 500 windows; replaces every window in `[now, now + 14 days)`.
    pub windows: Vec<WindowBody>,
}

/// The seller's windows for the next 14 days, each with what is booked and held in it.
///
/// # Errors
/// `503` on storage failure.
pub(crate) async fn availability_json(
    conn: &mut sqlx::PgConnection,
    seller: &str,
    now: OffsetDateTime,
) -> Result<serde_json::Value, (StatusCode, String)> {
    let listing = store::read_listing(&mut *conn, seller)
        .await
        .map_err(service_unavailable)?;
    let windows = ever_now_plugin_auction::operator::windows(conn, seller, now, false, None)
        .await
        .map_err(service_unavailable)?;
    let rfc = |at: OffsetDateTime| {
        at.format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default()
    };
    Ok(serde_json::json!({
        "start_rule": listing.map(|listing| listing.start_rule.token()),
        "horizon_days": ever_now_plugin_auction::operator::HORIZON.whole_days(),
        "windows": windows.iter().map(|window| serde_json::json!({
            "start": rfc(window.start_at),
            "end": rfc(window.end_at),
            "capacity": window.capacity,
            "booked": window.booked,
            "held": window.held,
            "free": window.free(),
        })).collect::<Vec<_>>(),
    }))
}

/// Replaces the seller's windows for the next 14 days, keeping every booked or held unit and
/// reporting what it kept (FR-041). Locks the listing first, so a push and a sale serialise.
///
/// # Errors
/// `404` when the seller lists nothing; `422` for a push the rules refuse; `503` on storage failure.
pub(crate) async fn replace_availability_for(
    tx: &mut sqlx::PgConnection,
    seller: &str,
    body: &AvailabilityBody,
    source: &str,
    now: OffsetDateTime,
) -> Result<Vec<ever_now_plugin_auction::operator::Conflict>, (StatusCode, String)> {
    if store::lock_listing(&mut *tx, seller)
        .await
        .map_err(service_unavailable)?
        .is_none()
    {
        return Err((
            StatusCode::NOT_FOUND,
            format!(
                "no_listing: seller `{seller}` lists no time: write the listing before its windows"
            ),
        ));
    }
    let pushed: Vec<ever_now_plugin_auction::operator::PushedWindow> = body
        .windows
        .iter()
        .map(|window| ever_now_plugin_auction::operator::PushedWindow {
            start_at: window.start,
            end_at: window.end,
            capacity: window.capacity,
        })
        .collect();
    ever_now_plugin_auction::operator::replace(tx, seller, &pushed, source, now)
        .await
        .map_err(|error| match error {
            ever_now_core::EverNowError::Invalid(message) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("invalid_windows: {message}"),
            ),
            other => service_unavailable(other),
        })
}

/// GET `/v1/sellers/{seller}/availability` — a seller's own operator windows (spec 034 FR-041):
/// the console's editor for sellers without Ever Ops.
///
/// # Errors
/// `401`/`403` for anyone but the seller; `503` on storage failure.
pub async fn availability(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: axum::http::HeaderMap,
) -> Result<axum::Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    require_own_handle(&state, &headers, &seller).await?;
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    Ok(axum::Json(
        availability_json(&mut conn, &seller, OffsetDateTime::now_utc()).await?,
    ))
}

/// PUT `/v1/sellers/{seller}/availability` — replace a seller's own windows (FR-041).
///
/// # Errors
/// As [`availability`]; `404` when the seller lists nothing; `422` for a push the rules refuse.
pub async fn put_availability(
    State(state): State<AppState>,
    Path(seller): Path<String>,
    headers: axum::http::HeaderMap,
    body: DeferredJson<AvailabilityBody>,
) -> Result<axum::Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    require_own_handle(&state, &headers, &seller).await?;
    let body = body_after_authority(body)?;
    let now = OffsetDateTime::now_utc();
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    let conflicts = replace_availability_for(&mut tx, &seller, &body, "console", now).await?;
    tx.commit().await.map_err(service_unavailable)?;
    let mut value = availability_json(&mut conn, &seller, now).await?;
    value["conflicts"] = serde_json::json!(conflicts);
    Ok(axum::Json(value))
}
