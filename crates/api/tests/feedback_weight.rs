// SPDX-License-Identifier: Apache-2.0
//! **FR-041 / D5+D57: a linked-account sale earns no review weight — through the HTTP path.**
//!
//! # Why this file exists at all
//!
//! The withholding machinery is `p_feedback.block`'s `counts` and `no_weight_reason`, with a
//! `CHECK` refusing a silent exclusion; both public reads filter `AND b.counts`; `announce()`
//! publishes nothing for a weightless pair, so no live counter moves. Calling the plugin directly
//! with `counts: false` tests all of it and says nothing about whether anything passes `false`: a
//! composition root that hardcoded `counts: true` on every submission would leave a suite green on
//! every rule in the exclusion while saying nothing whatever about whether a real linked sale is
//! excluded — the one question the requirement asks.
//!
//! # What it drives
//!
//! Two pairs of identical shape, a request apart: one where the rail reports that buyer and seller
//! share a payment instrument, one where it does not. Everything is asserted through the router —
//! the review is posted with a session, the verdict is read back from the pair view, and the
//! PUBLIC aggregate is read with no credential at all, because that number is the one a stranger
//! uses to decide whether to buy.
//!
//! The honest pair is the control on every assertion. Without it a build that had simply stopped
//! counting anybody would satisfy half this file.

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
use sqlx::PgPool;
use time::OffsetDateTime;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this is the only test \
             the feedback HTTP path has, and it had none while the exclusion was a no-op"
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

/// A deployment whose rail CAN answer FR-040's question, plus the handle to declare links on.
struct World {
    state: AppState,
    fake: std::sync::Arc<ever_now_checkout::backend::FakeBackend>,
    entity: ever_now_core::PlatformEntity,
}

fn world(pool: &PgPool) -> World {
    let rail = std::sync::Arc::new(ever_now_plugin_payments_fake::FakeRail::new());
    let fake = std::sync::Arc::new(ever_now_checkout::backend::FakeBackend::new(rail));
    let scope = ever_now_plugin_host::MoneyScope::from_parts(None, None).expect("scope");
    let entity = scope.platform_entity.clone();
    let mut state = AppState::new(Hub::new()).with_pool(pool.clone());
    state.require_auth = false;
    let state = state.with_checkout(ever_now_checkout::CheckoutDeps {
        backend: std::sync::Arc::clone(&fake)
            as std::sync::Arc<dyn ever_now_checkout::backend::CheckoutBackend>,
        scope,
        web_url: "http://web.test".to_owned(),
    });
    World {
        state,
        fake,
        entity,
    }
}

/// An account that can sign in. `handle` is `None` for a buyer, who bids as their account id.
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

