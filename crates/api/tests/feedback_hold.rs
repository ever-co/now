// SPDX-License-Identifier: Apache-2.0
//! **A held review comment must be releasable — and it was not.**
//!
//! # The defect
//!
//! A review's comment goes through the pre-publication screen (D85, AUP §8.1) inside the same
//! transaction the review is written in, so held text can never become readable. That part is
//! right. What was wrong is what happened next: on a hold the handler returned `409` and DROPPED
//! the transaction — and `crate::moderation::record` writes the queue row **inside the caller's
//! transaction**, so the row went with it.
//!
//! Nothing reached the queue. No human could see the submission, let alone approve it. And the
//! retry could not recover either: `decide` replays a PRIOR decision, and there was none to find,
//! so the same comment was re-screened and held again, for ever. The route's own comment claimed
//! the opposite — *"the hold above is re-recorded on the retry through `prior_decision`, which is
//! what makes a staff approval able to clear a false positive"* — which was the intention and not
//! the behaviour.
//!
//! The profile lane is the control that shows this is an asymmetry rather than the house style:
//! `crates/api/src/profiles.rs` COMMITS on a hold, keeps the live value and returns a notice,
//! leaving a row a human can rule on.
//!
//! # And the staff desk refused it on a stale premise
//!
//! `publish_approved` answered `501` for `Surface::FeedbackText`, saying *"crates/plugins/feedback
//! is a stub with no route"*. It has routes, mounted in `crates/api/src/lib.rs`, and they are what
//! files these submissions. Feedback belongs with `Handle` and `TagName`: there is nothing to
//! publish, because the review was never written — approval unblocks the RETRY, which is exactly
//! the mechanism `prior_decision` implements.
//!
//! # What this file drives
//!
//! With no screen configured, every non-empty comment is `Unavailable { Unconfigured }` and so is
//! held — which is the honest fail-closed posture and makes the hold reachable without a model.
//! The empty-comment control proves the refusal is about the TEXT and not about the route.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_api::MigrationSet;
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::{PgPool, Row as _};
use time::OffsetDateTime;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             test the feedback moderation path has, and it had none while a held comment could \
             never be released"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for MigrationSet { schema, migrations } in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &MigrationSet { schema, migrations })
            .await
            .expect("a plugin's own schema");
    }
    Some(pool)
}

fn unique(label: &str) -> String {
    format!("{label}-{}", Ulid::new().to_string().to_lowercase())
}

/// No screen configured, so every non-empty comment is held. That IS the shipped posture for a
/// deployment with no model wired: text nobody can screen is not published.
fn state(pool: &PgPool) -> AppState {
    let mut state = AppState::new(Hub::new()).with_pool(pool.clone());
    state.require_auth = false;
    state
}

async fn account(pool: &PgPool, email: &str, handle: Option<&str>) -> (String, String) {
    let mut conn = pool.acquire().await.expect("connection");
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(&id)
        .bind(email)
        .bind(handle)
        .execute(&mut *conn)
        .await
        .expect("account insert");
    let token = ever_now_auth::create_session(&mut conn, &id, OffsetDateTime::now_utc())
        .await
        .expect("session");
    (id, token.raw)
}

async fn ended_block(pool: &PgPool, seller: &str, buyer: &str) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_auction.listing (seller, block_nanos, floor_minor, currency)
         VALUES ($1, 3600000000000, 5000, 'USD') ON CONFLICT (seller) DO NOTHING",
    )
    .bind(seller)
    .execute(&mut *conn)
    .await
    .expect("listing");
    let id = Ulid::new().to_string();
    sqlx::query(
        "INSERT INTO p_auction.slot
             (id, seller, buyer, amount_minor, currency, start_at, end_at, status,
              release_state, settled_at)
         VALUES ($1, $2, $3, 9000, 'USD', now() - interval '2 hours',
                 now() - interval '1 hour', 'done', 'none', now() - interval '1 hour')",
    )
    .bind(&id)
    .bind(seller)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("slot");
    id
}

async fn send(state: &AppState, request: Request<Body>) -> (StatusCode, Value) {
    let response = router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("a response body");
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

async fn review(state: &AppState, slot: &str, token: &str, comment: &str) -> (StatusCode, Value) {
    let body = serde_json::json!({ "rating": 5, "comment": comment }).to_string();
    let request = Request::builder()
        .method("POST")
        .uri(format!("/v1/slots/{slot}/feedback"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body))
        .expect("a well-formed request");
    send(state, request).await
}

/// The queue rows this submission left behind, read straight from the plugin's own table.
///
/// Read directly rather than through the staff desk because the staff routes need a scoped
/// operator key, and the claim under test is about whether the row EXISTS — a fact about the
/// database, which is precisely what was being rolled away.
async fn held_rows(pool: &PgPool, subject_prefix: &str) -> Vec<(String, String)> {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "SELECT id, state FROM p_moderation.submission
         WHERE surface = 'feedback.text' AND subject_id LIKE $1 || '%'
         ORDER BY created_at",
    )
    .bind(subject_prefix)
    .fetch_all(&mut *conn)
    .await
    .expect("read the moderation queue")
    .iter()
    .map(|row| {
        (
            row.try_get::<String, _>("id").expect("id"),
            row.try_get::<String, _>("state").expect("state"),
        )
    })
    .collect()
}

