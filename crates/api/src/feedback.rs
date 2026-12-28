// SPDX-License-Identifier: Apache-2.0
//! Two-sided double-blind feedback over HTTP (spec 008, ruling D5).
//!
//! # This module is the trust seam, and it is the only place that can be
//!
//! Plugins never depend on each other, so `ever-now-plugin-feedback` cannot read `p_auction.slot`.
//! It therefore cannot know, on its own, that two people really traded a block. This file can: it
//! is the composition root, it sees both plugins, and it does exactly three things before handing
//! the plugin anything —
//!
//! 1. reads the sold slot from the auction (`service::sold_block`),
//! 2. pins the caller to their **session**, never to a body field, and
//! 3. decides which of the block's two parties — if either — that session is.
//!
//! Everything after that is the plugin's: the window, the reveal, one review per side, and who may
//! read what. The plugin re-checks the parties against its **stored** block rather than against
//! what this file passes, so a defect here cannot rewrite a pair that already exists.
//!
//! # A body-supplied identity is not a credential
//!
//! Both party-facing routes require a live session **always**, whatever `EVER_NOW_REQUIRE_AUTH` says —
//! `crate::auth::session_only`, the same rule the escrow gate holds. `GET /v1/slots/{id}` names
//! the buyer without a credential, so a body-supplied reviewer would let anyone who can read a slot
//! review as its buyer, on the one surface whose entire purpose is that reviews are attributable.
//!
//! **A guest buyer therefore cannot leave feedback**, and that is the honest consequence rather
//! than an oversight: a bid may be placed anonymously (it mints a throwaway identity and commits
//! only the bidder), but nothing later can prove that anonymous bidder is the person now typing.
//! The escrow gate has the same shape for the same reason.
//!
//! # Reviewer text is screened before it can be read (D85)
//!
//! A review comment is free text one stranger writes about another, published on the subject's
//! profile — the highest-stakes user text on Ever Now, because the person it describes cannot edit it.
//! It goes through the same pre-publication screen as a bio or a tag name, on its own
//! `Surface::FeedbackText`, and a held comment is refused with the surface's own message rather
//! than stored and hidden.
//!
//! **Refused, not silently stripped.** Accepting the rating and dropping the comment would leave
//! the reviewer believing they had said something, and the subject reading a bare score with no
//! reason — so the whole submission is a `409` and the reviewer can rewrite it while the window
//! is still open. The rating alone is not screened: an integer between 1 and 5 has no content to
//! screen, and refusing one would be a moderation decision about an opinion rather than about
//! text.
//!
//! The screen is keyed on `(surface, subject_id)` = `(feedback.text, "{block}:{role}")` rather
//! than on the block alone. The two sides of one pair are two independent pieces of text, and a
//! shared subject would let one side's held comment supersede the other's and publish it — the
//! same argument `ProfileTagline` and `ProfileBio` are split under.
//!
//! # Review weight, and the seam it comes through (D5/D57, spec 019 FR-041)
//!
//! A linked-account sale earns no review weight, and the verdict is composed HERE because neither
//! owner may call the other: the rail knows which accounts share a payment instrument and the
//! feedback plugin knows what a block is, and T4 forbids the edge between them. So this module
//! asks `CheckoutBackend::linked_parties` — the same read the boards use for the same rule — and
//! hands the answer to the plugin, which already refuses a weightless block that carries no reason
//! (D57.2) and whose two public queries already filter on the flag.
//!
//! # The one seam still shaped and not yet wired
//!
//! **The tag** (D5: reviews display with the slot's tag). `p_auction.slot` carries no tag — tags
//! live in the rank lane and a sale is not tagged — so this passes an empty one. The column, the
//! field and the display slot exist; filling them is a change to the auction, not to feedback.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode},
};
use ever_now_plugin_auction::service;
use ever_now_plugin_feedback::{
    BlockFacts, FeedbackPolicy, MANIFEST, Submission, pair_view, reviews_for, submit, summary_for,
};
use serde::Deserialize;
use sqlx::Acquire as _;
use time::OffsetDateTime;

use crate::AppState;

/// Which side of the block an author is, as a stored string for the screen's subject id.
///
/// The plugin decides the same thing from its own stored block and is the authority on it; this is
/// only for naming the moderation subject, and it names the SIDE rather than the account so a
/// held comment cannot be looked up by who wrote it. Falls back to the block id alone for an
/// author who is neither party — a case the caller has already refused with a `403`, so the
/// fallback exists to keep this total rather than to be reached.
fn author_role(facts: &BlockFacts, author: &str) -> &'static str {
    if author == facts.seller {
        "seller"
    } else if author == facts.buyer {
        "buyer"
    } else {
        "party"
    }
}

