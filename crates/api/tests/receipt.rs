// SPDX-License-Identifier: Apache-2.0
//! `GET /v1/checkout/intents/{id}/receipt` — the record a buyer keeps.
//!
//! # Why this route had to exist
//!
//! Two live surfaces promise a receipt and nothing served one. The checkout sheet tells the buyer,
//! on the page where they type their address, *"Your receipt and your sign-in link go here"*
//! (`apps/web/src/checkout/view.ts`), and the published terms say *"Receipts and invoices name the
//! entity in force at the time of the transaction"* (`ToS` §7, `apps/web/src/routes/tos.tsx`).
//! `/receipts` is even reserved in `apps/web/src/reserved.ts` so no seller can take the handle —
//! the name was held for a page nobody built.
//!
//! Money left a buyer's card and the product handed back nothing they could file, forward to
//! accounts payable, or quote in a dispute.
//!
//! # What these tests hold
//!
//! **1. D66 §3, which is the whole reason a receipt cannot be assembled from configuration.** The
//! ruling is *"a receipt renders the entity that was in force when the charge happened, never
//! today's"*. So the decisive test writes a checkout whose `platform_entity` is deliberately NOT
//! the entity this deployment is configured with, and requires the receipt to name the row's. A
//! receipt built from `MoneyScope` would pass every other assertion here and fail that one.
//!
//! **2. The capability, and its refusal discipline.** The receipt rides the checkout's own id and
//! `public_token`, so a wrong or missing token is `404` and never `403` — a `403` confirms the id
//! exists and makes the id space probeable for other people's purchases. Every refusal below is
//! paired with the SAME request carrying the right token, because a `404` on its own is also what
//! a broken route returns.
//!
//! **3. A receipt only exists for a purchase that happened.** A checkout that never booked is
//! `404`, not an empty receipt: a document headed "receipt" describing a payment that never
//! completed is worse than no document, because it is one a person could file and quote at us.
//!
//! **4. The two secrets on the row stay on the row.** `browser_credential` is a client secret and
//! `rail_payer` identifies a stored instrument; neither may appear, and the test asserts their
//! ABSENCE against a row where both are populated — otherwise it would pass on a row that never
//! had them.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use ever_now_api::{AppState, router};
use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::store::{self, Kind, Lane, NewCheckout};
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_realtime::Hub;
use serde_json::Value;
use sqlx::Acquire as _;
use tower::ServiceExt as _;

