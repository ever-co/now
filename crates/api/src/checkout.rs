// SPDX-License-Identifier: Apache-2.0
//! `POST /v1/checkout/intents` — the one checkout entry — plus the state read and the hosted
//! fallback (D83).
//!
//! # Why this route accepts no credential
//!
//! It is how accounts are born: payment creates the account. Buyers get an
//! account after buying time, sellers after paying for a rank claim; the email is collected
//! during payment. D77's login-for-every-money-action is satisfied one step later: the
//! **booking** always happens under an account the webhook minted, never under a guest string, so
//! the worker's `account()` guard is never reached with one.
//!
//! That makes this the one anonymous money entry in the API, and an unlimited anonymous
//! payment-preparation endpoint is a card-testing surface — somebody else's stolen card numbers,
//! validated against our Stripe account, at our reputation's expense. So it is limited per
//! address and per origin the way `issue_login` is, and the limits are in the action layer where
//! both the count and the refusal live together.
//!
//! # What this module does NOT decide
//!
//! Whether the payment succeeded. The browser's return is not authority (D83 §3); it polls
//! [`state`] and reads what the webhook wrote. Nothing here writes a money fact.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_checkout::prepare::{Accept, PrepareRefusal, PrepareRequest, Prepared};
use ever_now_checkout::sessions::{self, SessionRefusal};
use ever_now_checkout::store::{self, CheckoutRow, Kind};
use ever_now_checkout::{LEGAL_VERSIONS, prepare};
use ever_now_core::{Currency, Money};
use serde::Deserialize;
use time::OffsetDateTime;

use crate::AppState;

/// A checkout, as posted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntentBody {
    /// `bid`, `claim`, `activation`, `purchase` or `trial`.
    pub kind: String,
    /// The bid's seller.
    #[serde(default)]
    pub seller: Option<String>,
    /// The claim's tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// The claim's market (`human` / `agent` / `team`), under the claim lane's board rule.
    #[serde(default)]
    pub market: Option<String>,
    /// The claim's locale; omitted = the unscoped board.
    #[serde(default)]
    pub locale: String,
    /// The handle a signed-out claim is buying rank for.
    #[serde(default)]
    pub handle: Option<String>,
    /// The bid / claim amount in minor units. Ignored for activation, whose price is fixed (D93),
    /// and refused for a purchase, whose price is the seller's (spec 037 FR-011).
    #[serde(default)]
    pub amount_minor: Option<i64>,
    /// A purchase's offer: `block` or `hours:<n>` (spec 037 FR-011). Only a purchase names one.
    #[serde(default)]
    pub offer: Option<String>,
    /// The approved application a trial's fee is paid for (spec 040 FR-011). Only a trial names one,
    /// and it names nothing else: the seller and the fee are the application's.
    #[serde(default)]
    pub trial_application_id: Option<String>,
    /// ISO-4217 code. Defaults to USD, the launch currency (D72 §2.4).
    #[serde(default)]
    pub currency: Option<String>,
    /// The address, required when no session is presented.
    #[serde(default)]
    pub email: Option<String>,
    /// The caller's key. Reuse on retry — a replay returns the same preparation.
    pub idempotency_key: String,
    /// The legal versions the page displayed.
    pub accept: Accept,
    /// An opaque reference from a "buy more on Ever Now" link (spec 033 FR-009): at most 64 of
    /// `[A-Za-z0-9-]`, stored on the intent and copied to the sale's `time.slot_won.engagement_ref`.
    /// Never rendered, never authorising.
    #[serde(default, rename = "ref")]
    pub engagement_ref: Option<String>,
    /// Where the buyer is offered the way back to afterwards (spec 043 FR-004): an `https`
    /// address, at most 1,024 bytes, whose origin is exactly one of this deployment's return
    /// origins. A purchase or a bid only. Never sent to the rail and never authorising.
    #[serde(default)]
    pub return_to: Option<String>,
}

/// The read token, presented to look at a checkout.
#[derive(Debug, Deserialize)]
pub struct TokenQuery {
    /// The row's `public_token`.
    #[serde(default)]
    pub token: String,
}

/// A saved-card confirm: the checkout's read token. The checkout is the path's.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfirmBody {
    /// Its read token.
    pub token: String,
}

/// A hosted-fallback request.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionBody {
    /// Which checkout to move to the rail's own page.
    pub checkout_id: String,
    /// Its read token.
    pub token: String,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// How many proxies in front of this process are trusted to have written `X-Forwarded-For`.
