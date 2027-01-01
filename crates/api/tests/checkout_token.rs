// SPDX-License-Identifier: Apache-2.0
//! `public_token` is the only thing standing between one buyer's checkout and everyone else, and
//! nothing tested the WIRING of it.
//!
//! The primitive had coverage (`sessions::constant_time_eq`) and every call site in the slice
//! happened to pass the right token, so deleting BOTH comparisons — in `checkout::read` and in
//! `sessions::start_hosted` — left the whole suite green: the unit tests, the launch-posture
//! router tests, and twelve end-to-end specs against real Stripe. That is the mechanism-versus-
//! outcome gap exactly: the thing was proved to work and never proved to be USED.
//!
//! What the absence buys an attacker holding a checkout ULID is not academic:
//!
//! - `GET /v1/checkout/intents/{id}` returns another buyer's state and what they bought;
//! - `POST /v1/checkout/sessions` **voids their live `PaymentIntent`** and re-points the row at a
//!   hosted session — a stranger cancelling a paying buyer's authorisation.
//!
//! So each test here asserts the refusal AND its control, because "404" alone is also what a
//! broken route answers.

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
use ever_now_checkout::store::{self, Kind, Lane, NewCheckout};
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS};
use ever_now_core::{Currency, Money};
use ever_now_db::{apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_realtime::Hub;
use serde_json::json;
use sqlx::PgPool;
use tower::ServiceExt as _;

/// One checkout, as this test needs to address it: the id and the token that opens it.
struct Opened {
    id: String,
    right: String,
}

impl Opened {
    /// A token of the SAME LENGTH that is not this row's — so a comparison cannot pass by
    /// length alone, and the refusal is about the value.
    fn wrong(&self) -> String {
        let mut wrong = self.right.clone();
        wrong.pop();
        wrong.push(if self.right.ends_with('f') { '0' } else { 'f' });
        assert_eq!(wrong.len(), self.right.len());
        assert_ne!(wrong, self.right);
        wrong
    }
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        assert!(
            std::env::var("EVER_NOW_ALLOW_NO_DB").is_ok(),
            "DATABASE_URL is not set, and EVER_NOW_ALLOW_NO_DB is not either — this file is the only \
             proof that the checkout's read token is CHECKED, and a silent skip is how that \
             guarantee was missing in the first place"
        );
        eprintln!("SKIPPED: DATABASE_URL is not set — this test requires real Postgres");
        return None;
    };
    let pool = connect(&url, 4).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    Some(pool)
}

fn unique(label: &str) -> String {
    // A clock alone is not unique. Tests in one binary run CONCURRENTLY, so two calls can read
    // the same nanosecond — and then two ids a test believes are distinct are one id, the second
    // insert fails on a key it believed was fresh, and the failure reads as a product defect.
    //
    // 🔴 The counter is a SEPARATE FIELD, not added to the clock. Adding it looked right and is
    // not: a sum is one number two different pairs can reach — a call at tick T with counter 5
    // and a call at tick T+2 with counter 3 render the same string. A concurrency test meets it
    // only by chance (2 in 2000), so it can pass a test written to prove it cannot happen.
    //
    // Rendered side by side the pair is injective, because the counter alone already is: every
    // caller gets its own value from one atomic. The clock is what keeps ids fresh across RUNS;
    // the counter is what keeps them distinct within one.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let seq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}{nanos}-{seq}")
}

fn deps(scope: &MoneyScope) -> CheckoutDeps {
    let rail = Arc::new(FakeRail::new());
    CheckoutDeps {
        backend: Arc::new(FakeBackend::new(rail)),
        scope: scope.clone(),
        web_url: "http://web.test".to_owned(),
    }
}

/// Writes one checkout directly. The subject here is the TOKEN, so the row is written rather than
/// prepared: a preparation would drag a listing, a quote and a rail round trip into a test about
/// a string comparison.
async fn write_checkout(pool: &PgPool, scope: &MoneyScope) -> Opened {
    use sqlx::Acquire as _;
    let id = ulid::Ulid::new().to_string();
    // Unique per row: `public_token` is UNIQUE in the schema, and two tests sharing one
    // constant made the second insert fail on a constraint rather than on the guard.
    let right = format!("{:0>64}", unique("a"));
    let usd = |minor: i64| Money::from_minor(minor, Currency::Usd);
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let inserted = store::insert(
        &mut tx,
        &NewCheckout {
            id: id.clone(),
            public_token: right.clone(),
            kind: Kind::Activation,
            account_id: None,
            buyer_email: format!("{}@buyer.test", unique("tok")),
            seller: None,
            tag: None,
            market: None,
            locale: String::new(),
            handle: None,
            amount: usd(500),
            fee: usd(0),
            fee_basis_minor: None,
            fee_month: None,
            charged: usd(500),
            lane: Lane::Capture,
            platform_entity: scope.platform_entity.to_string(),
            rail: scope.rail.to_string(),
            rail_mode: "test".to_owned(),
            rail_ref: format!("pi_{}", unique("x")),
            rail_payer: None,
            browser_credential: "pi_secret".to_owned(),
            idempotency_key: unique("key"),
            request_fingerprint: unique("print"),
            tos_version: LEGAL_VERSIONS.tos.to_owned(),
            privacy_version: LEGAL_VERSIONS.privacy.to_owned(),
            disclosures_version: LEGAL_VERSIONS.disclosures.to_owned(),
            client_ip: None,
            purchase_quote: None,
            engagement_ref: None,
            return_to: None,
            trial_application_id: None,
        },
    )
    .await
    .expect("insert the checkout");
    assert!(inserted, "the test's own key must be fresh");
    tx.commit().await.expect("commit");
    Opened { id, right }
}

