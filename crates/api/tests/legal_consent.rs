// SPDX-License-Identifier: Apache-2.0
//! The consent receipt: which terms a buyer accepted, and when — recorded once and never rewritten.
//!
//! # What a receipt is for
//!
//! The legal texts are versioned because *a dispute is judged against the terms that were live at
//! the time*. That sentence is only true if two things hold, and neither is obvious from reading
//! `mark_activated`:
//!
//!  1. **The stamp is the version the CHECKOUT carried**, not the version live when the stamp is
//!     written. The checkout row holds `tos_version` from the moment the intent was prepared, and
//!     the activation writes that value through — so a buyer who read version A and paid while the
//!     site moved to version B has a receipt for A.
//!  2. **The first stamp stands.** `mark_activated` is a `COALESCE`, and it is reached again on
//!     every later purchase. Without that, a regular buyer's receipt would silently advance to
//!     whatever terms were current at their most recent purchase — the one value a dispute must
//!     never be judged against, because they never read it.
//!
//! # Why every assertion has a control beside it
//!
//! Both properties above are satisfied by a function that ignores its argument entirely: a
//! `mark_activated` that wrote nothing would keep the first stamp standing, and a test that only
//! checked "the value did not change" would call that a pass. So each test writes a SECOND account
//! in the same shape and asserts it took the new value — the difference between "the first stamp
//! stands" and "nothing is ever written" is exactly what the control measures.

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
use ever_now_checkout::LEGAL_VERSIONS;
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::{PgPool, Row as _};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the consent receipt is \
             what a dispute is judged against and must not be skipped silently"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — these tests require real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

/// A fresh account with no activation and no receipt — the state every buyer starts in.
async fn account(pool: &PgPool) -> String {
    let id = Ulid::new().to_string();
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&id)
        .bind(format!("{id}@legal-consent.test").to_lowercase())
        .execute(pool)
        .await
        .expect("account");
    id
}

/// The receipt as stored: the version, and when it was accepted.
async fn receipt(pool: &PgPool, id: &str) -> (Option<String>, Option<OffsetDateTime>) {
    let row = sqlx::query("SELECT tos_version, tos_accepted_at FROM account WHERE id = $1")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("account row");
    (
        row.try_get("tos_version").expect("tos_version"),
        row.try_get("tos_accepted_at").expect("tos_accepted_at"),
    )
}

#[tokio::test]
async fn the_first_acceptance_stands_and_a_later_purchase_does_not_rewrite_it() {
    let Some(pool) = pool().await else { return };
    let buyer = account(&pool).await;
    let first = OffsetDateTime::now_utc() - Duration::days(30);
    let later = OffsetDateTime::now_utc();

    let mut conn = pool.acquire().await.expect("connection");
    ever_now_auth::mark_activated(&mut conn, &buyer, "2026-09-01", first)
        .await
        .expect("first activation");
    // The same buyer, buying again, after the terms have moved on.
    ever_now_auth::mark_activated(&mut conn, &buyer, "2027-01-01", later)
        .await
        .expect("second purchase");

    let (version, accepted) = receipt(&pool, &buyer).await;
    assert_eq!(
        version.as_deref(),
        Some("2026-09-01"),
        "a later purchase rewrote the terms this buyer actually accepted"
    );
    let accepted = accepted.expect("an accepted_at");
    assert!(
        (accepted - first).abs() < Duration::seconds(1),
        "the receipt's date moved to the later purchase: {accepted} vs {first}"
    );

    // THE CONTROL. A `mark_activated` that wrote nothing at all would pass every assertion above.
    // A different account, its FIRST stamp, with the newer version — it must take it.
    let newcomer = account(&pool).await;
    ever_now_auth::mark_activated(&mut conn, &newcomer, "2027-01-01", later)
        .await
        .expect("newcomer activation");
    let (newcomer_version, _) = receipt(&pool, &newcomer).await;
    assert_eq!(
        newcomer_version.as_deref(),
        Some("2027-01-01"),
        "the function is not writing the version it is given"
    );
}

#[tokio::test]
async fn the_receipt_is_the_version_handed_in_not_whatever_is_live_now() {
    let Some(pool) = pool().await else { return };
    let buyer = account(&pool).await;
    let mut conn = pool.acquire().await.expect("connection");

    // A version that is deliberately NOT the one this build ships, standing in for a checkout
    // prepared before a legal update and paid after it. `mark_activated` must write what the
    // checkout row carried, because that is the text the buyer was shown.
    let historic = "2020-01-01";
    assert_ne!(
        historic, LEGAL_VERSIONS.tos,
        "the fixture must differ from the live version or this test proves nothing"
    );
    ever_now_auth::mark_activated(&mut conn, &buyer, historic, OffsetDateTime::now_utc())
        .await
        .expect("activation");

    let (version, _) = receipt(&pool, &buyer).await;
    assert_eq!(
        version.as_deref(),
        Some(historic),
        "the receipt records the current terms rather than the ones the buyer accepted"
    );

    // THE CONTROL: the live version goes in unchanged too, so the assertion above is about the
    // argument being honoured and not about this one string being special.
    let other = account(&pool).await;
    ever_now_auth::mark_activated(
        &mut conn,
        &other,
        LEGAL_VERSIONS.tos,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("activation");
    let (live, _) = receipt(&pool, &other).await;
    assert_eq!(live.as_deref(), Some(LEGAL_VERSIONS.tos));
}

/// What a buyer is OFFERED and what gets RECORDED are the same versions.
///
/// `GET /v1/checkout/terms` is what the checkout asks before it prepares an intent, and
/// `LEGAL_VERSIONS` is what `prepare` stamps onto the row that later becomes the receipt. If those
/// two ever disagree, a buyer accepts one text and is recorded as having accepted another — and
/// nothing else in the suite would notice, because each half is internally consistent.
#[tokio::test]
async fn the_terms_a_buyer_is_offered_are_the_terms_that_get_recorded() {
    let state = AppState::new(Hub::new());
    let response = router(state)
        .oneshot(
            Request::builder()
                .uri("/v1/checkout/terms")
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    let body: Value = serde_json::from_slice(&bytes).expect("json");

    assert_eq!(
        body.get("tos").and_then(Value::as_str),
        Some(LEGAL_VERSIONS.tos),
        "the terms offered at checkout are not the terms `prepare` stamps: {body}"
    );
    assert_eq!(
        body.get("privacy").and_then(Value::as_str),
        Some(LEGAL_VERSIONS.privacy),
        "{body}"
    );
    assert_eq!(
        body.get("disclosures").and_then(Value::as_str),
        Some(LEGAL_VERSIONS.disclosures),
        "{body}"
    );

    // THE CONTROL: the versions are real, non-empty strings. Three `None == None` comparisons
    // would pass just as well against a route that answered with nulls.
    for key in ["tos", "privacy", "disclosures"] {
        let value = body.get(key).and_then(Value::as_str).unwrap_or_default();
        assert!(!value.is_empty(), "{key} is empty: {body}");
    }
}