///
/// One by default: the ingress every reachable deployment runs behind. Raise it only for a
/// deployment that really has more (a CDN in front of the ingress) — **each hop you trust is a
/// hop an attacker may forge if it is not really there.**
fn trusted_proxy_hops() -> usize {
    static HOPS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *HOPS.get_or_init(|| {
        std::env::var("EVER_NOW_TRUSTED_PROXY_HOPS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|hops| *hops >= 1)
            .unwrap_or(1)
    })
}

/// The origin a request came from, for the per-origin limit.
///
/// # Read from the RIGHT, and why the FIRST hop would make the limit not exist
///
/// `X-Forwarded-For` is a list, appended to by each proxy. Taking the FIRST hop as "the client as
/// the edge saw it" is true only of a proxy that REPLACES the header. ingress-nginx's default
/// `$proxy_add_x_forwarded_for` **appends** to whatever the caller sent — so hop 0 is
/// attacker-supplied, a fresh random value in it would make every request a new key, and the limit
/// documented at the top of this module as the anti-card-testing control would never fire.
///
/// The hop that cannot be forged is the LAST one: the address the nearest trusted proxy actually
/// observed, written by that proxy. With `n` trusted proxies the client is `n` from the right, so
/// this counts back `trusted_hops` — 1 by default, which is the unforgeable case.
///
/// A direct-bound API (local development, the e2e stack) has no header and no per-origin limit,
/// which is correct: there is one origin and it is the developer. It is also the one posture where
/// a caller could forge this header outright, and it is not a posture the internet can reach.
///
/// Deliberately not trusted for anything but rate limiting. It may only ever make a limit
/// *stricter*, never grant anything; the per-address limit does not depend on a header at all.
fn client_origin_from(headers: &HeaderMap, trusted_hops: usize) -> Option<String> {
    let value = headers
        .get("x-forwarded-for")
        .and_then(|value| value.to_str().ok())?;
    let hops: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|hop| !hop.is_empty())
        .collect();
    // Fewer hops than we claim to trust means the chain is not the one this deployment is
    // configured for. Take the leftmost rather than nothing: a key that is attacker-chosen still
    // limits an attacker who does not bother to vary it, and returning `None` would hand every
    // caller an exemption for the price of a short header.
    let index = hops.len().saturating_sub(trusted_hops);
    hops.get(index).map(|hop| (*hop).to_owned())
}

/// [`client_origin_from`] with this deployment's configured hop count.
///
/// `pub(crate)` for exactly one other caller — `profiles::out`, which folds it into the
/// click-dedupe visitor key. Same posture as here: it may only ever make a count *smaller*
/// (a repeat inside the window), never grant or unlock anything.
pub(crate) fn client_origin(headers: &HeaderMap) -> Option<String> {
    client_origin_from(headers, trusted_proxy_hops())
}

/// The answer to a refused preparation.
///
/// Each refusal keeps its own status because the surfaces act differently on them: `409 sign in`
/// sends the buyer to the login form, `503` is retried with the same key, `429` waits.
fn refusal_status(refusal: &PrepareRefusal) -> (StatusCode, String) {
    match refusal {
        PrepareRefusal::Invalid(why) => (StatusCode::UNPROCESSABLE_ENTITY, why.clone()),
        PrepareRefusal::NotFound(why) => (StatusCode::NOT_FOUND, why.clone()),
        PrepareRefusal::SignIn => (
            StatusCode::CONFLICT,
            "that address already has an account. Sign in first, then buy. (An address that has \
             an account can only be bought under by its owner.)"
                .to_owned(),
        ),
        PrepareRefusal::Conflict(why) => (StatusCode::CONFLICT, why.clone()),
        PrepareRefusal::AlreadyActivated => (
            StatusCode::CONFLICT,
            "this account is already activated".to_owned(),
        ),
        PrepareRefusal::TooMany(why) => (StatusCode::TOO_MANY_REQUESTS, why.clone()),
        PrepareRefusal::RailUnavailable(why) => (StatusCode::SERVICE_UNAVAILABLE, why.clone()),
        PrepareRefusal::RailRefused(why) => (StatusCode::BAD_GATEWAY, why.clone()),
    }
}

/// The way back a checkout gives now, as the two bodies below state it: the address and the host
/// to name it by, or two nulls — for a checkout with none, and for one whose origin is no longer
/// one of the deployment's (spec 043 FR-008, FR-012). Read from the row and the deployment's list,
/// never from anything the reader sent.
fn way_back(state: &AppState, row: &CheckoutRow) -> (Option<String>, Option<String>) {
    state
        .handoff_origins
        .way_back(row.return_to.as_deref())
        .map_or((None, None), |back| {
            (Some(back.return_to), Some(back.label))
        })
}

/// The return address a checkout was asked with, validated (spec 043 FR-004 to FR-006) — here,
/// before the rail is called and before a row is written.
///
/// # Errors
/// `422 return_not_allowed`: for a kind that is not a purchase or a bid on a seller, and for an
/// address that is not `https`, carries credentials, names an IP or a local host, or whose origin
/// is not exactly one of this deployment's return origins.
fn accepted_return(
    state: &AppState,
    kind: Kind,
    seller: Option<&str>,
    raw: Option<&str>,
) -> Result<Option<String>, (StatusCode, String)> {
    let Some(raw) = raw.filter(|raw| !raw.is_empty()) else {
        return Ok(None);
    };
    if !matches!(kind, Kind::Purchase | Kind::Bid) || seller.is_none_or(str::is_empty) {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            format!(
                "{}: only a purchase or a bid on a seller carries a return address",
                crate::handoff::REFUSAL_CODE
            ),
        ));
    }
    state
        .handoff_origins
        .accept(raw)
        .map(Some)
        .map_err(|why| (StatusCode::UNPROCESSABLE_ENTITY, why))
}

