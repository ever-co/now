// SPDX-License-Identifier: Apache-2.0
//! The rank lane over HTTP (spec 006): claim a position on a daily board, and read the board.
//!
//! Identity on this money path follows `market.rs`'s bid rule: a presented session PINS the
//! seller — rank belongs to the session's own handle, no matter what the body claims — and a
//! dead session is a `401`, never a quiet fallback. D77 closed the former body-supplied seller
//! lane for every launch; it survives only as an explicit known-bad test posture.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
};
use ever_now_core::{Currency, Money};
use ever_now_plugin_ranks::{ClaimRequest, MANIFEST, RankPolicy, board, day_of, place_claim};
use serde::Deserialize;
use sqlx::Acquire as _;
use time::OffsetDateTime;

use crate::AppState;

/// A rank claim, as posted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimBody {
    /// Who buys rank. Caller-supplied until auth lands.
    pub seller: String,
    /// The claim in minor units; fees are charged on top (D32).
    pub amount_minor: i64,
    /// ISO-4217 code.
    pub currency: String,
    /// `human`, `agent` or `team` — which board segment (D54, D118).
    pub market: String,
    /// Locale scope; omitted = the unscoped board (D19 Phase 3.1).
    #[serde(default)]
    pub locale: String,
    /// The caller's idempotency key. Reuse on retry.
    pub idempotency_key: String,
}

/// Board query parameters.
#[derive(Debug, Deserialize)]
pub struct BoardQuery {
    /// `human` (default), `agent` or `team` (D54, D118).
    ///
    /// The tag board's own enum rather than a string, so a market that is not a board is a `400`
    /// here exactly as it is there, and never a 200 with an empty board that reads as a quiet day
    /// (spec 032 FR-003). The JSON echo is the same lowercase spelling it always was.
    #[serde(default = "crate::board::default_market")]
    pub market: crate::board::Market,
    /// Locale scope; omitted = the unscoped board.
    #[serde(default)]
    pub locale: String,
    /// Which column the board is ordered by (D48's default, D56's two alternatives).
    ///
    /// Shared with the tag board's own query type rather than re-declared, because the three
    /// orderings are one product rule and a second `enum Sort` is a second thing that can grow a
    /// fourth value on one surface only. The cross-tag boards honour this parameter too
    /// (`?sort=earned` on `/v1/boards/today` is not the paid-rank
    /// output), so D56's *"should be possible to switch view to sort by … hours sold or by $
    /// earned"* was true of one board out of four.
    ///
    /// `/v1/tags/{slug}/claims` takes this type too and does not sort; an unread default is
    /// cheaper than a second query type whose two copies drift.
    #[serde(default = "crate::board::default_sort")]
    pub sort: crate::board::Sort,
    /// Which page of a global board, 1-based (D114). Read by `/v1/boards/today` and
    /// `/v1/boards/all` only; every other board that takes this type ignores it.
    #[serde(default)]
    pub page: Option<i64>,
    /// Rows per page on those two boards. Omitted, it is the 25 they always sent, so a caller
    /// that never asked for a page reads what it always read.
    #[serde(default)]
    pub per_page: Option<i64>,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// The canonical slug for a path segment, or a `422` naming what to do about it.
///
/// Applied on BOTH the read and the write path, which is the only arrangement that works. Only on
/// the write and a reader asking for `Marketing` gets an empty board while the claims sit under
/// `marketing`; only on the read and every spelling still mints its own board. Because
/// `canonical_slug` is idempotent, applying it twice — here, and again on a stored value — cannot
/// drift.
///
/// This is the half of §2.6's duplicate defence that needs no judgement. Synonyms (`seo` versus
/// `search-engine-optimization`) need the picker's "did you mean" step, and merging two boards
/// that already hold money needs an admin who can authorise it.
fn canonical_tag(slug: &str) -> Result<String, (StatusCode, String)> {
    ever_now_plugin_tags::slug::canonical_slug(slug).map_err(|refusal| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            refusal.message().to_owned(),
        )
    })
}

/// The canonical slug for a tag somebody is about to BUY onto, or the refusal to show them.
///
/// [`canonical_tag`] plus the reserved screen, in one function because the write path always
/// wants both and the read path must never have the second: a reserved board that somehow exists
/// still has to RENDER, since turning a board holding real money into a 422 is worse than the
/// board existing. Keeping them separate is what makes that asymmetry a fact about which function
/// a caller picked rather than a flag somebody has to remember.
///
/// D74 §2.15 as re-scoped by D99 §3: any payer may mint any tag EXCEPT the words that let
/// somebody stand up `/tag/ever-now-staff` for five dollars and be mistaken for us. The list is
/// deliberately narrow and is NOT `ever_now_core`'s handle reserved list — fifteen of this
/// product's own starter tags are in that one.
///
/// # Errors
/// `422` for a slug with no canonical form, or one that is reserved or folds onto something that
/// is.
fn mintable_tag(slug: &str) -> Result<String, (StatusCode, String)> {
    let slug = canonical_tag(slug)?;
    ever_now_plugin_tags::reserved::refuse_reserved_mint(&slug).map_err(|refusal| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            refusal.message().to_owned(),
        )
    })?;
    Ok(slug)
}