/// A block that has ENDED — the feedback window opens at the end, so an unfinished slot has
/// nothing to review and the route would refuse it for the wrong reason.
async fn ended_block(pool: &PgPool, seller: &str, buyer: &str) -> String {
    let mut conn = pool.acquire().await.expect("connection");
    // A slot's seller is a foreign key into the listing. Not incidental fixture noise: a block
    // exists because somebody listed time, and a test that could create one without a listing
    // would be exercising a state the product cannot reach.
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

/// A published profile card, so the seller's public feedback route serves a page.
async fn profile_card(pool: &PgPool, handle: &str) {
    let mut conn = pool.acquire().await.expect("connection");
    sqlx::query(
        "INSERT INTO p_profiles.profile (handle, display_name, bio, kind)
         VALUES ($1, $1, 'Sells time.', 'human')
         ON CONFLICT (handle) DO NOTHING",
    )
    .bind(handle)
    .execute(&mut *conn)
    .await
    .expect("profile card");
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

async fn review(state: &AppState, slot: &str, token: &str, rating: u8) -> (StatusCode, Value) {
    let request = Request::builder()
        .method("POST")
        .uri(format!("/v1/slots/{slot}/feedback"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(format!(
            "{{\"rating\":{rating},\"comment\":\"\"}}"
        )))
        .expect("a well-formed request");
    send(state, request).await
}

async fn pair(state: &AppState, slot: &str, token: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(format!("/v1/slots/{slot}/feedback"))
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .expect("a well-formed request");
    send(state, request).await
}

/// The public aggregate. No credential, deliberately — this is the number a stranger reads.
async fn public(state: &AppState, handle: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(format!("/v1/profiles/{handle}/feedback"))
        .body(Body::empty())
        .expect("a well-formed request");
    send(state, request).await
}

/// 🔴 **A review of a sale bought from the seller's own account carries no public weight.**
///
/// Both pairs are the same shape and differ in exactly one fact: whether the rail reports that the
/// two accounts share a payment instrument. The linked pair's review is ACCEPTED — FR-041 withholds
/// credit, never the sale and never the right to speak — and then counts for nothing.
///
/// The assertions run outward: the block's verdict, the reason the seller is owed for it, and last
/// the credential-free aggregate, which is the only one of the three a buyer deciding whether to
/// trust this seller will ever see.
#[tokio::test]
async fn a_review_of_a_sale_to_the_sellers_own_account_carries_no_public_weight() {
    let Some(pool) = pool().await else { return };
    let world = world(&pool);

    let dealer = unique("dealer");
    let honest = unique("honest");
    profile_card(&pool, &dealer).await;
    profile_card(&pool, &honest).await;
    let (_dealer_id, dealer_token) =
        account(&pool, &format!("{dealer}@example.test"), Some(&dealer)).await;
    let (_honest_id, honest_token) =
        account(&pool, &format!("{honest}@example.test"), Some(&honest)).await;
    let (alias_id, alias_token) = account(&pool, &unique("alias@example.test"), None).await;
    let (client_id, client_token) = account(&pool, &unique("client@example.test"), None).await;

    let self_dealt = ended_block(&pool, &dealer, &alias_id).await;
    let arms_length = ended_block(&pool, &honest, &client_id).await;

    // The rail says so, and only about the one pair. Declared rather than derived, so a fake that
    // guessed from, say, a shared name prefix could not make this pass against a different rule.
    world
        .fake
        .link(&world.entity, &dealer, &[alias_id.as_str()]);

    // ── both sides review, on both blocks ────────────────────────────────────────────────────
    //
    // BOTH, because of the double blind: a pair reveals when two reviews exist or when the window
    // closes, and the public aggregate reads only revealed reviews. One side alone would leave
    // every count at zero and this file would assert nothing.
    //
    // And it is the BUYER's review that decides a seller's public number — `subject` is the other
    // party. The seller's own review is submitted too because it is what completes the pair, and
    // because FR-041 withholds CREDIT and never the right to speak: both are accepted.
    for (block, seller_token, buyer_token) in [
        (&self_dealt, &dealer_token, &alias_token),
        (&arms_length, &honest_token, &client_token),
    ] {
        let (status, body) = review(&world.state, block, seller_token, 5).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "FR-041 withholds CREDIT, not the review: {body}"
        );
        let (status, body) = review(&world.state, block, buyer_token, 5).await;
        assert_eq!(status, StatusCode::OK, "the buyer's side too: {body}");
    }

    // ── the verdict, and the sentence the parties are owed for it (D57.2) ────────────────────
    let (status, mine) = pair(&world.state, &self_dealt, &dealer_token).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert_eq!(
        mine["counts"], false,
        "the block must record that it carries no weight — this is the field the two public \
         queries filter on, and it was hardcoded true for every sale ever made: {mine}"
    );
    let reason = mine["no_weight_reason"]
        .as_str()
        .unwrap_or_else(|| panic!("a weightless block must say why: {mine}"));
    assert!(
        reason.contains("the seller's own"),
        "the reason must name what happened rather than merely existing: {reason:?}"
    );
    assert!(
        reason.contains("money") && reason.contains("unchanged"),
        "and it must say what was NOT affected — a reader's first assumption on seeing a review \
         discounted is that the sale was too: {reason:?}"
    );

    // The control, and the reason this file can claim anything: the arm's-length pair is
    // untouched, so the assertions above are about the LINK and not about a build that stopped
    // counting everybody.
    let (status, theirs) = pair(&world.state, &arms_length, &honest_token).await;
    assert_eq!(status, StatusCode::OK, "{theirs}");
    assert_eq!(
        theirs["counts"], true,
        "an unlinked sale still counts: {theirs}"
    );
    assert_eq!(
        theirs["no_weight_reason"],
        Value::Null,
        "and it is accused of nothing: {theirs}"
    );

    // ── and the PUBLIC number, which is the whole point ──────────────────────────────────────
    //
    // Read with no credential, because that is how a buyer reads it. The filter lives in the two
    // store queries; this proves the verdict above actually reaches them.
    let (status, seen) = public(&world.state, &dealer).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(
        seen["count"], 0,
        "a review of a sale to the seller's own account must not appear in the public aggregate — \
         a self-dealer could otherwise rate themselves five stars as often as they liked: {seen}"
    );
    assert_eq!(seen["rating_sum"], 0, "{seen}");

    let (status, honest_seen) = public(&world.state, &honest).await;
    assert_eq!(status, StatusCode::OK, "{honest_seen}");
    assert_eq!(
        honest_seen["count"], 1,
        "the control: an ordinary review is published, so the zero above is the rule and not a \
         broken read: {honest_seen}"
    );
    assert_eq!(honest_seen["rating_sum"], 5, "{honest_seen}");
}

/// **A deployment whose rail cannot answer leaves the pair COUNTING, and that is deliberate.**
///
/// This is the one place the feedback rule fails the opposite way to the board's, and the reason is
/// that the two are written at different times. A board recomputes on every read, so refusing to
/// answer costs one page. `p_feedback.block` is written once by the first submission and `counts`
/// appears in no `UPDATE` anywhere — so a verdict of "no weight" reached during a rail outage would
/// be permanent, for honest pairs, with no path back.
///
/// An unconfigured deployment is therefore not silently stripping weight from everybody. It is
/// loud elsewhere instead: the rail warns at boot, naming the variable that is missing.
#[tokio::test]
async fn a_deployment_that_cannot_ask_about_linkage_still_counts_the_review() {
    let Some(pool) = pool().await else { return };
    // No checkout at all — the state every other public test in this crate builds.
    let mut state = AppState::new(Hub::new()).with_pool(pool.clone());
    state.require_auth = false;

    let seller = unique("blind");
    profile_card(&pool, &seller).await;
    let (_seller_id, token) =
        account(&pool, &format!("{seller}@example.test"), Some(&seller)).await;
    let (buyer_id, buyer_token) = account(&pool, &unique("buyer@example.test"), None).await;
    let slot = ended_block(&pool, &seller, &buyer_id).await;

    let (status, body) = review(&state, &slot, &token, 4).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The second side, which is what reveals the pair — an unrevealed review is in no public
    // aggregate, so without this the count below would be zero whatever the verdict.
    let (status, body) = review(&state, &slot, &buyer_token, 4).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, mine) = pair(&state, &slot, &token).await;
    assert_eq!(status, StatusCode::OK, "{mine}");
    assert_eq!(
        mine["counts"], true,
        "a rail that cannot be asked is not a rail that answered 'linked': {mine}"
    );
    assert_eq!(mine["no_weight_reason"], Value::Null, "{mine}");

    let (status, seen) = public(&state, &seller).await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    assert_eq!(
        seen["count"], 1,
        "and the review reaches the public aggregate, so this test is about the verdict rather \
         than about a route that answered nothing: {seen}"
    );
}

/// A block whose capture was declined — its gate `void` — was never a
/// purchase, so neither party may review it: `409` with the reason, and nothing written. The
/// control: the same block, paid for, is reviewed.
#[tokio::test]
async fn a_block_nobody_paid_for_cannot_be_reviewed() {
    let Some(pool) = pool().await else { return };
    let mut state = AppState::new(Hub::new()).with_pool(pool.clone());
    state.require_auth = false;
    let seller = unique("unpaid");
    let (_seller_id, token) =
        account(&pool, &format!("{seller}@example.test"), Some(&seller)).await;
    let (buyer_id, _) = account(&pool, &unique("buyer@example.test"), None).await;
    let slot = ended_block(&pool, &seller, &buyer_id).await;
    sqlx::query(
        "UPDATE p_auction.slot SET release_state = 'void', settled_at = NULL WHERE id = $1",
    )
    .bind(&slot)
    .execute(&pool)
    .await
    .expect("void the block");

    let (status, body) = review(&state, &slot, &token, 4).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["detail"],
        "this block was never paid for: the payment's capture was declined, so there is nothing \
         to review",
        "{body}"
    );
    let written: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_feedback.review WHERE block_id = $1")
            .bind(&slot)
            .fetch_one(&pool)
            .await
            .expect("reviews");
    assert_eq!(written, 0, "nothing written");

    let paid = ended_block(&pool, &seller, &buyer_id).await;
    let (status, body) = review(&state, &paid, &token, 4).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the control: a paid block is reviewed: {body}"
    );
}