/// The prepared checkout, as the sheet reads it.
fn prepared_body(state: &AppState, prepared: &Prepared) -> serde_json::Value {
    let row = &prepared.checkout;
    let (return_to, return_label) = way_back(state, row);
    serde_json::json!({
        "checkout_id": row.id,
        "public_token": row.public_token,
        "state": row.state,
        "kind": row.kind.as_str(),
        "surface": row.surface,
        "rail": row.rail,
        "mode": row.rail_mode,
        // The credential the browser hands the rail's script, and the public key that script is
        // initialised with. Both are SERVED, never baked: the web build contains no rail key.
        "client_secret": row.browser_credential,
        "publishable_key": prepared.browser_key,
        "amount_minor": row.amount.minor(),
        "fee_minor": row.fee.minor(),
        "charged_minor": row.charged.minor(),
        "currency": row.charged.currency().code(),
        "lane": row.lane.as_str(),
        "minimum_next_bid_minor": prepared.minimum_next_bid.map(Money::minor),
        // A purchase's frozen quote (spec 037 FR-011): list price, hours or block, discount,
        // price, buyer fee, total and the start — shown before payment. `null` for other kinds.
        "quote": row.purchase_quote,
        // The application a trial's fee is paid for (spec 040 FR-011); `null` for other kinds.
        "trial_application_id": row.trial_application_id,
        "disclosures": prepared.disclosures,
        "terms": { "tos": row.tos_version, "privacy": row.privacy_version },
        "return_url": prepared.return_url,
        // The way back to the seller's own front, when the checkout was opened from one (spec
        // 043): distinct from `return_url` above, which is where the RAIL returns and is always
        // this site's own page.
        "return_to": return_to,
        "return_label": return_label,
        "replayed": prepared.replayed,
    })
}

