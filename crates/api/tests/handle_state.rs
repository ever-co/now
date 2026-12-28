// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/handles/{handle}` — the public read that lets `now.ever.co/{handle}` tell a name that is
//! TAKEN from a name that is FREE.
//!
//! # Why this route exists at all
//!
//! Claiming a handle writes `account.handle` and nothing else: no profile row, no listing. So a
//! brand-new seller who has claimed their name and saved nothing — which is exactly where the
//! dashboard's own checklist leaves them, "✓ Done: Claim your handle", then "Then share it:
//! now.ever.co/{handle}" — was invisible to both reads the page had. `GET /v1/profiles/{handle}`
//! answered 404 and `GET /v1/sellers/{h}/market` answered no market, and from those two the page
//! concluded that **nobody held the name**: it served a 404 headed "@name is available", publicly
//! inviting the next visitor to take it, and fed a search engine a 404 for the one URL its owner
//! had been told to share.
//!
//! # What each test here is really guarding
//!
//! The route is four lines of handler over an existing store function, and none of the risk is in
//! the query. It is in the three things around it:
//!
//!  - **The two answers must be distinguishable**, or the page's new branch is decoration. Every
//!    test below carries the opposite case as its control, in the same test, because "held" is
//!    only meaningful beside a name that reads "available".
//!  - **The name must be folded the way the claim folds it.** `claim` lowercases into `wanted`
//!    before screening and `account.handle` only ever holds the folded form, so an unfolded read
//!    would report Maya's own name available to anybody who typed `/Maya`.
//!  - **The static sibling must still win.** `/v1/handles/claim` (POST) and `/v1/handles/{handle}`
//!    (GET) share a path prefix. If the parameter route ever shadowed the static one, claiming a
//!    handle would break — and it would break silently, as a 405 or a 200 nobody reads.
//!
//! # Why the fixtures are SQL
//!
//! The claim path — moderation screening, the confusable wall, the namespace rules — is covered by
//! `crates/auth` and by `moderation_gate.rs`. The question here is what the HTTP surface REPORTS
//! for a given database state, so the state is written directly.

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
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt as _;
use ulid::Ulid;

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — the handle read decides \
             whether a seller's own page 404s, and must not be skipped silently"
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

/// A name nothing else in the suite can be holding.
fn unique(label: &str) -> String {
    format!("{label}-{}", Ulid::new().to_string().to_lowercase())
}

/// An account holding `handle`, and nothing else — no profile, no listing.
///
/// That emptiness is the fixture, not an omission: a seller with a card or a market was never in
/// the state this route exists for.
async fn hold(pool: &PgPool, handle: &str) {
    sqlx::query("INSERT INTO account (id, email, handle) VALUES ($1, $2, $3)")
        .bind(Ulid::new().to_string())
        .bind(format!("{handle}@handle-state.test"))
        .bind(handle)
        .execute(pool)
        .await
        .expect("account");
}

/// `GET /v1/handles/{name}`, decoded, with its status.
async fn read(pool: &PgPool, name: &str) -> (StatusCode, Value) {
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    let response = router(state)
        .oneshot(
            Request::builder()
                .uri(format!("/v1/handles/{name}"))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("body");
    let value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, value)
}

fn state_of(body: &Value) -> &str {
    body.get("state")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("the answer carries no `state`: {body}"))
}

/// A held name and a free one, in one test, because either alone proves nothing.
#[tokio::test]
async fn a_claimed_name_reads_held_and_an_unclaimed_one_reads_available() {
    let Some(pool) = pool().await else { return };
    let taken = unique("hs-taken");
    let free = unique("hs-free");
    hold(&pool, &taken).await;

    let (status, body) = read(&pool, &taken).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state_of(&body),
        "held",
        "a name an account holds is not free"
    );
    assert_eq!(
        body.get("handle").and_then(Value::as_str),
        Some(taken.as_str()),
        "the answer names the handle it is about, so a caller cannot mis-attribute it"
    );

    // THE CONTROL, and it is the whole reason this is one test rather than two: without it, a
    // handler that answered "held" unconditionally would pass the assertion above.
    let (status, body) = read(&pool, &free).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state_of(&body),
        "available",
        "a name nobody has claimed must still read as available — that page is a sales surface"
    );
}