/// The most reviews one profile read returns.
///
/// A page bound rather than a truth bound: the summary beside the list counts the whole
/// population, so a truncated list never turns a well-reviewed seller into a lightly-reviewed one.
const REVIEW_PAGE: i64 = 50;

/// A review, as posted.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewBody {
    /// The score. The scale is `FeedbackPolicy`'s, and this endpoint reads it from there.
    pub rating: i16,
    /// Free text. Absent and empty are the same thing: a rating with no words is still a review.
    #[serde(default)]
    pub comment: Option<String>,
}

/// How many reviews to return.
#[derive(Debug, Deserialize)]
pub struct ReviewQuery {
    /// Page size, capped at [`REVIEW_PAGE`].
    #[serde(default)]
    pub limit: Option<i64>,
}

fn service_unavailable<E: core::fmt::Display>(error: E) -> (StatusCode, String) {
    (StatusCode::SERVICE_UNAVAILABLE, error.to_string())
}

/// Domain refusals, mapped.
///
/// Everything the plugin refuses at this point is a conflict with the state of the world — the
/// window has not opened, it has closed, this side has already reviewed, the caller is not a party
/// — so `409`. A **malformed** submission never reaches here: `POST` checks the shape against the
/// same `FeedbackPolicy` the plugin uses and answers `422` itself, which is what stops "your rating
/// is out of range" from arriving as a conflict.
fn domain_error(error: ever_now_core::EverNowError) -> (StatusCode, String) {
    match error {
        ever_now_core::EverNowError::NotFound { .. } => (StatusCode::NOT_FOUND, error.to_string()),
        ever_now_core::EverNowError::Invalid { .. } => (StatusCode::CONFLICT, error.to_string()),
        other => (StatusCode::SERVICE_UNAVAILABLE, other.to_string()),
    }
}

/// Which of a block's two parties this account is, and the name the block knows them by.
///
/// The two sides are identified differently and that is not an inconsistency to paper over: a
/// seller is a **handle** (they listed time under it, and it is the address their profile lives
/// at), while a buyer is an **account id** (a bid commits an account, and may be placed before any
/// handle exists). So both are tried, and the string returned is the one the block stores — which
/// is what the plugin will match against its own row.
fn party_of(account: &ever_now_auth::Account, seller: &str, buyer: &str) -> Option<String> {
    if account.id == buyer {
        return Some(buyer.to_owned());
    }
    if account.handle.as_deref() == Some(seller) {
        return Some(seller.to_owned());
    }
    None
}

/// FR-041's verdict for one block: whether the pair carries review weight, and the reason if not.
///
/// The same question the boards ask of the same rail, asked once more here because the answer has
/// to be FROZEN into the block: `p_feedback.block` is written by the first submission and
/// deliberately never updated, so this verdict is reached now or not at all.
///
/// # 🔑 It fails the OPPOSITE way to the board's, and that is not an oversight
///
/// A board recomputes on every read, so a rail that cannot answer costs one page and the next
/// request tries again — failing towards no credit is free there, and that is what `counted_for`
/// does. A block is written ONCE. An error here would refuse a review outright, and a rail outage
/// would strip weight from honest pairs permanently: `counts` appears in no `UPDATE` anywhere, so
/// there is no path back. So an unanswerable rail leaves the pair counting.
///
/// A deployment that records no instrument identity at all is the other case, and it is handled
/// loudly rather than silently: `linkage_ready()` is false, nothing is excluded because nothing
/// can be computed, and the rail says so at boot naming the variable that is missing.
///
/// # Errors
/// `503` when the rail is configured to answer and then fails to — the one case where refusing is
/// right, because a failed read is not the same fact as an empty one.
async fn review_weight(
    state: &AppState,
    conn: &mut sqlx::PgConnection,
    seller: &str,
    buyer: &str,
) -> Result<(bool, Option<String>), (StatusCode, String)> {
    let Some(deps) = state
        .checkout
        .as_ref()
        .filter(|deps| deps.backend.linkage_ready())
    else {
        return Ok((true, None));
    };
    // One seller, one buyer: the batched shape the boards need for a page of rows, asked here about
    // the single pair in front of us.
    let sellers = [seller.to_owned()];
    let buyers = [buyer.to_owned()];
    let linked = deps
        .backend
        .linked_parties(conn, &deps.scope.platform_entity, &sellers, &buyers)
        .await
        .map_err(service_unavailable)?;
    if linked.contains(&(seller.to_owned(), buyer.to_owned())) {
        // Read by BOTH parties through the pair view, so it is worded for either of them, and it
        // names no rule number — it is the sentence a person is owed, not a citation. It also says
        // what did NOT happen: a reader's first assumption on seeing a review discounted is that
        // the sale was discounted too, and FR-041 is explicit that it was not. The plugin and the
        // database each refuse a weightless block that carries no reason at all.
        return Ok((
            false,
            Some(
                "This block was bought from an account this market records as the seller's own, \
                 so the reviews carry no public weight. The sale, the money and the fees are \
                 unchanged."
                    .to_owned(),
            ),
        ));
    }
    Ok((true, None))
}