/// Who is buying, or `None` for somebody with no credential at all.
///
/// A presented-but-dead session is a `401`, exactly as the bid lane rules it: somebody who
/// believes they are signed in must not be silently demoted to a new account — and under
/// payment-creates-the-account that demotion would mint a SECOND account for them. A revoked
/// API key takes the same branch, and must: an agent whose operator turned its key off would
/// otherwise be handed the credential-free lane and mint a brand-new account to spend from.
async fn live_actor(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<crate::auth::Actor>, (StatusCode, String)> {
    let actor = crate::auth::request_actor(state, headers).await?;
    if actor.is_none() && crate::auth::presents_credential(headers) {
        return Err((
            StatusCode::UNAUTHORIZED,
            "your session has ended: sign in again".to_owned(),
        ));
    }
    Ok(actor)
}

/// POST `/v1/checkout/intents` — quote, prepare the payment at the rail, write the row.
///
/// # Errors
/// `503` without a database or a checkout rail; `422` for malformed values or a stale legal
/// version; `409` for a spent key or an address that already has an account; `429` past the
/// limits; `502`/`503` when the rail refuses or is unreachable.
pub async fn intents(
    State(state): State<AppState>,
    headers: HeaderMap,
    // Deferred, even though this route is the one that deliberately accepts NO credential. It
    // still REFUSES one — the dead-session branch below — and as a bare `Json<IntentBody>` the
    // extractor would reach that refusal's callers first: an agent whose operator had just
    // revoked its key, sending a body this endpoint did not like, would be told its FIELDS were
    // wrong rather than that its key was off. That is the one answer this route must never give,
    // because the whole point of the branch is that such an agent must stop instead of being
    // handed the credential-free lane and minting a second account to spend from.
    body: crate::auth::DeferredJson<IntentBody>,
) -> Result<(StatusCode, Json<serde_json::Value>), (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(deps) = state.checkout.as_ref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no checkout rail".to_owned(),
        ));
    };

    let actor = live_actor(&state, &headers).await?;
    let body = crate::auth::body_after_authority(body)?;
    let kind = Kind::parse(&body.kind)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    let currency = match body.currency.as_deref() {
        Some(code) => Currency::from_code(code)
            .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?,
        None => Currency::Usd,
    };
    let session = actor.as_ref().map(|actor| actor.account.clone());
    let offer = offer_of(body.offer.as_deref())?;
    let return_to = accepted_return(
        &state,
        kind,
        body.seller.as_deref(),
        body.return_to.as_deref(),
    )?;

    // ── the operator's caps, on the lane that actually takes the money (D4, D96 §2) ────────
    //
    // This is the enforcement that matters. `main.rs` sets `with_checkout_required(!composed.fake)`,
    // so on any deployment with a real rail the direct bid and claim lanes answer 402 and every
    // purchase arrives HERE. Capping only those two would have been a spend control that is
    // decorative everywhere it counts.
    //
    // An activation carries no `amount_minor` of the caller's choosing — its price is the SKU's —
    // so there is nothing for a per-purchase cap to bound; the capped amount is whatever the body
    // asked to spend, and a body with no amount is left to the checkout's own refusals.
    if let (Some(actor), Some(amount_minor)) = (actor.as_ref(), body.amount_minor) {
        let Some(pool) = state.pool.as_ref() else {
            return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
        };
        let mut conn = pool.acquire().await.map_err(service_unavailable)?;
        crate::auth::refuse_over_cap(&mut conn, actor, amount_minor, currency.code()).await?;
    }
    if let (Some(actor), Some(offer), Some(seller)) =
        (actor.as_ref(), offer, body.seller.as_deref())
    {
        refuse_purchase_over_cap(pool, actor, offer, seller).await?;
    }
    let trial = trial_of(pool, actor.as_ref(), kind, &body).await?;
    let seller = match &trial {
        Some(application) => Some(application.seller_handle.clone()),
        None => body.seller,
    };
    crate::seller_workspace::refuse_closed_seller_named(&state, seller.as_deref()).await?;

    // The tag, canonicalised and screened for Ever Now's own brand and authority terms — the same two
    // steps `claims::place` applies, because this is the OTHER lane onto the same namespace. A
    // claim that reaches the rank board through a checkout mints a board exactly as a direct claim
    // does, so without them `/tag/ever-now-staff` would be five dollars away by this door while the
    // other one refused it.
    //
    // Canonicalising here also closes a smaller gap of the same shape: storing whatever the caller
    // typed would make `Marketing` and `marketing` two boards by this route and one by the other.
    // `canonical_slug` is idempotent, so applying it here and again downstream cannot drift.
    let tag = body.tag.as_deref().map(mintable_tag).transpose()?;
    // The board rule (spec 032 FR-005) is not judged here: `prepare` judges it for the handle the
    // rank is bought for, after the walls a signed-out claim's handle must clear (so a handle an
    // account holds is refused as taken before its kind could be read off a refusal), and the
    // booking judges it again before the claim is placed.

    let request = PrepareRequest {
        kind,
        seller,
        tag,
        market: body.market,
        locale: body.locale,
        handle: body.handle,
        amount: body
            .amount_minor
            .map(|minor| Money::from_minor(minor, currency)),
        email: body.email,
        session,
        idempotency_key: body.idempotency_key,
        accept: body.accept,
        client_ip: client_origin(&headers),
        engagement_ref: body.engagement_ref,
        return_to,
    };
    let now = OffsetDateTime::now_utc();
    let prepared = match &trial {
        Some(application) => prepare::prepare_trial(pool, deps, &request, application, now).await,
        None => prepare::prepare_offer(pool, deps, &request, offer, now).await,
    }
    .map_err(service_unavailable)?;
    match prepared {
        Ok(prepared) => {
            // A replay is `200`, a fresh preparation `201`: the same key twice must not read as
            // two purchases in an access log.
            let status = if prepared.replayed {
                StatusCode::OK
            } else {
                StatusCode::CREATED
            };
            // The spend is booked against the key once the rail has actually prepared the payment,
            // and NOT on a replay — the same idempotency key twice is one purchase, and counting it
            // twice would let a retrying client eat its own budget.
            //
            // 🛑 The honest seam: `prepare` owns its own transaction, so this write is outside it.
            // A crash in the window between the two loses one spend row, which makes the day's
            // budget briefly larger than the operator set. Closing it means moving the row inside
            // the checkout crate's transaction, which is a change to `crates/checkout` rather than
            // to this handler. The direct bid and claim lanes above have no such gap: their spend
            // rows commit with the purchase.
            if let (Some(actor), false, Some(pool)) =
                (actor.as_ref(), prepared.replayed, state.pool.as_ref())
            {
                let mut conn = pool.acquire().await.map_err(service_unavailable)?;
                crate::auth::book_key_spend(
                    &mut conn,
                    actor,
                    prepared.checkout.amount.minor(),
                    prepared.checkout.amount.currency().code(),
                    "checkout",
                    Some(&prepared.checkout.id),
                )
                .await?;
            }
            Ok((status, Json(prepared_body(&state, &prepared))))
        }
        Err(refusal) => Err(refusal_status(&refusal)),
    }
}

/// A purchase's offer as the body spells it: `block` or `hours:<n>`, or none (spec 037 FR-011).
///
/// # Errors
/// `422` for any other spelling.
fn offer_of(
    token: Option<&str>,
) -> Result<Option<ever_now_plugin_auction::fixed::Offer>, (StatusCode, String)> {
    token
        .map(|token| {
            ever_now_plugin_auction::fixed::Offer::parse(token.trim()).ok_or_else(|| {
                (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "offer must be `block` or `hours:<n>` naming one of the seller's offers"
                        .to_owned(),
                )
            })
        })
        .transpose()
}