/// 🔴 **A held comment leaves a row a human can rule on, and approving it lets the retry through.**
///
/// The whole lifecycle in one test, because the halves are worthless apart: a queue row nobody can
/// approve is as dead as no row, and an approval path with nothing to approve is worse.
#[tokio::test]
async fn a_held_review_comment_reaches_the_queue_and_an_approval_lets_the_retry_publish() {
    let Some(pool) = pool().await else { return };
    let app = state(&pool);

    let seller = unique("held");
    let (_seller_id, token) =
        account(&pool, &format!("{seller}@example.test"), Some(&seller)).await;
    let (buyer_id, _buyer_token) = account(&pool, &unique("buyer@example.test"), None).await;
    let slot = ended_block(&pool, &seller, &buyer_id).await;

    // The control FIRST, and it is load-bearing twice over: it proves the route works at all, and
    // it proves the refusal below is about the TEXT rather than about the endpoint. An empty
    // comment skips the screen entirely — a rating with no words is a complete review under D5.
    let empty_slot = ended_block(&pool, &seller, &buyer_id).await;
    let (status, body) = review(&app, &empty_slot, &token, "").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "a wordless review is accepted, so the 409 below is about the comment: {body}"
    );

    // ── the hold ─────────────────────────────────────────────────────────────────────────────
    let (status, body) = review(&app, &slot, &token, "They were excellent, genuinely.").await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "with no screen configured, text nobody can screen is not published: {body}"
    );

    // 🔴 THE DEFECT. `moderation::record` writes inside the caller's transaction, and the handler
    // dropped that transaction to refuse the review — so the queue row was rolled back with it.
    // Nothing reached a human, and the retry found no prior decision to replay, so the same
    // comment was held again for ever.
    let rows = held_rows(&pool, &slot).await;
    assert_eq!(
        rows.len(),
        1,
        "the hold must leave exactly one row for a human to rule on — it left none, so a false \
         positive was permanent and invisible"
    );
    let (submission_id, state_now) = rows.first().expect("one row").clone();
    assert_eq!(
        state_now, "held",
        "and it must be held rather than already settled"
    );

    // ── and the same review is STILL refused until somebody rules on it ──────────────────────
    //
    // The retry re-screens rather than replaying: `prior_decision` matches only `approved` and
    // `rejected`, because a HELD row is not a decision — nobody has decided anything yet. So a
    // fresh submission is filed and the previous one is superseded, which is what keeps the desk's
    // partial unique index (`submission_one_open`) satisfied.
    let (status, body) = review(&app, &slot, &token, "They were excellent, genuinely.").await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "a retry before anybody has ruled is held again, not published: {body}"
    );
    let after_retry = held_rows(&pool, &slot).await;
    let open: Vec<&(String, String)> = after_retry
        .iter()
        .filter(|(_, state)| state == "held")
        .collect();
    assert_eq!(
        open.len(),
        1,
        "exactly ONE open row, however many times the reviewer tries — a desk that grew a copy \
         per retry would bury the queue under one determined person: {after_retry:?}"
    );
    assert!(
        after_retry
            .iter()
            .any(|(id, state)| id == &submission_id && state == "superseded"),
        "and the first attempt is superseded rather than abandoned, so the record of it survives \
         (nothing in this table is ever deleted): {after_retry:?}"
    );

    // ── a human approves it, and the next attempt goes through ───────────────────────────────
    //
    // Ruled directly on the table for the same reason the rows are read directly: the staff route
    // needs a scoped operator key, and what is under test is whether an APPROVED row changes what
    // the reviewer's next attempt does. The row ruled on is the OPEN one, which is the only row
    // the desk offers.
    let open_id = open.first().expect("one open row").0.clone();
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "UPDATE p_moderation.submission SET state = 'approved', settled_at = now() WHERE id = $1",
    )
    .bind(&open_id)
    .execute(&mut *conn)
    .await
    .expect("approve the held submission");

    let (status, body) = review(&app, &slot, &token, "They were excellent, genuinely.").await;
    assert_eq!(
        status,
        StatusCode::OK,
        "an approved prior decision is replayed as a pass, which is the whole point of keeping \
         the row: {body}"
    );
    assert_eq!(
        body["yours"]["comment"], "They were excellent, genuinely.",
        "and the words the human approved are the words that were written: {body}"
    );
}