/// The identity seam, same shape as `place_bid`: the session pins the seller. Rank is bought FOR
/// the session's own handle — a claim naming anyone else is either the guest lane (no credential
/// at all) or a refusal, never a way to spend as somebody you are not.
///
/// Split out of [`place`] rather than inlined: that handler carries two independent gates — this
/// one and the pre-payment screen below it — and holding both plus the seam in one function would
/// put it past what fits on a screen.
///
/// # Who pays, beside who ranks
///
/// It returns BOTH halves, because they are different values. `seller` is the handle the board
/// row is bought for; `payer` is the account id the capture and settle post against. The auction
/// lane pins its bidder to `account.id` (`market::place_bid`) the same way. With only the handle,
/// the ranks plugin would compose its capture from it, the worker's rail would park the movement
/// as "not an account id", and the compensation would reverse every posting while the board still
/// displayed the position as paid.
///
/// On the guest lane the two are the SAME string, deliberately. There is no account, and a
/// body-supplied name reaching the rail must be refused there rather than coerced into an
/// identity nobody owns.
///
/// # Errors
/// `401` on a dead session; `403` on a suspended account; `409` before a handle is claimed; `422`
/// on a guest claim that names no seller.
async fn resolve_seller(
    state: &AppState,
    headers: &HeaderMap,
    named: String,
) -> Result<(String, String), (StatusCode, String)> {
    match crate::auth::request_account(state, headers).await? {
        Some(account) => {
            // D78 §2 enforcement. Before the handle check, because a suspended account with no
            // handle should read the suspension, not a lecture about claiming one.
            if let Some(refusal) = crate::auth::refuse_suspended(&account, "claim rank") {
                return Err(refusal);
            }
            let payer = account.id.clone();
            let seller = account.handle.ok_or((
                StatusCode::CONFLICT,
                "claim a handle first: rank belongs to a seller, and your account has no \
                 handle yet"
                    .to_owned(),
            ))?;
            Ok((seller, payer))
        }
        None if crate::auth::presents_credential(headers) => Err((
            StatusCode::UNAUTHORIZED,
            "your session has ended: sign in again".to_owned(),
        )),
        None => {
            // The same gate the bid lane holds: with `EVER_NOW_REQUIRE_AUTH` set, rank can only be
            // bought FOR a handle somebody proved they hold, so no board row can name a seller
            // the payer merely typed.
            if state.require_auth {
                return Err(crate::auth::gate_closed("claim rank"));
            }
            if named.is_empty() || named.len() > 128 {
                return Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "a claim must name its seller".to_owned(),
                ));
            }
            Ok((named.clone(), named))
        }
    }
}

/// Refuses a rank claim that does not fit the caps the operator set on the presented key.
///
/// A no-op for a session-authenticated person, who is uncapped.
///
/// # Errors
/// `403` over a cap; `503` on storage failure.
async fn refuse_claim_over_cap(
    conn: &mut sqlx::PgConnection,
    actor: Option<&crate::auth::Actor>,
    request: &ClaimRequest,
    currency: &str,
) -> Result<(), (StatusCode, String)> {
    // The seller first: a claim onto a deactivated seller is refused for everyone, capped or not.
    refuse_deactivated_seller(conn, &request.seller).await?;
    let Some(actor) = actor else { return Ok(()) };
    crate::auth::refuse_over_cap(conn, actor, request.amount.minor(), currency).await
}

/// Books a placed rank claim against the operator's key, inside the placement's own transaction —
/// a claim that committed and a spend row that did not would be a budget quietly larger than the
/// operator set.
///
/// # Errors
/// `503` on storage failure.
async fn book_claim_against_key(
    tx: &mut sqlx::PgConnection,
    actor: Option<&crate::auth::Actor>,
    request: &ClaimRequest,
    currency: &str,
) -> Result<(), (StatusCode, String)> {
    let Some(actor) = actor else { return Ok(()) };
    crate::auth::book_key_spend(
        tx,
        actor,
        request.amount.minor(),
        currency,
        "claim",
        Some(&request.idempotency_key),
    )
    .await
}