/// A purchase carries no amount — the seller prices it — so an operator's key is capped on the
/// offer's price as it stands, the figure the quote is about to freeze (D96 §2, spec 037 FR-012),
/// exactly as a bid is capped on its amount. An unknown seller or offer is left to the quote's own
/// refusal.
///
/// # Errors
/// The cap's refusal; `503` on storage failure.
async fn refuse_purchase_over_cap(
    pool: &sqlx::PgPool,
    actor: &crate::auth::Actor,
    offer: ever_now_plugin_auction::fixed::Offer,
    seller: &str,
) -> Result<(), (StatusCode, String)> {
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let listing = ever_now_plugin_auction::store::read_listing(&mut conn, seller)
        .await
        .map_err(service_unavailable)?;
    if let Some(listing) = listing
        && let Ok(Ok(priced)) = ever_now_plugin_auction::service::priced_offer(&listing, offer)
    {
        crate::auth::refuse_over_cap(
            &mut conn,
            actor,
            priced.price.minor(),
            priced.price.currency().code(),
        )
        .await?;
    }
    Ok(())
}

/// The application a trial's checkout names, for the person who sent it, capped for an operator's key
/// on its fee as a purchase is on its price. `None` for every other kind.
///
/// Somebody else's application is answered as one that does not exist. Whether it can be paid is the
/// checkout's to say, and the booking's again.
///
/// # Errors
/// `422` for a kind and an application that do not go together; `401` signed out; `404` for an
/// application this account did not send; the cap's refusal; `503` on storage failure.
async fn trial_of(
    pool: &sqlx::PgPool,
    actor: Option<&crate::auth::Actor>,
    kind: Kind,
    body: &IntentBody,
) -> Result<Option<ever_now_plugin_trials::Application>, (StatusCode, String)> {
    let named = body.trial_application_id.as_deref();
    let id = match (kind, named) {
        (Kind::Trial, Some(id)) => id,
        (Kind::Trial, None) => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                "a trial names the approved application it pays for: trial_application_id"
                    .to_owned(),
            ));
        }
        (_, Some(_)) => {
            return Err((
                StatusCode::UNPROCESSABLE_ENTITY,
                "only a trial names a trial_application_id".to_owned(),
            ));
        }
        (_, None) => return Ok(None),
    };
    let Some(actor) = actor else {
        return Err((
            StatusCode::UNAUTHORIZED,
            "sign in with the account you applied with to pay for this trial".to_owned(),
        ));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let application = ever_now_plugin_trials::store::read(&mut conn, id)
        .await
        .map_err(service_unavailable)?
        .filter(|application| application.buyer_account == actor.account.id)
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                "application_not_found: you sent no such trial application".to_owned(),
            )
        })?;
    if let Some(fee) = application.fee {
        crate::auth::refuse_over_cap(&mut conn, actor, fee.minor(), fee.currency().code()).await?;
    }
    Ok(Some(application))
}

/// A claim's tag, canonicalised and screened for the reserved words (see the call in
/// [`intents`]). Extracted from it for its line budget.
fn mintable_tag(raw: &str) -> Result<String, (StatusCode, String)> {
    let slug = ever_now_plugin_tags::slug::canonical_slug(raw).map_err(|refusal| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            refusal.message().to_owned(),
        )
    })?;
    ever_now_plugin_tags::reserved::refuse_reserved_mint(&slug).map_err(|refusal| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            refusal.message().to_owned(),
        )
    })?;
    Ok(slug)
}

/// What a checkout produced, as it may be shown.
///
/// # D86: the raw account ULID must never be user-visible
///
/// A bid's `domain_ref` is a slot id and a claim's is a board key — both are public objects and
/// both belong in this answer. An ACTIVATION's is the account's own id, written there because the
/// account is literally what the purchase produced. Serving it is the ruling's exact prohibition:
/// the page not rendering it is not the same as not sending it, and this response is readable by
/// anyone holding the return URL, which carries the token in a browser history.
///
/// So the activation's answer says that it activated, and names nothing.
fn produced(row: &CheckoutRow) -> Option<&str> {
    match row.kind {
        Kind::Activation => None,
        Kind::Bid | Kind::Claim | Kind::Purchase | Kind::Trial => row.domain_ref.as_deref(),
    }
}