async fn send(state: &AppState, request: Request<Body>) -> StatusCode {
    router(state.clone())
        .oneshot(request)
        .await
        .expect("the router cannot fail")
        .status()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .expect("a well-formed request")
}

fn post(uri: &str, body: &serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("a well-formed request")
}

/// Reading a checkout requires ITS token, and a wrong or absent one is `404` — never `403`,
/// which would confirm the id exists and make the id space probeable.
#[tokio::test]
async fn reading_a_checkout_requires_its_own_token() {
    let Some(pool) = pool().await else {
        return;
    };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let opened = write_checkout(&pool, &scope).await;
    let (id, right, wrong) = (&opened.id, &opened.right, opened.wrong());
    let state = AppState::new(Hub::new())
        .with_pool(pool)
        .with_money_scope(scope.clone())
        .with_checkout(deps(&scope))
        .with_require_auth(false);

    // The control FIRST: without it, "404" would be satisfied by a route that never works.
    assert_eq!(
        send(
            &state,
            get(&format!("/v1/checkout/intents/{id}?token={right}"))
        )
        .await,
        StatusCode::OK,
        "the tab that opened the checkout must be able to read it"
    );
    assert_eq!(
        send(
            &state,
            get(&format!("/v1/checkout/intents/{id}?token={wrong}"))
        )
        .await,
        StatusCode::NOT_FOUND,
        "a wrong token must not read somebody else's purchase"
    );
    assert_eq!(
        send(&state, get(&format!("/v1/checkout/intents/{id}"))).await,
        StatusCode::NOT_FOUND,
        "no token at all must not read somebody else's purchase"
    );
}

/// The hosted fallback VOIDS the element payment, so an unauthenticated caller who could start
/// one could cancel a stranger's live authorisation. A wrong token must never reach that code.
#[tokio::test]
async fn the_hosted_fallback_requires_the_checkouts_token() {
    let Some(pool) = pool().await else {
        return;
    };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let opened = write_checkout(&pool, &scope).await;
    let (id, right, wrong) = (&opened.id, &opened.right, opened.wrong());
    let state = AppState::new(Hub::new())
        .with_pool(pool)
        .with_money_scope(scope.clone())
        .with_checkout(deps(&scope))
        .with_require_auth(false);

    assert_eq!(
        send(
            &state,
            post(
                "/v1/checkout/sessions",
                &json!({ "checkout_id": id, "token": wrong }),
            ),
        )
        .await,
        StatusCode::NOT_FOUND,
        "a wrong token must not be able to void a stranger's payment"
    );

    // The control: the SAME request with the right token gets PAST the token gate. It does not
    // succeed — this rail knows nothing about the payment the row names — and that is the point:
    // the assertion is that the token was accepted, not that the fallback worked.
    let allowed = send(
        &state,
        post(
            "/v1/checkout/sessions",
            &json!({ "checkout_id": id, "token": right }),
        ),
    )
    .await;
    assert_ne!(
        allowed,
        StatusCode::NOT_FOUND,
        "the right token must be accepted; otherwise the refusal above proves nothing"
    );
}

/// **`unique` is unique — including between two tests reading the same nanosecond.**
///
/// A clash fails `reading_a_checkout_requires_its_own_token` with *"the
/// test's own key must be fresh"*, which reads as an idempotency defect and is not one. Tests in a
/// binary run concurrently; two calls read the same clock tick; two ids a test believed were
/// distinct are one id; the second insert conflicts on a key that was never reused by the product.
///
/// A wall clock cannot be asked to fix this — its granularity is the platform's, not ours, and on
/// Windows it is about 100ns. So the value carries a process-wide counter, and the property under
/// test is the one that matters: N calls give N distinct strings, however they interleave.
///
/// # 🔴 Why the counter is a separate field
///
/// ADDING the counter to the clock is a sum, and a sum is one number two different pairs can
/// reach: a call at tick T with counter 5 and a call at tick T+2 with counter 3 render the same
/// string — about 2 in 2000 on this test. A separate field is injective because the counter alone
/// already is. The clock keeps ids fresh across RUNS; the counter keeps them distinct within one.
/// `tools/check-test-id-shape.mjs` refuses the additive shape everywhere.
///
/// Spawned across threads deliberately. A single-threaded loop would pass on a clock alone on any
/// machine whose timer happens to be fine enough — and it would also pass on the additive
/// version, because a single thread's ticks never interleave with another's.
#[test]
fn unique_ids_never_repeat_across_concurrent_callers() {
    const THREADS: usize = 8;
    const EACH: usize = 250;

    let ids: Vec<String> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..THREADS)
            .map(|_| scope.spawn(|| (0..EACH).map(|_| unique("k")).collect::<Vec<_>>()))
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("thread"))
            .collect()
    });

    let distinct: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
    assert_eq!(
        distinct.len(),
        THREADS * EACH,
        "every id must be its own; {} of {} were duplicates, which is the shape that turns a \
         fresh-key assertion into a false product failure",
        THREADS * EACH - distinct.len(),
        THREADS * EACH
    );
}