/// Rank is not sold onto a seller its workspace deactivated (spec 034 US9.2): the seller is off
/// every public surface, so a paid position there would be money for a row nobody can see.
async fn refuse_deactivated_seller(
    conn: &mut sqlx::PgConnection,
    seller: &str,
) -> Result<(), (StatusCode, String)> {
    // A deactivated seller, or an account of a suspended workspace, takes no new rank either.
    crate::seller_workspace::refuse_closed_seller(conn, seller).await
}

/// POST `/v1/tags/{slug}/claims` — pay onto today's board (or top an existing claim up).
///
/// # Errors
/// `503` without a database; `422` for malformed values; `409` when the money path refuses or the
/// tag name is held by the screen.
pub async fn place(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    headers: HeaderMap,
    // `DeferredJson`, not `Json` — see the gate comment below and `market::place_bid`, which had
    // the identical defect. Axum runs a body extractor before the handler's first line, so the
    // "before the body is read" ordering this handler documents was never the ordering that ran.
    body: crate::auth::DeferredJson<ClaimBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // Same order as the bid lane, and for the same reason: under a real rail rank is bought by
    // paying for it, and the payment door is named BEFORE the sign-in door — a caller carrying
    // nothing would otherwise get a 401 that points nowhere, on a deployment whose purchase route
    // takes no credential. See `market::place_bid` for the full reasoning; the two lanes must agree.
    if state.checkout_required {
        return Err(crate::checkout_required());
    }
    // Then the closed lane, before the body is read, so a credential-free caller cannot map which
    // bodies are well-formed from the 401/422 difference. Header-only, no database round trip.
    if state.require_auth && !crate::auth::presents_credential(&headers) {
        return Err(crate::auth::gate_closed("claim rank"));
    }
    // Only now is the body looked at. An authorised caller's refusal for a genuinely bad body is
    // unchanged byte for byte — Axum's own rejection, its own status and text. Only the precedence
    // moved, to the one the comment above always described.
    let body = crate::auth::body_after_authority(body)?;
    let slug = mintable_tag(&slug)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let currency = Currency::from_code(&body.currency)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;
    if body.idempotency_key.is_empty() || body.idempotency_key.len() > 128 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "an idempotency key must be 1–128 bytes".to_owned(),
        ));
    }

    let (seller, payer) = resolve_seller(&state, &headers, body.seller).await?;
    // Resolved a second time rather than threaded out of `resolve_seller`: that function answers
    // one question (whose handle is this rank for) and already has four branches, and the caps are
    // a different question asked of the same credential. One extra read on a lane that is about to
    // write money is not the cost worth optimising here.
    let actor = crate::auth::request_actor(&state, &headers).await?;

    let request = ClaimRequest {
        seller,
        payer,
        tag: slug,
        locale: body.locale,
        market: body.market,
        amount: Money::from_minor(body.amount_minor, currency),
        idempotency_key: body.idempotency_key,
        rail_ref: None,
    };

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    // The operator's caps (D4, D96 §2), before the board-kind rule and before the screen: a
    // purchase the caps forbid should not be queueing a tag name for moderation on its way to
    // being refused.
    refuse_claim_over_cap(&mut conn, actor.as_ref(), &request, currency.code()).await?;

    // ── a seller may only buy rank on the board of the kind they are (D54.1, D118) ────
    //
    // Before the screen and before a single ledger entry, because the alternative to refusing is
    // taking money for a position the product says cannot exist. The rule is one function
    // because three doors apply it — this lane, the checkout intent, and the booking that places
    // what an intent prepared — and on a deployment with a real rail the checkout is the only one
    // open. This judgement keeps a wrong board from queueing a tag for the screen; the binding
    // one is taken again under the seller's lock in the claim's own transaction, below.
    refuse_wrong_board(&mut conn, &request.seller, &request.market).await?;

    // ── the tag name is screened BEFORE any money moves (D85, AUP §8.1) ───────
    //
    // This is the one screened surface where "hold the content" has no meaning: a tag board does
    // not exist until a claim pays for it, so there is nothing to hold — there is
    // only a payment to take or refuse. D85 is silent on it, and the conservative reading is the
    // one taken here: **the claim is refused and no money moves**, with the name queued so a staff
    // approval can clear a false positive and let the claimant retry.
    //
    // The alternative — take the money and hold the board — would strand a paid claim on a board
    // nobody can see, and no ruling authorises that. `moderation_holds_a_tag_mint_without_moving_money`
    // asserts the ledger is untouched, with a passing control that proves it does move otherwise.
    let now = OffsetDateTime::now_utc();
    let submission = ever_now_plugin_moderation_ai::store::NewSubmission::new(
        ever_now_moderation_api::Surface::TagName,
        "tag",
        &request.tag,
        &request.tag,
    );
    let decision = crate::moderation::decide(&state, &mut conn, &submission).await?;
    if !decision.publishes() {
        let mut tx = conn.begin().await.map_err(service_unavailable)?;
        crate::moderation::record(&state, &mut tx, &submission, &decision, now).await?;
        tx.commit().await.map_err(service_unavailable)?;
        return Err((
            StatusCode::CONFLICT,
            crate::moderation::held_message(ever_now_moderation_api::Surface::TagName),
        ));
    }

    let mut tx = conn.begin().await.map_err(service_unavailable)?;
    refuse_wrong_board_held(&mut tx, &request.seller, &request.market).await?;
    crate::moderation::record(&state, &mut tx, &submission, &decision, now).await?;
    let claimed = place_claim(
        &mut tx,
        &request,
        OffsetDateTime::now_utc(),
        &RankPolicy::defaults(),
    )
    .await
    .map_err(|error| match error {
        ever_now_core::EverNowError::Invalid { .. } => {
            (StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
        }
        other => (StatusCode::CONFLICT, other.to_string()),
    })?;
    ever_now_plugin_host::apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &state.money_scope,
        &claimed.effects,
    )
    .await
    .map_err(|error| (StatusCode::CONFLICT, error.to_string()))?;

    book_claim_against_key(&mut tx, actor.as_ref(), &request, currency.code()).await?;
    tx.commit().await.map_err(service_unavailable)?;
    Ok(Json(claimed.response))
}