/// What a checkout looks like to the tab that opened it.
///
/// Deliberately narrow. The row carries the buyer's address, the rail's payer object and the
/// browser credential; none of them belongs in a poll response that a return URL puts in a
/// browser history. What the page needs is the state, what it produced, and why it stopped.
fn state_body(state: &AppState, row: &CheckoutRow) -> serde_json::Value {
    let (return_to, return_label) = way_back(state, row);
    serde_json::json!({
        "checkout_id": row.id,
        "state": row.state,
        "kind": row.kind.as_str(),
        "surface": row.surface,
        "mode": row.rail_mode,
        "amount_minor": row.amount.minor(),
        "fee_minor": row.fee.minor(),
        "charged_minor": row.charged.minor(),
        "currency": row.charged.currency().code(),
        "lane": row.lane.as_str(),
        "quote": row.purchase_quote,
        "domain_ref": produced(row),
        "refusal_reason": row.refusal_reason,
        "last_failure": row.last_failure,
        "account_created": row.account_created,
        "signin_link_sent": row.signin_link_sent,
        // The way back to the seller's own front (spec 043 FR-008): the stored address and the
        // host it is named by, or null. The return page builds its link from these two and from
        // nothing in its own address.
        "return_to": return_to,
        "return_label": return_label,
    })
}

/// GET `/v1/checkout/intents/{id}?token=` — the sheet's poll and `/pay/return`'s only source.
///
/// A wrong or missing token is `404`, never `403`: a `403` would confirm that the id exists, and
/// the id space would then be probeable for other people's purchases.
///
/// # Errors
/// `503` without a database; `404` for an unknown id or a token that does not match.
pub async fn read(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TokenQuery>,
) -> Result<
    (
        [(axum::http::HeaderName, &'static str); 1],
        Json<serde_json::Value>,
    ),
    (StatusCode, String),
> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let row = store::by_id(&mut conn, &id)
        .await
        .map_err(service_unavailable)?;
    // One answer for "no such checkout" and "wrong token", and a constant-time compare so the
    // token cannot be recovered a byte at a time from response timing.
    let found = row.filter(|row| {
        sessions::constant_time_eq(row.public_token.as_bytes(), query.token.as_bytes())
    });
    let Some(row) = found else {
        return Err((StatusCode::NOT_FOUND, "no such checkout".to_owned()));
    };
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(state_body(&state, &row)),
    ))
}

/// POST `/v1/checkout/intents/{id}/confirm` — the buyer's Pay on a checkout a card they saved
/// before pays (Ever Pay): records the press and books at once when the rail says it can.
///
/// A person's session only (never an API key), and only for the session's own checkout: the read
/// token alone does not spend a saved card. Answers the checkout's state, as the poll does.
///
/// # Errors
/// `503` without a database or a checkout rail; `401` without a live session; `403` to an API key;
/// `404` for an unknown id, a token that does not match or another account's checkout; `409` for a
/// checkout paid on the card page, or whose saved card can no longer pay.
pub async fn confirm(
    State(state): State<AppState>,
    headers: axum::http::HeaderMap,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // The caller first, the body second: a credential-free request learns nothing of the body's
    // shape (`tests/auth_before_body.rs`). A PERSON's session only: an API key does not spend the
    // card its owner saved, however the key is capped.
    let account = crate::auth::console_account(&state, &headers, "pay with a saved card").await?;
    let body: ConfirmBody = serde_json::from_slice(&body)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(deps) = state.checkout.as_ref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no checkout rail".to_owned(),
        ));
    };
    match ever_now_checkout::saved::confirm(
        pool,
        deps,
        &id,
        &body.token,
        &account.id,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)?
    {
        Ok(row) => Ok(Json(state_body(&state, &row))),
        Err(ever_now_checkout::saved::ConfirmRefusal::NotFound) => {
            Err((StatusCode::NOT_FOUND, "no such checkout".to_owned()))
        }
        Err(ever_now_checkout::saved::ConfirmRefusal::Conflict(why)) => {
            Err((StatusCode::CONFLICT, why))
        }
    }
}