/// POST `/v1/slots/{id}/feedback` — review the other party to a block that has ended.
///
/// # Errors
/// `401` for any caller without a live session — a body-supplied identity is not one;
/// `403` for a signed-in caller who is not one of the block's two parties;
/// `404` for an unknown slot; `422` for a malformed review; `409` when the block's state refuses
/// it (not ended, window closed, already reviewed with different content); `503` without a
/// database.
pub async fn leave(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
    // Deferred, so the CALLER is judged before the body is — `auth::malformed_body` carries the
    // reason. As a bare `Json<ReviewBody>` this route told a caller with no session which fields a
    // review accepts, by rejecting the ones it does not, before ever saying "sign in".
    body: Result<Json<ReviewBody>, JsonRejection>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let account = crate::auth::session_only(&state, &headers, "leave feedback").await?;
    let Json(body) = body.map_err(|rejection| crate::auth::malformed_body(&rejection))?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };

    let policy = FeedbackPolicy::defaults();
    let submission_shape = Submission {
        author: String::new(),
        rating: body.rating,
        comment: body.comment.unwrap_or_default(),
    };
    // The shape first, and with the plugin's own policy: a rating outside the scale is a malformed
    // request, not a conflict, and the caller should not have to read a `409` to learn it.
    policy
        .check_submission(&submission_shape)
        .map_err(|error| (StatusCode::UNPROCESSABLE_ENTITY, error.to_string()))?;

    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let mut tx = conn.begin().await.map_err(service_unavailable)?;

    let Some(block) = service::sold_block(&mut tx, &id)
        .await
        .map_err(service_unavailable)?
    else {
        return Err((StatusCode::NOT_FOUND, format!("slot `{id}`")));
    };
    // `403` rather than `404` here, unlike the read below: this caller asserted they are a party
    // and is entitled to be told they are not. It discloses nothing new — `GET /v1/slots/{id}`
    // already names both parties without a credential.
    let Some(author) = party_of(&account, &block.seller, &block.buyer) else {
        return Err((
            StatusCode::FORBIDDEN,
            "only the two parties to a block may review it".to_owned(),
        ));
    };
    // A block nobody paid for — its capture declined, the gate `void` — was never a purchase, and
    // D5 attaches a review pair to a PURCHASED block (spec 033). A parked
    // capture is not refused here: its outcome is unknown, and only a definitive decline is `void`.
    if block.release_state == service::VOID {
        return Err((
            StatusCode::CONFLICT,
            "this block was never paid for: the payment's capture was declined, so there is \
             nothing to review"
                .to_owned(),
        ));
    }

    let (counts, no_weight_reason) =
        review_weight(&state, &mut tx, &block.seller, &block.buyer).await?;

    let facts = BlockFacts {
        block_id: block.id,
        seller: block.seller,
        buyer: block.buyer,
        // Shaped, not wired — see the module note. Empty is honest; a placeholder would not be.
        tag: String::new(),
        ended_at: block.end_at,
        counts,
        no_weight_reason,
    };
    let submission = Submission {
        author,
        ..submission_shape
    };

    // ── the comment is screened BEFORE the review exists (D85, AUP §8.1) ──────
    //
    // Inside the same transaction the review is written in, so a hold that could not be recorded
    // rolls the review back with it: there is no ordering in which held text becomes readable.
    //
    // An empty comment skips the screen rather than filing an empty submission. A rating with no
    // words is a complete review under D5, and queueing zero bytes for a human to read would put
    // noise in the moderation queue proportional to the number of people who chose not to explain
    // themselves.
    let now = OffsetDateTime::now_utc();
    if !submission.comment.trim().is_empty() {
        let subject_id = format!(
            "{}:{}",
            facts.block_id,
            author_role(&facts, &submission.author)
        );
        let screened = ever_now_plugin_moderation_ai::store::NewSubmission::new(
            ever_now_moderation_api::Surface::FeedbackText,
            "feedback",
            &subject_id,
            &submission.comment,
        );
        let decision = crate::moderation::decide(&state, &mut tx, &screened).await?;
        crate::moderation::record(&state, &mut tx, &screened, &decision, now).await?;
        if !decision.publishes() {
            // 🔴 COMMIT, and then refuse — two acts, in that order.
            //
            // Dropping the transaction without committing would keep the held text out of the
            // database, which is right. But `crate::moderation::record` writes the QUEUE ROW inside
            // the caller's transaction, so the row would be rolled back with it: nothing would
            // reach the desk, no human could rule on it, and `decide` would find no prior decision
            // to replay on the retry. A false positive would be permanent, and invisible.
            //
            // Committing writes the submission row and NOT the review: `submit` has not run, so
            // there is no review to become readable. The invariant — held text is never published
            // — is about what was written, and is untouched by whether the RECORD of the hold
            // survives. The profile route commits on a hold the same way.
            tx.commit().await.map_err(service_unavailable)?;
            return Err((
                StatusCode::CONFLICT,
                crate::moderation::held_message(ever_now_moderation_api::Surface::FeedbackText),
            ));
        }
    }

    let submitted = submit(&mut tx, &facts, &submission, now, &policy)
        .await
        .map_err(domain_error)?;
    ever_now_plugin_host::apply(
        &mut tx,
        MANIFEST.id,
        MANIFEST.capabilities,
        &state.money_scope,
        &submitted.effects,
    )
    .await
    .map_err(|error| (StatusCode::CONFLICT, error.to_string()))?;
    tx.commit().await.map_err(service_unavailable)?;

    Ok(Json(
        serde_json::to_value(&submitted.view).map_err(service_unavailable)?,
    ))
}

