// SPDX-License-Identifier: Apache-2.0
//! The reserved tag screen on the CHECKOUT door.
//!
//! # Why this lives here and not in the e2e suite
//!
//! There are two doors onto the tag namespace. `POST /v1/tags/{slug}/claims` is the direct one and
//! `apps/web/e2e/tag-canonical.spec.ts` covers it through real HTTP. `POST /v1/checkout/intents` is
//! the other, and it applies the same rules: the reserved list and `canonical_slug`. If it applied
//! nothing, `/tag/ever-now-staff` would be five dollars away by that door while the other one
//! refused it, and `Marketing` and `marketing` would be two boards by one route and one by the
//! other.
//!
//! It cannot be asserted in the e2e suite: that harness configures no checkout rail, so the route
//! answers `503` and a conditional skip would pass silently. Here the rail is wired with
//! `FakeBackend`, so the route is actually reachable and the refusal is actually observed.
//!
//! The LIST itself — including the property that it refuses none of the product's own starter tags
//! — is held by `crates/plugins/tags/tests/reserved.rs`. This file only asks whether this door
//! applies it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_realtime::Hub;
use tower::ServiceExt as _;

fn unique(label: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}-{}-{seq}", std::process::id())
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP tag_reserved: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 4).await.ok()?;
    apply_migrations(&pool, &core_migration_set()).await.ok()?;
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.ok()?;
    }
    Some(pool)
}

fn deps(scope: &MoneyScope) -> CheckoutDeps {
    CheckoutDeps {
        backend: Arc::new(FakeBackend::new(Arc::new(FakeRail::new()))),
        scope: scope.clone(),
        web_url: "http://web.test".to_owned(),
    }
}

/// Prepares a claim checkout for `tag`, and returns what the route said.
async fn intent_for(state: &AppState, tag: &str) -> (StatusCode, String) {
    let body = serde_json::json!({
        "kind": "claim",
        "tag": tag,
        "market": "human",
        // The handle the rank is bought FOR. Required on this lane, and its absence answers
        // 422 "a claim names the handle it is bought for" — another gate that would have made
        // the assertions below about itself rather than about the tag.
        //
        // Worth noting what the refusal ordering shows: the reserved test passes without this
        // field AND without the legal versions, so the tag screen fires before both. A board
        // that would speak as Ever Now is refused whatever else is wrong with the request.
        "handle": unique("rh"),
        "amount_minor": 500,
        "currency": "USD",
        "email": format!("{}@example.test", unique("res")),
        "idempotency_key": unique("resk"),
        // The CURRENT versions. Placeholders answer 422 "the page displayed terms 0/0" — which
        // is the legal-version gate doing its job, and would have made every assertion below
        // about that gate rather than about the tag.
        "accept": {
            "tos": LEGAL_VERSIONS.tos,
            "privacy": LEGAL_VERSIONS.privacy,
            "disclosures": LEGAL_VERSIONS.disclosures,
        },
    });
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/checkout/intents")
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .expect("a well-formed request"),
        )
        .await
        .expect("the router cannot fail");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a readable body");
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn the_checkout_door_refuses_a_board_that_would_speak_as_ever_now() {
    let Some(pool) = pool().await else { return };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let state = AppState::new(Hub::new())
        .with_pool(pool)
        .with_money_scope(scope.clone())
        .with_checkout(deps(&scope));

    for tag in ["ever-now-staff", "official", "evern0w"] {
        let (status, body) = intent_for(&state, tag).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "the checkout door must refuse `{tag}` as reserved: {body}"
        );
        assert!(
            body.contains("reserved"),
            "the refusal must say why, for `{tag}`: {body}"
        );
    }
}

/// The control, and the line D99 §3 draws.
#[tokio::test]
async fn the_checkout_door_still_sells_an_ordinary_board() {
    let Some(pool) = pool().await else { return };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let state = AppState::new(Hub::new())
        .with_pool(pool)
        .with_money_scope(scope.clone())
        .with_checkout(deps(&scope));

    // `marketing` is reserved as a HANDLE and must remain buyable as a tag. Without this the
    // assertions above could be a door that refuses every claim.
    let (status, body) = intent_for(&state, "marketing").await;
    assert_ne!(
        status,
        StatusCode::UNPROCESSABLE_ENTITY,
        "an ordinary tag must still reach the checkout: {body}"
    );
    assert!(
        !body.contains("reserved"),
        "an ordinary tag must not be told it is reserved: {body}"
    );
}

/// The smaller gap of the same shape: this door stored whatever the caller typed.
#[tokio::test]
async fn the_checkout_door_canonicalises_the_tag_it_stores() {
    let Some(pool) = pool().await else { return };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let state = AppState::new(Hub::new())
        .with_pool(pool.clone())
        .with_money_scope(scope.clone())
        .with_checkout(deps(&scope));

    let (status, body) = intent_for(&state, "Marketing").await;
    assert!(
        status.is_success(),
        "a mixed-case tag is a valid purchase, not a refusal: {body}"
    );
    // `Marketing` and `marketing` were two boards by this route and one by the other, because this
    // lane stored the raw string. The stored row must carry the canonical form.
    let stored: Option<String> =
        sqlx::query_scalar("SELECT tag FROM checkout_intent ORDER BY created_at DESC LIMIT 1")
            .fetch_optional(&pool)
            .await
            .expect("the stored checkout");
    assert_eq!(
        stored.as_deref(),
        Some("marketing"),
        "the checkout must store the canonical slug, or this door mints its own board"
    );
}