/// The record of a completed purchase — a different document from [`state_body`], on purpose.
///
/// `state_body` is a POLL. It answers "has it finished yet, and what did it produce", it is read
/// repeatedly by a tab that is still waiting, and it deliberately carries none of the facts below
/// because a return URL puts it in browser history.
///
/// This is the thing a buyer KEEPS. D66 §3 — *"a receipt renders the entity that was in force when
/// the charge happened, never today's"* — is the whole reason it cannot be assembled from today's
/// configuration: `platform_entity`, `tos_version` and `privacy_version` are frozen onto the row at
/// purchase, and a receipt that read the current values would quietly restate history every time
/// the operating entity or the terms changed. `crates/api/tests/legal_consent.rs` already asserts
/// that freezing; this is the surface that finally uses it.
///
/// D32 §3 requires *any checkout, receipt or confirmation* to show the total the buyer agreed to,
/// so all three money figures are present and named rather than summed into one.
fn receipt_body(row: &CheckoutRow) -> serde_json::Value {
    let stamp = |at: OffsetDateTime| {
        at.format(&time::format_description::well_known::Rfc3339)
            .ok()
    };
    serde_json::json!({
        "receipt_id": row.id,
        "paid_at": row.booked_at.and_then(stamp),
        "buyer_email": row.buyer_email,
        // What was bought. One of these two shapes is populated and the other is null, by kind.
        "kind": row.kind.as_str(),
        "seller": row.seller,
        "tag": row.tag,
        "market": row.market,
        // The slot or the claim the money produced, so the receipt names a thing and not just a
        // sum. Null on an activation, which buys nothing.
        "reference": produced(row),
        // D32 §3: the price, the fee on top, and the total actually charged — never one figure.
        "amount_minor": row.amount.minor(),
        "fee_minor": row.fee.minor(),
        "charged_minor": row.charged.minor(),
        // A purchase itemises how the price was made (spec 037 FR-026, D115 consequence 1): the
        // list price, the hours, the discount, the price, the fee and the total, as quoted.
        "items": purchase_items(row),
        "currency": row.charged.currency().code(),
        "lane": row.lane.as_str(),
        // 🔑 D66 §3. The entity that was merchant of record AT THE TIME, read off the row rather
        // than from configuration, and the versions of the documents this buyer actually accepted.
        // ToS §7 is published and says exactly this: "Receipts and invoices name the entity in
        // force at the time of the transaction."
        "platform_entity": row.platform_entity,
        "tos_version": row.tos_version,
        "privacy_version": row.privacy_version,
        // The payment as the rail knows it — the reference a buyer quotes to their bank or to us.
        // `rail_payer` and `browser_credential` are NOT here and must not be: one identifies a
        // stored instrument and the other is a client secret.
        "payment_reference": row.rail_ref,
        "rail_mode": row.rail_mode,
    })
}

/// A purchase receipt's itemised lines (spec 037 FR-026), read off the frozen quote: `null` for
/// every other kind, whose single price needs no breakdown.
fn purchase_items(row: &CheckoutRow) -> serde_json::Value {
    let Some(quote) = row
        .purchase_quote
        .as_ref()
        .filter(|_| row.kind == Kind::Purchase)
    else {
        return serde_json::Value::Null;
    };
    serde_json::json!({
        "offer": quote["offer"],
        "list_price_minor": quote["list_price_minor"],
        "hours": quote["hours"],
        "block_minutes": quote["block_minutes"],
        "discount_bps": quote["discount_bps"],
        "price_minor": row.amount.minor(),
        "buyer_fee_minor": row.fee.minor(),
        "total_minor": row.charged.minor(),
        "currency": row.charged.currency().code(),
        "starts_at": quote["starts_at"],
        "block_is_what_you_bought": quote["block_is_what_you_bought"],
        // `null` on a quote frozen before the badge was: absent is no badge, never a guess.
        "billing": quote.get("billing").cloned().unwrap_or(serde_json::Value::Null),
    })
}

/// GET `/v1/checkout/intents/{id}/receipt?token=` — the record of a completed purchase.
///
/// # Why this is a sibling of `read` and not a new identity
///
/// The receipt's facts live on the checkout row, so the checkout's id and its `public_token` are
/// already exactly the right capability. Minting a separate receipt id would mean a second secret
/// to carry into the confirmation mail and a second thing that can be wrong.
///
/// The same refusal discipline applies, for the same reason: a wrong or missing token is `404` and
/// never `403`, because a `403` confirms the id exists and makes the id space probeable for other
/// people's purchases. The compare is constant-time so the token cannot be recovered a byte at a
/// time from response timing.
///
/// # A receipt only exists for a purchase that happened
///
/// An `open`, `pending` or `refused` checkout gets `404`, not an empty receipt. A document headed
/// "receipt" describing a payment that never completed is worse than no document — it is one a
/// person could file, forward, or quote at us.
///
/// # Errors
/// `503` without a database; `404` for an unknown id, a token that does not match, or a checkout
/// that never booked.
pub async fn receipt(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Query(query): Query<TokenQuery>,
) -> Result<
    (
        [(axum::http::HeaderName, &'static str); 1],
        Json<serde_json::Value>,
    ),
    (StatusCode, String),
> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let row = store::by_id(&mut conn, &id)
        .await
        .map_err(service_unavailable)?;
    // One answer for every way this can fail to be your receipt: no such id, wrong token, or a
    // checkout that never completed. They are indistinguishable from outside on purpose.
    let found = row.filter(|row| {
        sessions::constant_time_eq(row.public_token.as_bytes(), query.token.as_bytes())
            && row.state == "booked"
    });
    let Some(row) = found else {
        return Err((StatusCode::NOT_FOUND, "no such receipt".to_owned()));
    };
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        Json(receipt_body(&row)),
    ))
}