/// `/Maya` is Maya's page, not an invitation to take her name.
#[tokio::test]
async fn the_name_is_folded_the_way_the_claim_folds_it() {
    let Some(pool) = pool().await else { return };
    let taken = unique("hs-case");
    hold(&pool, &taken).await;

    let shouted = taken.to_uppercase();
    let (status, body) = read(&pool, &shouted).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        state_of(&body),
        "held",
        "an unfolded read reports a seller's own name available to anybody who capitalises it"
    );
    assert_eq!(
        body.get("handle").and_then(Value::as_str),
        Some(taken.as_str()),
        "the answer echoes the FOLDED name, which is the one that exists"
    );

    // The control: folding must not make every name look taken.
    let (_, body) = read(&pool, &unique("HS-CASE-FREE").to_uppercase()).await;
    assert_eq!(state_of(&body), "available");
}

/// The static claim route still wins over the parameter route that now sits beside it.
///
/// `/v1/handles/claim` is a POST and `/v1/handles/{handle}` is a GET, so nothing should collide —
/// but "should" is how a router change breaks the only way an account can become a seller, and it
/// would break as a 200 or a 405 rather than as anything loud.
#[tokio::test]
async fn the_claim_route_is_not_shadowed_by_the_read_beside_it() {
    let Some(pool) = pool().await else { return };
    let state = AppState::new(Hub::new()).with_pool(pool.clone());
    let response = router(state)
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/handles/claim")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"handle":"somebody"}"#))
                .expect("request"),
        )
        .await
        .expect("response");
    // 401, because no session was presented — which is the claim handler answering. A 404 or a
    // 405 here would mean the parameter route had swallowed the static one.
    assert_eq!(
        response.status(),
        StatusCode::UNAUTHORIZED,
        "POST /v1/handles/claim must still reach the claim handler, not the read beside it"
    );

    // The static path wins so completely that a GET of it is `405 Method Not Allowed` rather than
    // the parameter route's read — measured, not assumed, and recorded here because it is the one
    // name this endpoint cannot answer for.
    //
    // It has no user-visible consequence and that is worth stating rather than trusting: `claim`
    // is a RESERVED name in both the Rust table and `apps/web/src/reserved.ts`, so
    // `/claim` is a page and `[handle].tsx` never asks about it — the reserved gate is decided
    // from the string alone, before any upstream call. And if that ever changed,
    // `~/server/handles` treats a non-OK answer as "available", which is precisely the state the
    // page was in before this read existed. A 405 here degrades to yesterday, never to a wrong
    // claim about somebody's name.
    let (status, _) = read(&pool, "claim").await;
    assert_eq!(
        status,
        StatusCode::METHOD_NOT_ALLOWED,
        "the static claim route must keep the path — a 200 here would mean the parameter route \
         had taken it, and POST /v1/handles/claim would be next"
    );

    // The control for that: any OTHER name on the same shape does answer the read, so the 405
    // above is about the static sibling rather than about the route being unreachable.
    let (status, body) = read(&pool, &unique("hs-notclaim")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(state_of(&body), "available");
}