/// GET `/v1/slots/{id}/feedback` — the pair, as one of its two parties sees it.
///
/// **The counterpart's review is absent until the pair reveals**, and that is enforced in the
/// plugin's SQL rather than here: this handler serialises whatever the view holds, and the view
/// cannot hold a hidden review because the query that would have fetched one carries the reveal
/// predicate.
///
/// A stranger and an unknown block answer identically — `404`. A distinct "you are not a party"
/// would confirm that a block exists, and on a read that is enumeration.
///
/// # Errors
/// `401` without a live session; `404` for an unknown block or a caller who is not a party;
/// `503` without a database.
pub async fn pair(
    State(state): State<AppState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let account = crate::auth::session_only(&state, &headers, "read your feedback").await?;
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;

    // Both identities are offered to the plugin, which matches against its stored block: a seller
    // is known by handle and a buyer by account id, and this read has no slot to tell it which.
    let now = OffsetDateTime::now_utc();
    let mut viewers = vec![account.id.clone()];
    if let Some(handle) = account.handle.clone() {
        viewers.push(handle);
    }
    for viewer in viewers {
        if let Some(view) = pair_view(&mut conn, &id, &viewer, now)
            .await
            .map_err(service_unavailable)?
        {
            return Ok(Json(
                serde_json::to_value(&view).map_err(service_unavailable)?,
            ));
        }
    }
    Err((StatusCode::NOT_FOUND, format!("no feedback on `{id}`")))
}

/// GET `/v1/profiles/{handle}/feedback` — the public reviews about one party, and their total.
///
/// No credential: revealed reviews are public, which is the point of them. The list and the
/// summary come from the same two gated queries, so a review can never be counted and hidden or
/// shown and uncounted.
///
/// # Errors
/// `503` without a database.
pub async fn public(
    State(state): State<AppState>,
    Path(handle): Path<String>,
    Query(query): Query<ReviewQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let Some(pool) = state.pool.as_ref() else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "no database".to_owned()));
    };
    let mut conn = pool.acquire().await.map_err(service_unavailable)?;
    let now = OffsetDateTime::now_utc();
    let limit = query.limit.unwrap_or(REVIEW_PAGE).clamp(1, REVIEW_PAGE);

    let reviews = reviews_for(&mut conn, &handle, now, limit)
        .await
        .map_err(service_unavailable)?;
    let summary = summary_for(&mut conn, &handle, now)
        .await
        .map_err(service_unavailable)?;

    Ok(Json(serde_json::json!({
        "subject": handle,
        "count": summary.count,
        "rating_sum": summary.rating_sum,
        // Hundredths of a star, computed by integer arithmetic in one place. `null` with no
        // reviews — never a zero, which reads as "rated badly" rather than "not yet rated".
        "average_centi": summary.average_centi(),
        "reviews": reviews,
    })))
}