/// POST `/v1/checkout/sessions` — the hosted fallback (D83 §2).
///
/// # Errors
/// `503` without a database or a checkout rail; `404` for an unknown checkout or token; `409`
/// when the checkout is not in a state the fallback can take over, or the element payment has
/// already been paid.
pub async fn hosted(
    State(state): State<AppState>,
    Json(body): Json<SessionBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let Some(deps) = state.checkout.as_ref() else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            "this deployment has no checkout rail".to_owned(),
        ));
    };
    let started = sessions::start_hosted(
        pool,
        deps,
        &body.checkout_id,
        &body.token,
        OffsetDateTime::now_utc(),
    )
    .await
    .map_err(service_unavailable)?;
    match started {
        Ok(start) => Ok(Json(serde_json::json!({
            "url": start.url,
            "session": start.session.id,
            "expires_at": start.expires_at.unix_timestamp(),
        }))),
        Err(SessionRefusal::NotFound) => {
            Err((StatusCode::NOT_FOUND, "no such checkout".to_owned()))
        }
        Err(SessionRefusal::Conflict(why)) => Err((StatusCode::CONFLICT, why)),
        Err(SessionRefusal::AlreadyPaid) => Err((
            StatusCode::CONFLICT,
            "this payment has already gone through, so there is nothing to fall back from"
                .to_owned(),
        )),
        Err(SessionRefusal::RailUnavailable(why)) => Err((StatusCode::SERVICE_UNAVAILABLE, why)),
    }
}

/// GET `/v1/checkout/terms` — the versions a payment page must display, and whether this
/// deployment takes payment at a checkout at all.
///
/// Served so a page can tell it is stale BEFORE the buyer types a card, rather than being told
/// `422` after. Cheap, public, and the same constant the preparation checks against.
///
/// # Why the posture rides along
///
/// The web has to decide, while rendering, whether a purchase control hands off to the Payment
/// Element or POSTs the direct lane — and **only this process knows**. A web-side environment
/// variable answering the same question is a second source of truth that drifts the moment one
/// deployment is updated and the other is not, and the failure it produces is a buyer clicking
/// "Place bid" and meeting a `402` from a lane the page still believed was open. One fact, from
/// the process that holds it:
///
/// - `checkout` — a checkout rail is installed, so `POST /v1/checkout/intents` can prepare a
///   payment. `false` under the fake rail outside demo mode, where every checkout route is `503`.
/// - `required` — the direct money lanes answer `402`, so a purchase **must** go through the
///   checkout. The two are separate because they are separate settings: a deployment can have a
///   rail while the direct lanes stay open (demo), and the page renders differently for each.
pub async fn terms(State(state): State<AppState>) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "tos": LEGAL_VERSIONS.tos,
        "privacy": LEGAL_VERSIONS.privacy,
        "disclosures": LEGAL_VERSIONS.disclosures,
        "checkout": state.checkout.is_some(),
        "required": state.checkout_required,
    }))
}
#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        reason = "an unexpected value is the assertion under test"
    )]

    use axum::http::HeaderMap;

    use super::client_origin_from;

    fn forwarded(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            value.parse().expect("a header value the test wrote"),
        );
        headers
    }

    /// ingress-nginx APPENDS, so hop 0 is whatever the caller sent. Keyed on hop 0, a fresh value
    /// per request would keep the per-origin limit counting to one, for ever.
    #[test]
    fn a_forged_leading_hop_does_not_choose_the_limit_key() {
        let a = client_origin_from(&forwarded("11.11.11.11, 203.0.113.7"), 1);
        let b = client_origin_from(&forwarded("22.22.22.22, 203.0.113.7"), 1);
        assert_eq!(a.as_deref(), Some("203.0.113.7"));
        assert_eq!(
            a, b,
            "two requests from one origin must share a key however the caller decorates the header"
        );
    }

    /// The control: the SAME function does distinguish two real origins. Without it "they are
    /// equal" would be satisfied by a function that always answered the same thing.
    #[test]
    fn two_real_origins_get_two_keys() {
        assert_ne!(
            client_origin_from(&forwarded("11.11.11.11, 203.0.113.7"), 1),
            client_origin_from(&forwarded("11.11.11.11, 198.51.100.9"), 1),
        );
    }

    /// A second trusted proxy moves the hop one to the left — and is opt-in for exactly that
    /// reason: it is also one more hop a caller could forge if the proxy is not really there.
    #[test]
    fn each_trusted_hop_moves_one_to_the_left() {
        let headers = forwarded("11.11.11.11, 203.0.113.7, 198.51.100.9");
        assert_eq!(
            client_origin_from(&headers, 1).as_deref(),
            Some("198.51.100.9")
        );
        assert_eq!(
            client_origin_from(&headers, 2).as_deref(),
            Some("203.0.113.7")
        );
    }

    /// A chain shorter than the trusted count still yields a key. `None` would be an exemption
    /// bought with a short header.
    #[test]
    fn a_short_chain_still_yields_a_key() {
        assert_eq!(
            client_origin_from(&forwarded("203.0.113.7"), 3).as_deref(),
            Some("203.0.113.7")
        );
        assert_eq!(client_origin_from(&HeaderMap::new(), 1), None);
    }
}