/// GET `/v1/tags/{slug}/claims` — today's REAL daily board: who paid what, highest first.
///
/// Distinct from `/v1/tags/{slug}/board`, which still serves the seeded scale corpus for
/// measurement; this one is the money-backed board the product ships. The two merge when the
/// corpus seeder writes claims instead of seed rows.
///
/// # Errors
/// `503` without a database.
pub async fn today(
    State(state): State<AppState>,
    Path(slug): Path<String>,
    Query(query): Query<BoardQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let slug = canonical_tag(&slug)?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let now = OffsetDateTime::now_utc();
    let rows = board(
        &mut conn,
        &slug,
        &query.locale,
        query.market.column_value(),
        day_of(now),
        100,
    )
    .await
    .map_err(service_unavailable)?;
    Ok(Json(serde_json::json!({
        "tag": slug,
        "locale": query.locale,
        "market": query.market,
        "day": day_of(now).to_string(),
        // The board's basis, disclosed on the payload itself (D48): rank IS what was paid.
        "ordering": "paid",
        "rows": rows,
    })))
}

/// **A seller buys rank on the board of what they are, and on no other** (D54.1, amended by D118)
/// — [`ever_now_checkout::seller_kind::board_refusal`], whose documentation is the rule, as this
/// lane's `422`. `422` and not `409`: the body is well-formed but one of its values is wrong, and
/// the message names the value to send instead so a caller can retry without guessing.
///
/// The web form may offer every board (the dashboard defaults it to the seller's own kind); the
/// server is the enforcement.
///
/// # Errors
/// `422` naming the board to use; `503` on storage failure.
pub(crate) async fn refuse_wrong_board(
    conn: &mut sqlx::PgConnection,
    seller: &str,
    market: &str,
) -> Result<(), (StatusCode, String)> {
    match ever_now_checkout::seller_kind::board_refusal(conn, seller, market)
        .await
        .map_err(service_unavailable)?
    {
        Some(refusal) => Err((StatusCode::UNPROCESSABLE_ENTITY, refusal)),
        None => Ok(()),
    }
}

/// [`refuse_wrong_board`] again, inside the transaction that places the claim and under the
/// seller's kind lock ([`ever_now_checkout::seller_kind::hold`]), so the judgement and the claim
/// it permits are one decision.
///
/// The first judgement in [`place`] runs on a bare connection, before the screen, and the screen
/// can be a model call: a profile save landing between the two (a card-less seller declaring
/// `team`) would leave a `human` claim judged against a seller who no longer exists. The lock
/// makes this re-read see that save, or makes the save wait for this claim and then see it.
///
/// # Errors
/// As [`refuse_wrong_board`].
async fn refuse_wrong_board_held(
    tx: &mut sqlx::PgConnection,
    seller: &str,
    market: &str,
) -> Result<(), (StatusCode, String)> {
    ever_now_checkout::seller_kind::hold(&mut *tx, seller)
        .await
        .map_err(service_unavailable)?;
    refuse_wrong_board(tx, seller, market).await
}