/// The entity written onto the row, chosen so it CANNOT be the deployment's configured one.
///
/// This is the load-bearing fixture. D66 §3 is a statement about where the value comes from, and
/// the only way to test "from the row, not from today's configuration" is to make the two differ.
const ENTITY_AT_THE_TIME: &str = "Ever Technologies Ltd (entity as at the purchase, not today)";

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> String {
    format!(
        "{label}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP receipt: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 4).await.ok()?;
    apply_migrations(&pool, &core_migration_set()).await.ok()?;
    Some(pool)
}

fn deps(scope: &MoneyScope) -> CheckoutDeps {
    CheckoutDeps {
        backend: Arc::new(FakeBackend::new(Arc::new(FakeRail::default()))),
        scope: scope.clone(),
        web_url: "http://localhost".to_owned(),
    }
}

/// A completed purchase, and the token that reads it.
struct Paid {
    id: String,
    token: String,
}

impl Paid {
    /// A token of the right SHAPE that is not this row's — so a refusal is about the value.
    fn wrong() -> String {
        format!("{:0>64}", unique("nope"))
    }
}

/// Writes a checkout and marks it booked.
///
/// The state is moved with SQL rather than through `mark_booked`, which requires a `pending` row
/// and a `Booked` carrying rail facts this test does not need. What is being tested is the
/// projection of a booked row, not the transition into one — that has its own coverage.
async fn write_paid_checkout(pool: &PgPool, scope: &MoneyScope, kind: Kind) -> Paid {
    let id = ulid::Ulid::new().to_string();
    // `public_token` is UNIQUE in the schema, so it must be per-row or a second insert fails on
    // the constraint rather than on anything this test asserts.
    let token = format!("{:0>64}", unique("tok"));
    let usd = |minor: i64| Money::from_minor(minor, Currency::Usd);
    let mut conn = pool.acquire().await.expect("connection");
    let mut tx = conn.begin().await.expect("begin");
    let inserted = store::insert(
        &mut tx,
        &NewCheckout {
            id: id.clone(),
            public_token: token.clone(),
            kind,
            account_id: None,
            buyer_email: format!("{}@buyer.test", unique("rcpt")),
            seller: Some("a-seller".to_owned()),
            tag: None,
            market: None,
            locale: String::new(),
            handle: None,
            // $60.00 + 5% = $63.00, the worked example `/pricing` and `/about` both use.
            amount: usd(6_000),
            fee: usd(300),
            fee_basis_minor: None,
            fee_month: None,
            charged: usd(6_300),
            lane: Lane::Capture,
            platform_entity: ENTITY_AT_THE_TIME.to_owned(),
            rail: scope.rail.to_string(),
            rail_mode: "test".to_owned(),
            rail_ref: format!("pi_{}", unique("ref")),
            // Both secrets POPULATED, so the absence assertions below are about the projection
            // rather than about a row that never carried them.
            rail_payer: Some(format!("cus_{}", unique("payer"))),
            browser_credential: "pi_12345_secret_do_not_print".to_owned(),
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
    sqlx::query(
        "UPDATE checkout_intent SET state = 'booked', booked_at = now(), domain_ref = $2 \
         WHERE id = $1",
    )
    .bind(&id)
    .bind(format!("slot:{}", unique("slot")))
    .execute(&mut *tx)
    .await
    .expect("mark the checkout booked");
    tx.commit().await.expect("commit");
    Paid { id, token }
}

fn state_with(pool: PgPool, scope: &MoneyScope) -> AppState {
    AppState::new(Hub::new())
        .with_pool(pool)
        .with_money_scope(scope.clone())
        .with_checkout(deps(scope))
}

async fn fetch(state: &AppState, uri: &str) -> (StatusCode, String) {
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(uri)
                .body(Body::empty())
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

/// The receipt names the entity that was in force AT THE PURCHASE, and the money in three parts.
#[tokio::test]
async fn a_receipt_names_the_entity_that_was_in_force_when_the_charge_happened() {
    let Some(pool) = pool().await else {
        return;
    };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let paid = write_paid_checkout(&pool, &scope, Kind::Bid).await;
    let state = state_with(pool, &scope);

    let (status, body) = fetch(
        &state,
        &format!(
            "/v1/checkout/intents/{}/receipt?token={}",
            paid.id, paid.token
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the receipt must render: {body}");
    let receipt: Value = serde_json::from_str(&body).expect("the receipt is JSON");

    // 🔑 D66 §3. The row's entity, not the deployment's. These two are deliberately different, so
    // a receipt assembled from `MoneyScope` fails here and nowhere else.
    assert_eq!(
        receipt["platform_entity"], ENTITY_AT_THE_TIME,
        "the receipt must name the merchant of record AT THE TIME, read off the row — a receipt \
         built from today's configuration restates history every time the entity changes: {body}"
    );
    assert_ne!(
        receipt["platform_entity"].as_str().unwrap_or_default(),
        scope.platform_entity.to_string(),
        "the fixture is pointless unless the row's entity differs from the configured one"
    );

    // D32 §3: the price, the fee on top, and the total actually charged — three named figures.
    assert_eq!(receipt["amount_minor"], 6_000);
    assert_eq!(receipt["fee_minor"], 300);
    assert_eq!(receipt["charged_minor"], 6_300);
    assert_eq!(receipt["currency"], "USD");

    // The versions this buyer actually accepted, frozen at purchase.
    assert_eq!(receipt["tos_version"], LEGAL_VERSIONS.tos);
    assert_eq!(receipt["privacy_version"], LEGAL_VERSIONS.privacy);

    // It names a thing, not just a sum, and says when.
    assert!(
        receipt["reference"].as_str().is_some_and(|r| !r.is_empty()),
        "a receipt must name what the money bought: {body}"
    );
    assert!(
        receipt["paid_at"]
            .as_str()
            .is_some_and(|at| at.contains('T')),
        "a receipt must say when it was paid: {body}"
    );
    assert_eq!(receipt["kind"], "bid");
}

/// The two secrets on the checkout row must never reach the receipt.
#[tokio::test]
async fn a_receipt_carries_neither_the_client_secret_nor_the_stored_instrument() {
    let Some(pool) = pool().await else {
        return;
    };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let paid = write_paid_checkout(&pool, &scope, Kind::Bid).await;
    let state = state_with(pool, &scope);

    let (status, body) = fetch(
        &state,
        &format!(
            "/v1/checkout/intents/{}/receipt?token={}",
            paid.id, paid.token
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the receipt must render: {body}");

    // The row carries both (the fixture populates them deliberately), so these absences are about
    // the projection and not about an empty column.
    assert!(
        !body.contains("secret_do_not_print"),
        "the browser credential is a CLIENT SECRET and must not be in a document a buyer keeps, \
         forwards or files: {body}"
    );
    assert!(
        !body.contains("cus_"),
        "the rail payer identifies a stored payment instrument and does not belong on a receipt: \
         {body}"
    );
    // The control: the payment reference a buyer WOULD quote is present, so the two absences
    // above are not simply "this route returns nothing from the rail".
    assert!(
        body.contains("pi_"),
        "the payment reference must be present — it is what a buyer quotes in a dispute: {body}"
    );
}

/// The token is the capability, and every way of failing it answers alike.
#[tokio::test]
async fn a_receipt_needs_its_own_token_and_a_purchase_that_happened() {
    let Some(pool) = pool().await else {
        return;
    };
    let scope = MoneyScope::from_parts(None, None).expect("scope");
    let paid = write_paid_checkout(&pool, &scope, Kind::Claim).await;
    let state = state_with(pool, &scope);

    // The control, first: with the right token it renders. Every 404 below is attributable only
    // because this one is a 200.
    let (status, body) = fetch(
        &state,
        &format!(
            "/v1/checkout/intents/{}/receipt?token={}",
            paid.id, paid.token
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the control must render: {body}");

    // A token of the right shape that is not this row's.
    let (status, _) = fetch(
        &state,
        &format!(
            "/v1/checkout/intents/{}/receipt?token={}",
            paid.id,
            Paid::wrong()
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a wrong token must be 404, never 403 — a 403 confirms the id exists"
    );

    // An id nobody ever minted, with a well-formed token.
    let (status, _) = fetch(
        &state,
        &format!(
            "/v1/checkout/intents/{}/receipt?token={}",
            ulid::Ulid::new(),
            paid.token
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "an unknown id must be 404");

    // 🔑 A checkout that never completed has no receipt — not an empty one. Same row, same token,
    // state moved back: the ONLY difference is whether the purchase happened.
    sqlx::query("UPDATE checkout_intent SET state = 'pending', booked_at = NULL WHERE id = $1")
        .bind(&paid.id)
        .execute(state.pool.as_ref().expect("pool"))
        .await
        .expect("move the checkout back");
    let (status, _) = fetch(
        &state,
        &format!(
            "/v1/checkout/intents/{}/receipt?token={}",
            paid.id, paid.token
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a checkout that never booked must not produce a document headed `receipt` — that is one \
         a person could file, forward, or quote at us"
    );
}