/// A retired name is the THIRD answer, and it discloses nothing about why.
///
/// The control is inside the fixture rather than beside it: the retirement is written WITH a reason
/// and a prior owner, so the absence of both from the response is a projection decision rather than
/// an empty column. A test that retired a name with nulls would pass on a handler that serialised
/// the whole row.
#[tokio::test]
async fn a_retired_name_reads_retired_and_says_nothing_about_why() {
    let Some(pool) = pool().await else { return };
    let gone = unique("hs-retired");
    let free = unique("hs-free");

    sqlx::query(
        "INSERT INTO handle_retirement (handle, reason, prior_account) VALUES ($1, $2, $3)",
    )
    .bind(&gone)
    .bind("suspended for fraud")
    .bind("01JPRIORACCOUNTULIDXXXXXXX")
    .execute(&pool)
    .await
    .expect("retirement");

    let (status, body) = read(&pool, &gone).await;
    assert_eq!(status, StatusCode::OK, "the state read is a 200: {body}");
    assert_eq!(
        state_of(&body),
        "retired",
        "a retired name reads retired: {body}"
    );
    assert!(
        body.get("retired_at")
            .and_then(Value::as_str)
            .is_some_and(|stamp| stamp.contains('T')),
        "the date is public, and is what makes gone legible rather than a typo: {body}"
    );

    let serialised = body.to_string();
    assert!(
        !serialised.contains("suspended for fraud"),
        "the reason is private (spec 007 data model) and reached the wire: {body}"
    );
    assert!(
        !serialised.contains("01JPRIORACCOUNTULIDXXXXXXX"),
        "the prior owner is private and reached the wire: {body}"
    );

    // THE CONTROL: a name nobody has retired still reads available, so "retired" is a fact about
    // this handle and not about the route having learnt one new word.
    let (_, free_body) = read(&pool, &free).await;
    assert_eq!(state_of(&free_body), "available", "{free_body}");
}

/// Retirement outranks a claim, and the database is the one enforcing it.
///
/// `claim_handle` refuses first and `POST /v1/handles/claim` answers 410 before that — both are
/// application code, and D88 is explicit that no compatibility path or direct SQL grant may
/// reassign a retired handle. So this test bypasses every line of Rust and writes the UPDATE by
/// hand. If it ever passes, the guarantee has quietly become a convention again.
#[tokio::test]
async fn the_database_refuses_to_put_a_retired_handle_on_an_account() {
    let Some(pool) = pool().await else { return };
    let gone = unique("hs-trigger");
    let free = unique("hs-trigger-ok");
    let account = Ulid::new().to_string();

    sqlx::query("INSERT INTO handle_retirement (handle) VALUES ($1)")
        .bind(&gone)
        .execute(&pool)
        .await
        .expect("retirement");
    sqlx::query("INSERT INTO account (id, email) VALUES ($1, $2)")
        .bind(&account)
        .bind(format!("{free}@handle-state.test"))
        .execute(&pool)
        .await
        .expect("account");

    let refused = sqlx::query("UPDATE account SET handle = $2 WHERE id = $1")
        .bind(&account)
        .bind(&gone)
        .execute(&pool)
        .await;
    assert!(
        refused.is_err(),
        "raw SQL put a retired handle on an account — D88's guarantee is application-only"
    );

    // THE CONTROL: the same statement, the same account, a name nobody retired. Without it a
    // trigger that refused EVERY handle write would look exactly like a passing test.
    sqlx::query("UPDATE account SET handle = $2 WHERE id = $1")
        .bind(&account)
        .bind(&free)
        .execute(&pool)
        .await
        .expect("an unretired handle must still be claimable");
}

/// A retirement cannot be edited into never having happened.
#[tokio::test]
async fn a_retirement_is_immutable() {
    let Some(pool) = pool().await else { return };
    let gone = unique("hs-immutable");
    sqlx::query("INSERT INTO handle_retirement (handle) VALUES ($1)")
        .bind(&gone)
        .execute(&pool)
        .await
        .expect("retirement");

    let updated = sqlx::query("UPDATE handle_retirement SET generation = 9 WHERE handle = $1")
        .bind(&gone)
        .execute(&pool)
        .await;
    assert!(updated.is_err(), "a retirement was edited");

    let deleted = sqlx::query("DELETE FROM handle_retirement WHERE handle = $1")
        .bind(&gone)
        .execute(&pool)
        .await;
    assert!(deleted.is_err(), "a retirement was deleted");

    // THE CONTROL: it is still there and still readable, so the two refusals above are about
    // UPDATE and DELETE rather than about the row having never existed.
    let (_, body) = read(&pool, &gone).await;
    assert_eq!(state_of(&body), "retired", "{body}");
}
