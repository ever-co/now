// SPDX-License-Identifier: Apache-2.0
//! **Hours paid out as they are used** (spec 039: A1–A10), over HTTP, on the fake rail, with the
//! worker's own jobs.
//!
//! A buyer pays for ten hours at once. The seller's workspace reports each day's minutes, and each
//! report pays out its part: the parts add up to the payment to the cent, a correction takes back
//! exactly what it corrects, and what nobody used by the last day is the seller's, unless its buyer
//! asked for it back in time.
//!
//! A trial from the same seller is hours too (spec 040 US5): reports draw them, and they pay nobody
//! anything beyond the fee.
//!
//! Requires Postgres; skips without `DATABASE_URL`, like every integration test here.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use ever_now_api::{AppState, router};
use ever_now_auth::workspace::{self, Scope};
use ever_now_auth::{Account, create_session, issue_login, verify_login};
use ever_now_checkout::backend::{FakeBackend, GrantKind};
use ever_now_checkout::payouts::{self, StartedFrom};
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS, notifications};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_gauzy_client::Secret;
use ever_now_gauzy_client::fake::{FakeConfig, FakeGauzy};
use ever_now_payments_api::{NotificationAudience, PayeeStanding, PaymentRail, RailOutcomes};
use ever_now_plugin_auction::fixed::{HourOffer, ListingMode, Pricing};
use ever_now_plugin_auction::{
    MANIFEST as AUCTION, engine, pool, service, settlement, store as listings,
};
use ever_now_plugin_gauzy::connect::{ConnectRequest, connect as gauzy_connect};
use ever_now_plugin_gauzy::intake::{hold_pass, intake_pass};
use ever_now_plugin_gauzy::record::{UsageAccepted, WorkerKind};
use ever_now_plugin_gauzy::store::{Connection, Mapping, Owner, put_mapping};
use ever_now_plugin_gauzy::writer::{Context, WriteReport, write_pass};
use ever_now_plugin_gauzy::{CredentialKey, Keys, Reach, Settings};
use ever_now_plugin_host::{MoneyScope, apply, seller_month_volume};
use ever_now_plugin_payments_fake::{
    FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID, FakeRail, FakeSettlement,
};
use ever_now_test_utils::event_schema;
use ever_now_worker::gauzy::AuctionSlots;
use ever_now_worker::payout_events::lines_reconcile;
use ever_now_worker::{RailContext, run_one};
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

/// $29 an hour: ten of them are $290.00, and the buyer's fee on that is $14.50.
const HOUR: i64 = 2_900;
const PRICE: i64 = 29_000;
const BUYER_FEE: i64 = 1_450;
/// What a trial costs here: the plugin's default.
const TRIAL_FEE: i64 = 900;

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Everything one test pays, reports and dispatches with: a rail nobody else uses.
struct World {
    pool: PgPool,
    state: AppState,
    rail: Arc<FakeRail>,
    scope: MoneyScope,
    worker: RailContext,
}

/// A seller workspace with one account on sale, and the credential that reports its hours.
#[derive(Clone)]
struct Shop {
    workspace: String,
    handle: String,
    token: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct Sale {
    id: String,
    capture_ref: String,
    start_at: OffsetDateTime,
    end_at: OffsetDateTime,
}

async fn world() -> Option<World> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP minute_pools: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 6).await.expect("unreachable database");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set).await.expect("migrations");
    }
    let stem = format!("{:0>10}", unique(""));
    let name = ever_now_core::Rail::new(format!("fake-{}", &stem[stem.len() - 10..]))
        .expect("a valid rail key");
    let rail = Arc::new(FakeRail::named(name.clone()));
    let scope = MoneyScope::from_parts(None, Some(name.as_str())).expect("a scope");
    let deps = CheckoutDeps {
        backend: Arc::new(FakeBackend::new(Arc::clone(&rail))),
        scope: scope.clone(),
        web_url: "http://web.test".to_owned(),
    };
    let mut state = AppState::new(ever_now_realtime::Hub::new())
        .with_pool(pool.clone())
        .with_money_scope(scope.clone())
        .with_checkout(deps.clone());
    state.require_auth = true;
    let worker = RailContext {
        rail: Arc::clone(&rail) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(&rail) as Arc<dyn RailOutcomes>],
        checkout: Some(deps),
    };
    Some(World {
        pool,
        state,
        rail,
        scope,
        worker,
    })
}

impl World {
    async fn send(
        &self,
        method: &str,
        path: &str,
        header: Option<(&str, String)>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(path);
        if let Some((name, value)) = header {
            builder = builder.header(name, value);
        }
        let request = match body {
            Some(body) => builder
                .header("content-type", "application/json")
                .body(Body::from(body.to_string())),
            None => builder.body(Body::empty()),
        }
        .expect("a well-formed request");
        let response = router(self.state.clone())
            .oneshot(request)
            .await
            .expect("the router cannot fail");
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("a body");
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()));
        (status, value)
    }

    /// Somebody signed in from a mailbox nobody else here has.
    async fn person(&self, name: &str) -> (Account, String) {
        let email = format!("{name}@{}.example", unique("acme"));
        let now = OffsetDateTime::now_utc();
        let mut conn = self.pool.acquire().await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let issued = issue_login(&mut tx, &email, "http://web.test/login/verify", now)
            .await
            .expect("a login");
        let account = verify_login(&mut tx, &issued.raw, now)
            .await
            .expect("a verification");
        let session = create_session(&mut tx, &account.id, now)
            .await
            .expect("a session");
        tx.commit().await.expect("commit");
        (account, session.raw)
    }

    /// A workspace whose one account sells ten-hour pools at $29 an hour, and can be paid.
    async fn shop(&self) -> Shop {
        let (owner, _) = self.person("owner").await;
        let now = OffsetDateTime::now_utc();
        let deps = self.state.checkout.as_ref().expect("a rail");
        let entity = deps.scope.platform_entity.clone();
        let handle = unique("poolshop");
        let mut conn = self.pool.acquire().await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let made = workspace::create_workspace(
            &mut tx,
            &owner,
            "Northwind",
            entity.as_str(),
            LEGAL_VERSIONS.tos,
            now,
        )
        .await
        .expect("a workspace");
        let account = workspace::create_owned_account(
            &mut tx,
            &made.id,
            &handle,
            "agent",
            &unique("account"),
            now,
        )
        .await
        .expect("an account");
        let credential = workspace::mint_credential(
            &mut tx,
            &made.id,
            "reports",
            &[Scope::UsageWrite, Scope::PayoutsRead, Scope::TrialDecide],
            &owner.id,
            now,
        )
        .await
        .expect("a credential");
        tx.commit().await.expect("commit");
        let _link = payouts::onboard_at(
            &self.pool,
            deps,
            &owner.id,
            "http://web.test",
            owner.email.as_deref().expect("an address"),
            "US",
            StartedFrom::Workspace(&made.id),
        )
        .await
        .expect("the rail")
        .expect("an onboarding link");
        let payee = deps
            .backend
            .payee(&mut conn, &entity, &owner.id)
            .await
            .expect("the payee")
            .expect("one payee");
        deps.backend
            .grant_payee(
                &mut conn,
                &entity,
                &payee.position,
                &made.id,
                GrantKind::Own,
                &owner.id,
                now,
            )
            .await
            .expect("a grant");
        let standing = PayeeStanding {
            position: payee.position.clone(),
            can_receive: true,
            onboarding_complete: true,
            blocked_reason: None,
            outstanding: Vec::new(),
        };
        deps.backend
            .update_payee(&mut conn, &entity, &standing, now)
            .await
            .expect("the payee can receive");
        deps.backend
            .route_account(
                &mut conn,
                &entity,
                &account,
                &made.id,
                &payee.position,
                &owner.id,
                now,
            )
            .await
            .expect("a route");
        self.list(&handle, pool::Settlement::Pool { validity_days: 90 })
            .await;
        Shop {
            workspace: made.id,
            handle,
            token: credential.raw,
        }
    }

    async fn list(&self, handle: &str, settlement: pool::Settlement) {
        let usd = |minor| Money::from_minor(minor, Currency::Usd);
        let mut conn = self.pool.acquire().await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        listings::upsert_listing(
            &mut tx,
            handle,
            Duration::hours(1),
            usd(HOUR),
            Duration::ZERO,
            false,
        )
        .await
        .expect("a listing");
        let pricing = Pricing {
            mode: ListingMode::FixedPrice,
            list_price: Some(usd(HOUR)),
            offers: [10, 20]
                .map(|hours| HourOffer {
                    hours,
                    discount_bps: 0,
                })
                .to_vec(),
            billing_mode: None,
        };
        listings::set_pricing(&mut tx, handle, &pricing)
            .await
            .expect("a price");
        listings::set_settlement(&mut tx, handle, settlement)
            .await
            .expect("a settlement");
        tx.commit().await.expect("commit");
    }

    /// Ten hours bought through the checkout and paid for: the sale, and what the buyer was shown.
    async fn bought(&self, handle: &str, buyer: &str) -> (Sale, Value) {
        self.bought_hours(handle, buyer, 10).await
    }

    async fn bought_hours(&self, handle: &str, buyer: &str, hours: u32) -> (Sale, Value) {
        let (status, body) = self
            .send(
                "POST",
                "/v1/checkout/intents",
                Some(("x-ever-now-session", buyer.to_owned())),
                Some(json!({
                    "kind": "purchase",
                    "seller": handle,
                    "offer": format!("hours:{hours}"),
                    "idempotency_key": unique("pay"),
                    "accept": { "tos": LEGAL_VERSIONS.tos, "privacy": LEGAL_VERSIONS.privacy },
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["checkout_id"].as_str().expect("an id");
        let payment: String =
            sqlx::query_scalar("SELECT rail_ref FROM checkout_intent WHERE id = $1")
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .expect("the checkout");
        self.paid(&payment).await;
        (self.newest_sale(handle).await, body)
    }

    /// What `handle` sold last, with its payment at the rail.
    async fn newest_sale(&self, handle: &str) -> Sale {
        let sale: Sale = sqlx::query_as(
            "SELECT id, capture_ref, start_at, end_at FROM p_auction.slot
              WHERE seller = $1 ORDER BY created_at DESC LIMIT 1",
        )
        .bind(handle)
        .fetch_one(&self.pool)
        .await
        .expect("the sale");
        self.dispatch_money(&sale.capture_ref).await;
        sale
    }

    /// The shop offers a trial of four hours, and a buyer's application for it is approved.
    async fn approved_trial(&self, shop: &Shop, buyer: &str) -> String {
        let mut conn = self.pool.acquire().await.expect("a connection");
        listings::set_trial(&mut conn, &shop.handle, Some(4))
            .await
            .expect("a trial");
        let (_, terms) = self
            .send(
                "GET",
                &format!("/v1/sellers/{}/trial", shop.handle),
                None,
                None,
            )
            .await;
        let over_time = listings::read_listing(&mut conn, &shop.handle)
            .await
            .expect("storage")
            .is_some_and(|listing| listing.settlement != pool::Settlement::Block);
        assert_eq!(terms["valid_days"].is_null(), !over_time, "{terms}");
        let (status, body) = self
            .send(
                "POST",
                &format!("/v1/sellers/{}/trial-applications", shop.handle),
                Some(("x-ever-now-session", buyer.to_owned())),
                Some(json!({ "what_they_want_to_do": "Port our worker." })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["id"].as_str().expect("an id").to_owned();
        let (status, body) = self
            .decide_trial(shop, &id, "decision", json!({ "decision": "approve" }))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        id
    }

    /// The workspace decides one of its applications, or calls it off.
    async fn decide_trial(
        &self,
        shop: &Shop,
        id: &str,
        step: &str,
        body: Value,
    ) -> (StatusCode, Value) {
        self.send(
            "POST",
            &format!("/v1/seller-workspace/trial-applications/{id}/{step}"),
            Some(("authorization", format!("Bearer {}", shop.token))),
            Some(body),
        )
        .await
    }

    /// The newest application as the workspace's own list shows it.
    async fn trials_received(&self, shop: &Shop) -> Value {
        let (status, body) = self
            .send(
                "GET",
                "/v1/seller-workspace/trial-applications",
                Some(("authorization", format!("Bearer {}", shop.token))),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["applications"][0].clone()
    }

    /// An approved trial, paid for: its sale.
    async fn paid_trial(&self, shop: &Shop, buyer: &str, id: &str) -> Sale {
        let (status, body) = self
            .send(
                "POST",
                "/v1/checkout/intents",
                Some(("x-ever-now-session", buyer.to_owned())),
                Some(json!({
                    "kind": "trial",
                    "trial_application_id": id,
                    "idempotency_key": unique("pay"),
                    "accept": { "tos": LEGAL_VERSIONS.tos, "privacy": LEGAL_VERSIONS.privacy },
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let valid_days: Option<i16> =
            sqlx::query_scalar("SELECT valid_days FROM p_trials.application WHERE id = $1")
                .bind(id)
                .fetch_one(&self.pool)
                .await
                .expect("the application");
        let bought = valid_days.map_or("one 4-hour trial", |_| "4 hours, to use within 30 days");
        let said = body["disclosures"]["block_is_the_unit"].as_str();
        assert!(said.is_some_and(|said| said.contains(bought)), "{body}");
        let payment: String =
            sqlx::query_scalar("SELECT rail_ref FROM checkout_intent WHERE id = $1")
                .bind(body["checkout_id"].as_str().expect("an id"))
                .fetch_one(&self.pool)
                .await
                .expect("the checkout");
        self.answered(&payment, FakeSettlement::Held, "hold_placed")
            .await;
        self.newest_sale(&shop.handle).await
    }

    /// Where an application stands.
    async fn application(&self, id: &str) -> String {
        sqlx::query_scalar("SELECT status FROM p_trials.application WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .expect("the application")
    }

    /// The rail's word that the card was charged.
    async fn paid(&self, payment: &str) {
        self.answered(payment, FakeSettlement::Captured, "capture_succeeded")
            .await;
    }

    /// The rail's word on a payment, which must book what it pays for.
    async fn answered(&self, payment: &str, settlement: FakeSettlement, kind: &str) {
        self.rail
            .settle_intent(payment, settlement)
            .expect("the payment exists");
        let body = json!({ "id": unique("evt"), "type": kind, "object": payment })
            .to_string()
            .into_bytes();
        let headers = vec![(
            FAKE_SIGNATURE_HEADER.to_owned(),
            FAKE_SIGNATURE_VALID.to_owned(),
        )];
        let answer = notifications::receive(
            &self.pool,
            self.state.checkout.as_ref().expect("a checkout"),
            notifications::Delivery {
                entity: &self.scope.platform_entity,
                audience: NotificationAudience::Platform,
                headers: &headers,
                body: &body,
            },
            OffsetDateTime::now_utc(),
        )
        .await;
        assert_eq!(answer.status, 200, "{:?}", answer.body);
        let outcome = answer.body["outcome"].as_str().unwrap_or("");
        assert!(outcome.starts_with("booked"), "{outcome}");
    }

    /// Runs the rail calls a sale's movements queued.
    async fn dispatch_money(&self, capture_ref: &str) {
        let jobs: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM ever_now_job
              WHERE completed_at IS NULL AND parked_at IS NULL AND kind = 'money.rail'
                AND payload::text LIKE '%' || $1 || '%'
              ORDER BY id",
        )
        .bind(capture_ref)
        .fetch_all(&self.pool)
        .await
        .expect("the queue");
        for job in jobs {
            run_one(&self.pool, &self.scope, &self.worker, job)
                .await
                .expect("the worker runs");
        }
    }

    /// Makes the newest unfinished job of `kind` that names `what` due, and runs it.
    async fn run(&self, kind: &str, what: &str) -> usize {
        let job: i64 = sqlx::query_scalar(
            "UPDATE ever_now_job SET run_at = now() WHERE id = (
                 SELECT id FROM ever_now_job
                  WHERE kind = $1 AND completed_at IS NULL
                    AND payload::text LIKE '%' || $2 || '%'
                  ORDER BY id LIMIT 1)
             RETURNING id",
        )
        .bind(kind)
        .bind(what)
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|error| panic!("no `{kind}` job for {what}: {error}"));
        let report = run_one(&self.pool, &self.scope, &self.worker, job)
            .await
            .expect("the worker runs");
        report.completed
    }

    async fn report(&self, shop: &Shop, body: &Value) -> (StatusCode, Value) {
        self.send(
            "POST",
            "/v1/seller-workspace/usage-reports",
            Some(("authorization", format!("Bearer {}", shop.token))),
            Some(body.clone()),
        )
        .await
    }

    /// Sends a report that must be accepted.
    async fn accepted(&self, shop: &Shop, body: &Value) -> Value {
        let (status, answer) = self.report(shop, body).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
        answer
    }

    /// Staff decide what a buyer reported.
    async fn decided(&self, sale: &Sale, upheld: bool) -> Result<(), String> {
        let now = OffsetDateTime::now_utc();
        let mut conn = self.pool.acquire().await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let placed = service::resolve_dispute(&mut tx, &sale.id, upheld, now)
            .await
            .map_err(|error| error.to_string())?;
        apply(
            &mut tx,
            AUCTION.id,
            AUCTION.capabilities,
            &self.scope,
            &placed.effects,
        )
        .await
        .expect("the decision's effects");
        tx.commit().await.expect("commit");
        Ok(())
    }

    /// The buyer's side of a reported problem, as the sale keeps it.
    async fn disputed(&self, sale: &Sale) {
        sqlx::query("UPDATE p_auction.slot SET release_state = 'disputed' WHERE id = $1")
            .bind(&sale.id)
            .execute(&self.pool)
            .await
            .expect("a dispute");
    }

    async fn balance(&self, account: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT COALESCE(SUM(p.amount_minor), 0)::bigint
               FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
              WHERE a.key = $1",
        )
        .bind(account)
        .fetch_one(&self.pool)
        .await
        .expect("a balance")
    }

    /// What everything booked for one capture adds up to, by account.
    async fn booked(&self, capture_ref: &str) -> BTreeMap<String, i64> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT a.key, SUM(p.amount_minor)::bigint
               FROM ledger_entry e
               JOIN ledger_posting p ON p.entry_id = e.id
               JOIN ledger_account a ON a.id = p.account_id
              WHERE left(e.reference, length($1)) = $1
              GROUP BY a.key",
        )
        .bind(format!("auction:{capture_ref}"))
        .fetch_all(&self.pool)
        .await
        .expect("the ledger");
        rows.into_iter().collect()
    }

    /// What the seller's fee tier counts for this month.
    async fn month_of(&self, handle: &str) -> i64 {
        let since = ever_now_core::month_start(OffsetDateTime::now_utc());
        let mut conn = self.pool.acquire().await.expect("a connection");
        seller_month_volume(&mut conn, None, handle, since)
            .await
            .expect("the seller's month")
    }

    async fn events(&self, topic: &str, kind: &str) -> Vec<Value> {
        sqlx::query_scalar(
            "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 ORDER BY id",
        )
        .bind(topic)
        .bind(kind)
        .fetch_all(&self.pool)
        .await
        .expect("the outbox")
    }

    /// The pool as it stands: `(drawn, settled price, settled fee, status)`.
    async fn stands(&self, sale: &Sale) -> (i32, i64, i64, String) {
        sqlx::query_as(
            "SELECT drawn_minutes, settled_price_minor, settled_fee_minor, status
               FROM p_auction.pool WHERE slot_id = $1",
        )
        .bind(&sale.id)
        .fetch_one(&self.pool)
        .await
        .expect("the pool")
    }

    /// Lets `ago` pass for everything this sale's parts wait on.
    async fn later(&self, sale: &Sale, ago: Duration) {
        sqlx::query(
            "UPDATE p_auction.pool_slice x SET settled_at = x.settled_at - make_interval(secs => $2)
               FROM p_auction.pool p WHERE p.id = x.pool_id AND p.slot_id = $1",
        )
        .bind(&sale.id)
        .bind(ago.as_seconds_f64())
        .execute(&self.pool)
        .await
        .expect("time passes");
    }

    /// Takes the sale to the day after its last.
    async fn past_its_last_day(&self, sale: &Sale) {
        self.earlier(sale, Duration::days(91)).await;
    }

    /// Makes the sale one that was made `ago` earlier, with its jobs where they were.
    async fn earlier(&self, sale: &Sale, ago: Duration) {
        sqlx::query(
            "WITH over AS (
                 UPDATE p_auction.pool SET starts_at = starts_at - make_interval(secs => $2),
                        expires_at = expires_at - make_interval(secs => $2)
                  WHERE slot_id = $1)
             UPDATE p_auction.slot SET start_at = start_at - make_interval(secs => $2),
                    end_at = end_at - make_interval(secs => $2)
              WHERE id = $1",
        )
        .bind(&sale.id)
        .bind(ago.as_seconds_f64())
        .execute(&self.pool)
        .await
        .expect("time passes");
    }

    /// The buyer asks for the hours nobody used.
    async fn ask(&self, sale: &Sale, buyer: &str) -> (StatusCode, Value) {
        self.send(
            "POST",
            &format!("/v1/my/purchases/{}/money-back", sale.id),
            Some(("x-ever-now-session", buyer.to_owned())),
            None,
        )
        .await
    }

    /// What the buyer reads of their hours.
    async fn usage(&self, sale: &Sale, buyer: &str) -> Value {
        let (status, body) = self
            .send(
                "GET",
                &format!("/v1/my/purchases/{}/usage", sale.id),
                Some(("x-ever-now-session", buyer.to_owned())),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    /// The buyer's request is one that was made `ago` earlier.
    async fn waited(&self, sale: &Sale, ago: Duration) {
        sqlx::query(
            "UPDATE p_auction.pool
                SET money_back_asked_at = money_back_asked_at - make_interval(secs => $2),
                    money_back_due_at = money_back_due_at - make_interval(secs => $2)
              WHERE slot_id = $1",
        )
        .bind(&sale.id)
        .bind(ago.as_seconds_f64())
        .execute(&self.pool)
        .await
        .expect("time passes");
    }

    /// How many answers to a request are due now.
    async fn answers_due(&self, sale: &Sale) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM ever_now_job
              WHERE kind = $1 AND completed_at IS NULL AND (run_at IS NULL OR run_at <= now())
                AND payload->>'slot' = $2",
        )
        .bind(pool::MONEY_BACK_JOB)
        .bind(&sale.id)
        .fetch_one(&self.pool)
        .await
        .expect("the queue")
    }

    /// FR-023: what was paid out, less what came back of it, plus what went back to the buyer is the
    /// payment, and no cent of it waits anywhere.
    async fn adds_up(&self, sale: &Sale) {
        let (price, paid_price, fee, paid_fee): (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT p.price_minor, (s.price - r.price + b.price)::bigint,
                    p.buyer_fee_minor, (s.fee - r.fee + b.fee)::bigint
               FROM p_auction.pool p,
                    LATERAL (SELECT COALESCE(sum(price_minor), 0) AS price,
                                    COALESCE(sum(buyer_fee_minor), 0) AS fee
                               FROM p_auction.pool_slice WHERE pool_id = p.id) s,
                    LATERAL (SELECT COALESCE(sum(v.price_minor), 0) AS price,
                                    COALESCE(sum(v.buyer_fee_minor), 0) AS fee
                               FROM p_auction.pool_reversal v
                               JOIN p_auction.pool_slice x ON x.id = v.slice_id
                              WHERE x.pool_id = p.id) r,
                    LATERAL (SELECT COALESCE(sum(price_minor), 0) AS price,
                                    COALESCE(sum(buyer_fee_minor), 0) AS fee
                               FROM p_auction.pool_refund WHERE pool_id = p.id) b
              WHERE p.slot_id = $1",
        )
        .bind(&sale.id)
        .fetch_one(&self.pool)
        .await
        .expect("the pool");
        assert_eq!((paid_price, paid_fee), (price, fee));
        let booked = self.booked(&sale.capture_ref).await;
        for (account, sum) in &booked {
            assert!(!account.starts_with("payable:") || *sum == 0, "{booked:?}");
        }
    }

    /// What the seller was told of the refunds of their sales, oldest first.
    async fn refunds_told(&self, shop: &Shop) -> Vec<Value> {
        let topic = format!("seller/{}", shop.handle);
        let told = self.events(&topic, "money.refund_started").await;
        for body in &told {
            valid("money.refund_started", 2, body);
        }
        told
    }
}

/// A day's final report: `minutes` of one instance, drawn from one sale.
fn day(shop: &Shop, sale: &Sale, day: &str, minutes: i32) -> Value {
    json!({
        "idempotency_key": unique("report"),
        "workspace_id": shop.workspace,
        "engagement_ref": format!("engagement-{}", shop.handle),
        "profile_handle": shop.handle,
        "billing_day": day,
        "billing_tz": "UTC",
        "status": "final",
        "version": 1,
        "previous_minutes": 0,
        "minutes": minutes,
        "unit": "instance_minutes",
        "by_instance": [{ "instance_ref": "instance-1", "minutes": minutes }],
        "drawn_from": [{ "slot_id": sale.id, "minutes": minutes }],
        "work_summary": "Moved the billing worker to the new queue.",
    })
}

/// The version after `report`, with `minutes` in place of its own.
fn corrected(report: &Value, minutes: i32) -> Value {
    let mut next = report.clone();
    next["idempotency_key"] = json!(unique("report"));
    next["version"] = json!(report["version"].as_i64().unwrap_or(0) + 1);
    next["previous_minutes"] = report["minutes"].clone();
    next["minutes"] = json!(minutes);
    next["by_instance"][0]["minutes"] = json!(minutes);
    next["drawn_from"] = if minutes == 0 {
        json!([])
    } else {
        json!([{ "slot_id": report["drawn_from"][0]["slot_id"], "minutes": minutes }])
    };
    next
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or("")
}

fn valid(kind: &str, version: u32, body: &Value) {
    let schema = event_schema::load(kind, version).expect("the schema");
    let problems = event_schema::validate(&schema, body, true);
    assert!(problems.is_empty(), "{problems:?}\n{body}");
}

// ── the sale ─────────────────────────────────────────────────────────────────

/// A1's first half: one payment, a pool of six hundred minutes, and nothing for the seller yet. The
/// control is the same seller selling blocks: that sale pays them at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sale_of_hours_is_paid_once_and_pays_nobody_yet() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, shown) = world.bought(&shop.handle, &buyer).await;

    assert_eq!(sale.end_at - sale.start_at, Duration::days(90));
    let last_day = sale.end_at.date();
    let line = format!(
        "Unused hours of your first block are refundable within 30 days. Unused hours expire on \
         {last_day} and are paid to the seller."
    );
    assert!(shown.to_string().contains(&line), "{shown}");
    assert!(
        !shown.to_string().contains("No refunds for unused time"),
        "the block's line is not a pool's: {shown}"
    );

    let won = world
        .events(&format!("seller/{}", shop.handle), engine::SLOT_WON)
        .await;
    assert_eq!(won.len(), 1, "{won:?}");
    valid(engine::SLOT_WON, 2, &won[0]);
    assert_eq!(won[0]["settlement"], "pool");
    assert_eq!(won[0]["pool_minutes"], 600);
    assert!(won[0]["pool_id"].is_string(), "{}", won[0]);
    assert!(won[0]["expires_at"].is_string(), "{}", won[0]);

    assert_eq!(world.stands(&sale).await, (0, 0, 0, "active".to_owned()));
    let seller = format!("seller:{}", shop.handle);
    assert_eq!(world.balance(&seller).await, 0);

    // The next buyer's hours do not wait for these to run out.
    let (_, other) = world.person("lee").await;
    let (second, _) = world.bought(&shop.handle, &other).await;
    assert!(
        second.start_at < sale.start_at + Duration::days(1),
        "{second:?}"
    );

    world.list(&shop.handle, pool::Settlement::Block).await;
    world.bought(&shop.handle, &other).await;
    assert!(world.balance(&seller).await < 0, "a block pays at once");
}

/// Once the payment has settled both sides are put in touch, and what they are told names the hours: the
/// weeks these can be used in are no appointment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn both_sides_are_put_in_touch_about_the_hours_that_were_bought() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world.dispatch_money(&sale.capture_ref).await;

    let mut conn = world.pool.acquire().await.expect("connection");
    let mut in_touch = None;
    // A shared database may hold older paid sales; each pass takes a batch, oldest first.
    for _ in 0..20 {
        settlement::settlement_pass(&mut conn, OffsetDateTime::now_utc(), 500)
            .await
            .expect("a settlement pass");
        in_touch = settlement::contact_exchanged_at(&mut conn, &sale.id)
            .await
            .expect("read");
        if in_touch.is_some() {
            break;
        }
    }
    assert!(in_touch.is_some(), "the payment settled");
    let told = world
        .events(
            &format!("seller/{}", shop.handle),
            engine::CONTACT_EXCHANGE_READY,
        )
        .await;
    assert_eq!(told.len(), 1, "{told:?}");
    valid(engine::CONTACT_EXCHANGE_READY, 2, &told[0]);
    assert_eq!(told[0]["pool_minutes"], 600);
}

// ── the reports ──────────────────────────────────────────────────────────────

/// A1 and FR-023: five days of two hours are five parts of $58.00 and $2.90, and together they are the
/// payment, to the cent. The sale then ends, once, months before its last day.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_five_days_pay_out_the_whole_sale_and_end_it() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;

    for (index, date) in ["2027-01-04", "2027-01-05", "2027-01-06", "2027-01-07"]
        .iter()
        .enumerate()
    {
        let answer = world.accepted(&shop, &day(&shop, &sale, date, 120)).await;
        assert_eq!(answer["status"], "accepted");
        assert_eq!(answer["slices"][0]["amount_minor"], 5_800, "{answer}");
        assert_eq!(answer["slices"][0]["buyer_fee_minor"], 290, "{answer}");
        let drawn = 120 * (i64::try_from(index).unwrap() + 1);
        assert_eq!(answer["pools"][0]["drawn_minutes"], drawn);
        assert_eq!(
            answer["pools"][0]["value_remaining_minor"],
            PRICE - 5_800 * (i64::try_from(index).unwrap() + 1)
        );
    }
    let topic = format!("seller/{}", shop.handle);
    assert!(world.events(&topic, engine::SLOT_ENDED).await.is_empty());
    world.earlier(&sale, Duration::hours(1)).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-08", 120))
        .await;
    assert_eq!(
        world.stands(&sale).await,
        (600, PRICE, BUYER_FEE, "closed".to_owned())
    );

    // Nothing of the payment is left with the buyer, and nothing was made up.
    let booked = world.booked(&sale.capture_ref).await;
    for (account, sum) in &booked {
        assert!(!account.starts_with("payable:") || *sum == 0, "{booked:?}");
    }
    let fees: i64 = booked
        .iter()
        .filter(|(account, _)| account.contains("fee"))
        .map(|(_, sum)| sum)
        .sum();
    let sellers = world.balance(&format!("seller:{}", shop.handle)).await;
    assert_eq!(-(sellers + fees), PRICE + BUYER_FEE, "{booked:?}");

    // The seller's month is the sale's price, once (FR-018), however many parts it came in.
    assert_eq!(world.month_of(&shop.handle).await, PRICE);

    // Every accepted version is announced, and names no buyer.
    let told = world.events(&topic, pool::USAGE_ACCEPTED).await;
    assert_eq!(told.len(), 5);
    for body in &told {
        valid(pool::USAGE_ACCEPTED, 1, body);
        // What a workspace's time records are written from.
        let record = UsageAccepted::parse(body).expect("a record");
        assert_eq!(record.drawn_from, [sale.id.as_str()]);
        assert_eq!(record.minutes, 120);
    }

    // The end was queued for the last day, and is due now.
    assert_eq!(world.run(engine::ENDED_JOB, &sale.capture_ref).await, 1);
    let ended = world.events(&topic, engine::SLOT_ENDED).await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    valid("time.slot_ended", 2, &ended[0]);
    assert_eq!(ended[0]["pool_minutes"], 600);

    // A day too many is refused with what is left, and moves nothing.
    let (status, refused) = world
        .report(&shop, &day(&shop, &sale, "2027-01-09", 6))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "pool_exhausted");
    assert_eq!(world.stands(&sale).await.0, 600);
}

/// A2 and A3: a corrected day moves only the difference, both ways, a replay moves nothing, and a version out
/// of turn or a key used for something else is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a2_a_correction_moves_the_difference_and_a_replay_nothing() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let seller = format!("seller:{}", shop.handle);

    let first = day(&shop, &sale, "2027-01-04", 120);
    let answer = world.accepted(&shop, &first).await;
    let after_first = world.balance(&seller).await;
    let more = corrected(&first, 138);
    let answer_more = world.accepted(&shop, &more).await;
    assert_eq!(answer_more["slices"][0]["minutes"], 18, "{answer_more}");
    assert_eq!(answer_more["slices"][0]["amount_minor"], 870);

    let stands = world.stands(&sale).await;
    let paid = world.balance(&seller).await;
    assert_eq!(world.accepted(&shop, &first).await, answer);
    assert_eq!(world.accepted(&shop, &more).await, answer_more);
    assert_eq!(world.stands(&sale).await, stands, "a replay draws nothing");
    assert_eq!(world.balance(&seller).await, paid);

    // One day is one report, whichever version is the last.
    assert_eq!(answer_more["report_id"], answer["report_id"]);

    let mut gap = corrected(&more, 150);
    gap["version"] = json!(4);
    let mut misremembered = corrected(&more, 150);
    misremembered["previous_minutes"] = json!(120);
    let mut borrowed = corrected(&more, 150);
    borrowed["idempotency_key"] = first["idempotency_key"].clone();
    for (body, expected) in [
        (gap, "version_conflict"),
        (misremembered, "version_conflict"),
        (borrowed, "idempotency_mismatch"),
    ] {
        let (status, refused) = world.report(&shop, &body).await;
        assert_eq!(status, StatusCode::CONFLICT, "{refused}");
        assert_eq!(code(&refused), expected);
    }

    // Back to where the first version stood, to the cent, and then to nothing.
    let less = corrected(&more, 120);
    world.accepted(&shop, &less).await;
    assert_eq!(
        world.stands(&sale).await,
        (120, 5_800, 290, "active".to_owned())
    );
    assert_eq!(world.balance(&seller).await, after_first);
    world.accepted(&shop, &corrected(&less, 0)).await;
    assert_eq!(world.stands(&sale).await, (0, 0, 0, "active".to_owned()));
    assert_eq!(world.balance(&seller).await, 0);
    assert_eq!(world.month_of(&shop.handle).await, 0);
}

/// A1's control: minutes that do not divide the price leave no cent behind. Ten hours at $29.00 in parts of 42
/// minutes round at every step, and the last part is what is left.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_parts_that_round_still_add_up_to_the_payment() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let (mut left, mut price, mut fee) = (600, 0, 0);
    for date in 1..=15 {
        let minutes = left.min(42);
        let report = day(&shop, &sale, &format!("2027-02-{date:02}"), minutes);
        let answer = world.accepted(&shop, &report).await;
        price += answer["slices"][0]["amount_minor"].as_i64().unwrap();
        fee += answer["slices"][0]["buyer_fee_minor"].as_i64().unwrap();
        left -= minutes;
    }
    assert_eq!((left, price, fee), (0, PRICE, BUYER_FEE));
    let booked = world.booked(&sale.capture_ref).await;
    assert_eq!(booked.values().sum::<i64>(), 0, "{booked:?}");
}

/// A8 and FR-008: a report that does not add up, or that draws on what is not this workspace's, is
/// refused before anything is written. A stranger's sale and one that never was answer alike.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a8_a_report_that_cannot_stand_writes_nothing() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let stranger = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let (theirs, _) = world.bought(&stranger.handle, &buyer).await;

    let good = day(&shop, &sale, "2027-01-04", 120);
    let with = |change: &dyn Fn(&mut Value)| {
        let mut body = good.clone();
        change(&mut body);
        body
    };
    let cases = [
        (
            with(&|body| body["drawn_from"][0]["slot_id"] = json!(theirs.id)),
            StatusCode::NOT_FOUND,
            "unknown_slot",
        ),
        (
            with(&|body| body["drawn_from"][0]["slot_id"] = json!("01NOSUCHSALE")),
            StatusCode::NOT_FOUND,
            "unknown_slot",
        ),
        (
            with(&|body| body["profile_handle"] = json!(stranger.handle)),
            StatusCode::NOT_FOUND,
            "unknown_profile",
        ),
        (
            with(&|body| body["workspace_id"] = json!(stranger.workspace)),
            StatusCode::NOT_FOUND,
            "unknown_workspace",
        ),
        (
            with(&|body| body["minutes"] = json!(126)),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_report",
        ),
        (
            with(&|body| {
                for at in [
                    "/minutes",
                    "/by_instance/0/minutes",
                    "/drawn_from/0/minutes",
                ] {
                    *body.pointer_mut(at).unwrap() = json!(121);
                }
            }),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_report",
        ),
        (
            with(&|body| body["by_instance"][0]["minutes"] = json!(60)),
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_report",
        ),
    ];
    for (body, expected_status, expected) in cases {
        let (status, refused) = world.report(&shop, &body).await;
        assert_eq!(
            (status, code(&refused)),
            (expected_status, expected),
            "{refused}"
        );
    }
    let (status, refused) = world
        .report(&shop, &with(&|body| body["buyer"] = json!("ana")))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");

    let written: i64 =
        sqlx::query_scalar("SELECT count(*) FROM p_auction.usage_report WHERE workspace_id = $1")
            .bind(&shop.workspace)
            .fetch_one(&world.pool)
            .await
            .expect("the reports");
    assert_eq!(written, 0);
    assert_eq!(world.stands(&sale).await.0, 0);

    // A provisional report is kept and pays nothing; the same minutes, final, pay.
    let provisional = with(&|body| body["status"] = json!("provisional"));
    let answer = world.accepted(&shop, &provisional).await;
    assert_eq!(answer["status"], "provisional_recorded");
    assert_eq!(world.stands(&sale).await.0, 0);
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 120))
        .await;
    assert_eq!(world.stands(&sale).await.0, 120);
}

/// FR-009: a provisional report sent again after a newer one is answered as it was the first time. It
/// does not become the day's newest word.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_provisional_report_sent_again_late_replaces_nothing() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let provisional = |minutes| {
        let mut body = day(&shop, &sale, "2027-01-04", minutes);
        body["status"] = json!("provisional");
        body
    };
    let (older, newer) = (provisional(120), provisional(240));
    let first = world.accepted(&shop, &older).await;
    world.accepted(&shop, &newer).await;
    assert_eq!(world.accepted(&shop, &older).await, first);
    let counted: Vec<i32> = sqlx::query_scalar(
        "SELECT minutes FROM p_auction.usage_report
          WHERE workspace_id = $1 AND status = 'provisional'",
    )
    .bind(&shop.workspace)
    .fetch_all(&world.pool)
    .await
    .expect("the reports");
    assert_eq!(counted, [240]);

    // Nor is it a conflict once the day is closed.
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 240))
        .await;
    assert_eq!(world.accepted(&shop, &older).await, first);
    assert_eq!(world.stands(&sale).await.0, 240);
}

/// A4: minutes beyond the pool are refused with what is left, and the same day is accepted once it says
/// which of them are beyond it. Those are written down and pay nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a4_minutes_beyond_the_pool_are_written_down_and_pay_nothing() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 570))
        .await;
    let before = world.stands(&sale).await;

    let too_many = day(&shop, &sale, "2027-01-05", 60);
    let (status, refused) = world.report(&shop, &too_many).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "pool_exhausted");
    assert!(refused.to_string().contains("30"), "{refused}");
    assert_eq!(world.stands(&sale).await, before);

    let mut split = too_many.clone();
    split["drawn_from"][0]["minutes"] = json!(30);
    split["overage_minutes"] = json!(30);
    let answer = world.accepted(&shop, &split).await;
    assert_eq!(answer["slices"][0]["minutes"], 30, "{answer}");
    assert_eq!(
        world.stands(&sale).await,
        (600, PRICE, BUYER_FEE, "closed".to_owned())
    );
}

/// A10: reports that arrive at the same moment never draw more than the pool holds. Eight days of two
/// hours are sent at once for ten hours: five are accepted, three are told what is left, and the five
/// are the whole payment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a10_reports_at_the_same_moment_never_draw_more_than_the_pool() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let (world, shop, sale) = (Arc::new(world), Arc::new(shop), Arc::new(sale));
    let mut sent = tokio::task::JoinSet::new();
    for date in 1..=8 {
        let (world, shop, sale) = (Arc::clone(&world), Arc::clone(&shop), Arc::clone(&sale));
        sent.spawn(async move {
            let report = day(&shop, &sale, &format!("2027-02-{date:02}"), 120);
            let (status, body) = world.report(&shop, &report).await;
            (status, code(&body).to_owned())
        });
    }
    let answers = sent.join_all().await;
    let accepted = answers
        .iter()
        .filter(|(status, _)| *status == StatusCode::ACCEPTED)
        .count();
    let refused = answers
        .iter()
        .filter(|(_, code)| code == "pool_exhausted")
        .count();
    assert_eq!((accepted, refused), (5, 3), "{answers:?}");
    assert_eq!(
        world.stands(&sale).await,
        (600, PRICE, BUYER_FEE, "closed".to_owned())
    );
}

/// FR-008's order: of two pools of one buyer, the one that expires first is used first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hours_that_expire_first_are_used_first() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (first, _) = world.bought(&shop.handle, &buyer).await;
    let (second, _) = world.bought(&shop.handle, &buyer).await;
    assert!(first.end_at < second.end_at, "{first:?} {second:?}");
    // The second one's start must have come for its hours to be usable at all.
    let (status, refused) = world
        .report(&shop, &day(&shop, &second, "2027-01-04", 60))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "draw_order");
    world
        .accepted(&shop, &day(&shop, &first, "2027-01-04", 600))
        .await;
    world
        .accepted(&shop, &day(&shop, &second, "2027-01-05", 60))
        .await;
}

/// A pool that cannot be drawn holds nobody up: one whose buyer reported a problem, one not paid for
/// yet, and one that counts another unit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hours_that_cannot_be_used_do_not_come_first() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (first, _) = world.bought(&shop.handle, &buyer).await;
    let (second, _) = world.bought(&shop.handle, &buyer).await;
    let released: String =
        sqlx::query_scalar("SELECT release_state FROM p_auction.slot WHERE id = $1")
            .bind(&first.id)
            .fetch_one(&world.pool)
            .await
            .expect("the first sale");
    let problem = "UPDATE p_auction.slot SET release_state = $2 WHERE id = $1";
    let payment = "UPDATE ever_now_rail_call SET state = $2
                    WHERE movement_key = (SELECT 'money.captured|auction:' || capture_ref
                                            FROM p_auction.slot WHERE id = $1)";
    let unit = "UPDATE p_auction.pool SET unit = $2 WHERE slot_id = $1";
    let states = [
        (problem, Some("disputed"), Some(released.as_str())),
        (payment, Some("in_flight"), Some("succeeded")),
        (unit, Some("team_minutes"), None),
    ];
    for (number, (statement, stopped, usable)) in states.into_iter().enumerate() {
        let set = async |value: Option<&str>| {
            let changed = sqlx::query(statement)
                .bind(&first.id)
                .bind(value)
                .execute(&world.pool)
                .await
                .expect("the first sale's state");
            assert_eq!(changed.rows_affected(), 1, "{statement}");
        };
        let report = day(&shop, &second, &format!("2027-01-0{}", number + 4), 60);
        let (_, refused) = world.report(&shop, &report).await;
        assert_eq!(code(&refused), "draw_order", "{refused}");
        set(stopped).await;
        world.accepted(&shop, &report).await;
        set(usable).await;
    }
    assert_eq!(world.stands(&second).await.0, 180);
    assert_eq!(world.stands(&first).await.0, 0);
}

/// A card can be declined after the sale was made. The hours are then nobody's: the buyer reads that
/// there was no sale, never that something went back to them, and the seller reads the same.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hours_whose_payment_was_declined_are_no_sale() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    sqlx::query(
        "UPDATE ever_now_rail_call SET state = 'declined'
          WHERE movement_key = 'money.captured|auction:' || $1",
    )
    .bind(&sale.capture_ref)
    .execute(&world.pool)
    .await
    .expect("the bank's answer");
    world.past_its_last_day(&sale).await;
    assert_eq!(world.run(engine::ENDED_JOB, &sale.capture_ref).await, 1);

    let read = world.usage(&sale, &buyer).await;
    assert_eq!(read["status"], "void", "{read}");
    assert_eq!(read["remaining_minutes"], 0, "{read}");
    assert_eq!(read["refunded_minor"], 0, "{read}");
    assert_eq!(read["money_back"]["state"], "unavailable", "{read}");
    let path = format!("/v1/seller-workspace/slots/{}", sale.id);
    let credential = Some(("authorization", format!("Bearer {}", shop.token)));
    let (_, sold) = world.send("GET", &path, credential, None).await;
    assert_eq!(sold["pool"]["status"], "void", "{sold}");
    assert_eq!(sold["pool"]["value_remaining_minor"], 0, "{sold}");
}

/// A seller who needs half an hour's notice sells hours that start in half an hour, so the next buyer's
/// would start in an hour. When the first buyer calls theirs off, that half hour goes back to the queue.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hours_called_off_before_they_start_give_their_place_back() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    sqlx::query("UPDATE p_auction.listing SET lead_offset_nanos = $2 WHERE seller = $1")
        .bind(&shop.handle)
        .bind(i64::try_from(Duration::minutes(30).whole_nanoseconds()).expect("half an hour"))
        .execute(&world.pool)
        .await
        .expect("half an hour's notice");
    let tail = async || -> OffsetDateTime {
        sqlx::query_scalar("SELECT queue_until FROM p_auction.listing WHERE seller = $1")
            .bind(&shop.handle)
            .fetch_one(&world.pool)
            .await
            .expect("the listing")
    };
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    assert!(sale.start_at > OffsetDateTime::now_utc() + Duration::minutes(25));
    assert_eq!(tail().await, sale.start_at);

    let path = format!("/v1/slots/{}/cancel", sale.id);
    let session = Some(("x-ever-now-session", buyer.clone()));
    let (status, answer) = world.send("POST", &path, session, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(tail().await <= OffsetDateTime::now_utc());
    let told = world
        .events(&format!("seller/{}", shop.handle), engine::SLOT_CANCELLED)
        .await;
    assert_eq!(told.len(), 1, "{told:?}");
    valid(engine::SLOT_CANCELLED, 2, &told[0]);
    assert_eq!(told[0]["pool_minutes"], 600);
}

/// Two accounts of one workspace sell to one buyer at the same moment: the second sale waits for the
/// first, and only one of them is the buyer's first purchase.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_pools_sold_at_once_are_not_both_the_first() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let racer = unique("racer");
    let (one, two) = (unique("slot"), unique("slot"));
    let mut tx = world.pool.begin().await.expect("a transaction");
    sold_pool(&mut tx, &shop, &sale, &one, &racer).await;
    let second = tokio::spawn({
        let (pool, racer, two) = (world.pool.clone(), racer.clone(), two.clone());
        let (shop, sale) = (shop.clone(), sale.clone());
        async move {
            let mut tx = pool.begin().await.expect("a transaction");
            sold_pool(&mut tx, &shop, &sale, &two, &racer).await;
            tx.commit().await.expect("the second sale");
        }
    });
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    tx.commit().await.expect("the first sale");
    second.await.expect("the second sale");
    let first_purchases: Vec<String> = sqlx::query_scalar(
        "SELECT slot_id FROM p_auction.pool WHERE slot_id = ANY($1) AND first_purchase",
    )
    .bind([&one, &two].map(String::as_str))
    .fetch_all(&world.pool)
    .await
    .expect("the pools");
    assert_eq!(first_purchases, [one]);
}

/// A sale like `sale`, to `buyer`, with its pool, in the caller's transaction.
async fn sold_pool(
    conn: &mut sqlx::PgConnection,
    shop: &Shop,
    sale: &Sale,
    slot_id: &str,
    buyer: &str,
) {
    sqlx::query(
        "INSERT INTO p_auction.slot
         SELECT (jsonb_populate_record(s, jsonb_build_object(
                     'id', $2::text, 'buyer', $3::text, 'capture_ref', $2::text,
                     'transfer_key', NULL))).*
           FROM p_auction.slot s WHERE s.id = $1",
    )
    .bind(&sale.id)
    .bind(slot_id)
    .bind(buyer)
    .execute(&mut *conn)
    .await
    .expect("a sale");
    let usd = |minor| Money::from_minor(minor, Currency::Usd);
    let pool = pool::NewPool {
        id: slot_id,
        slot_id,
        workspace_id: &shop.workspace,
        buyer,
        price: usd(HOUR * 10),
        buyer_fee: usd(1_450),
        unit: None,
        length: Duration::hours(10),
        starts_at: sale.start_at,
        expires_at: sale.end_at,
        trial: false,
    };
    pool::create(conn, &pool).await.expect("a pool");
}

// ── the payouts ──────────────────────────────────────────────────────────────

/// A3's control and FR-017: each part is sent a day and the seller's guard after its report, a correction of a
/// part that was sent already is kept back from the next one, and the payout says all of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a3_each_part_is_sent_in_its_turn_less_what_a_correction_took_back() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let workspace = format!("workspace/{}", shop.workspace);
    let first = day(&shop, &sale, "2027-01-04", 120);
    world.accepted(&shop, &first).await;
    let credited = -world.balance(&format!("seller:{}", shop.handle)).await;

    // Ahead of its time nothing leaves, and the job waits.
    assert_eq!(world.run(pool::TRANSFER_JOB, &sale.capture_ref).await, 0);
    assert!(world.events(&workspace, "payout.paid").await.is_empty());
    world
        .later(&sale, Duration::hours(24 + 72) + Duration::minutes(1))
        .await;
    assert_eq!(world.run(pool::TRANSFER_JOB, &sale.capture_ref).await, 1);
    world.dispatch_money(&sale.capture_ref).await;
    let payouts = world.events(&workspace, "payout.paid").await;
    assert_eq!(payouts.len(), 1, "{payouts:?}");
    valid("payout.paid", 1, &payouts[0]);
    assert!(lines_reconcile(&payouts[0]), "{}", payouts[0]);
    assert_eq!(payouts[0]["amount_minor"], credited);
    assert_eq!(payouts[0]["lines"][0]["kind"], "usage");
    assert_eq!(payouts[0]["lines"][0]["minutes"], 120);
    assert_eq!(payouts[0]["lines"][0]["slot_id"], sale.id.as_str());
    assert!(payouts[0]["lines"][0]["report_id"].is_string());

    // Eighteen minutes of that day were not worked: the next payout is smaller by what they paid.
    world.accepted(&shop, &corrected(&first, 102)).await;
    let next = day(&shop, &sale, "2027-01-05", 120);
    world.accepted(&shop, &next).await;
    let owed = -world.balance(&format!("seller:{}", shop.handle)).await;
    world
        .later(&sale, Duration::hours(24 + 72) + Duration::minutes(1))
        .await;
    assert_eq!(world.run(pool::TRANSFER_JOB, &sale.capture_ref).await, 1);
    world.dispatch_money(&sale.capture_ref).await;
    let payouts = world.events(&workspace, "payout.paid").await;
    assert_eq!(payouts.len(), 2, "{payouts:?}");
    valid("payout.paid", 1, &payouts[1]);
    assert!(lines_reconcile(&payouts[1]), "{}", payouts[1]);
    assert_eq!(payouts[1]["amount_minor"], owed);
    assert_eq!(payouts[1]["lines"][1]["kind"], "adjustment");
    assert!(payouts[1]["lines"][1]["amount_minor"].as_i64().unwrap() < 0);
    assert_eq!(world.balance(&format!("seller:{}", shop.handle)).await, 0);

    // The workspace's own list says the same of both.
    let (status, listed) = world
        .send(
            "GET",
            "/v1/seller-workspace/payouts",
            Some(("authorization", format!("Bearer {}", shop.token))),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    for (row, event) in listed["payouts"].as_array().unwrap().iter().zip(&payouts) {
        assert_eq!(row["amount_minor"], event["amount_minor"]);
        let lines = |list: &Value, name: &str| -> Vec<i64> {
            list.as_array()
                .unwrap()
                .iter()
                .map(|line| line[name].as_i64().unwrap())
                .collect()
        };
        assert_eq!(
            lines(&row["lines"], "net_minor"),
            lines(&event["lines"], "amount_minor")
        );
        assert_eq!(row["lines"][0]["report_id"], event["lines"][0]["report_id"]);
    }
}

/// A6: what nobody used by the last day is the seller's, in one part that no report caused, and the
/// whole is the payment. A report after that is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a6_hours_nobody_used_are_paid_to_the_seller_on_the_last_day() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 120))
        .await;

    // Before the last day the job finds nothing to do and waits for it.
    assert_eq!(world.run(pool::EXPIRE_JOB, &sale.id).await, 0);
    assert_eq!(world.stands(&sale).await.3, "active");
    world.past_its_last_day(&sale).await;
    assert_eq!(world.run(pool::EXPIRE_JOB, &sale.id).await, 1);
    let (drawn, price, fee, status) = world.stands(&sale).await;
    assert_eq!((drawn, price, fee), (120, PRICE, BUYER_FEE));
    assert_eq!(status, "expired");
    let unused: (Option<String>, i32, i64) = sqlx::query_as(
        "SELECT x.version_id, x.minutes, x.price_minor FROM p_auction.pool_slice x
           JOIN p_auction.pool p ON p.id = x.pool_id
          WHERE p.slot_id = $1 ORDER BY x.settled_at DESC LIMIT 1",
    )
    .bind(&sale.id)
    .fetch_one(&world.pool)
    .await
    .expect("the last part");
    assert_eq!(unused, (None, 480, PRICE - 5_800));
    let booked = world.booked(&sale.capture_ref).await;
    for (account, sum) in &booked {
        assert!(!account.starts_with("payable:") || *sum == 0, "{booked:?}");
    }

    let (status, refused) = world
        .report(&shop, &day(&shop, &sale, "2027-01-05", 60))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "pool_expired");
}

/// A9, its first half: a buyer who reports a problem stops everything that has not happened yet: reports, payouts and
/// the expiry. The seller's wallet shows the credited part as frozen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a9_a_reported_problem_stops_reports_payouts_and_the_expiry() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 120))
        .await;
    world.disputed(&sale).await;

    let (status, refused) = world
        .report(&shop, &day(&shop, &sale, "2027-01-05", 60))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "pool_frozen");
    world.later(&sale, Duration::days(5)).await;
    assert_eq!(world.run(pool::TRANSFER_JOB, &sale.capture_ref).await, 0);
    world.past_its_last_day(&sale).await;
    assert_eq!(world.run(pool::EXPIRE_JOB, &sale.id).await, 0);
    assert_eq!(
        world.stands(&sale).await,
        (120, 5_800, 290, "active".to_owned())
    );

    let mut conn = world.pool.acquire().await.expect("a connection");
    let waiting = ever_now_checkout::transfers::waiting_slices(&mut conn, &shop.handle)
        .await
        .expect("the parts");
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert!(waiting[0].disputed);
    assert_eq!(
        waiting[0].net_minor,
        -world.balance(&format!("seller:{}", shop.handle)).await
    );
}

/// A9, its second half: a problem staff dismiss lets the hours go on, and one they uphold on hours nobody
/// used returns the whole payment.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a9_staff_decide_a_reported_problem() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (ana, buyer) = world.person("ana").await;
    let (used, _) = world.bought(&shop.handle, &buyer).await;
    let first = day(&shop, &used, "2027-01-04", 120);
    world.accepted(&shop, &first).await;

    world.disputed(&used).await;
    world.decided(&used, false).await.expect("a dismissal");
    world
        .accepted(&shop, &day(&shop, &used, "2027-01-05", 480))
        .await;

    let (unused, _) = world.bought(&shop.handle, &buyer).await;
    world.disputed(&unused).await;
    world.decided(&unused, true).await.expect("a refund");
    assert_eq!(world.stands(&unused).await.3, "refunded");
    let booked = world.booked(&unused.capture_ref).await;
    assert!(!booked.contains_key(&format!("seller:{}", shop.handle)));
    assert_eq!(world.balance(&format!("payable:{}", ana.id)).await, 0);
    let (status, late) = world
        .report(&shop, &day(&shop, &unused, "2027-01-06", 60))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{late}");
    assert_eq!(code(&late), "pool_refunded");
}

/// A9 on hours that were used in part (FR-022): what the seller was sent stays sent, what was credited and
/// not sent comes back, and with the unused hours that is the buyer's refund. A buyer can report the
/// problem while the hours run, and not before they start.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a9_an_upheld_problem_returns_everything_that_was_not_sent() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let report_problem = async || {
        world
            .send(
                "POST",
                &format!("/v1/slots/{}/dispute", sale.id),
                Some(("x-ever-now-session", buyer.clone())),
                Some(json!({ "buyer": "me", "note": "Nobody has worked since Tuesday." })),
            )
            .await
    };
    world.earlier(&sale, Duration::hours(-5)).await;
    let (status, early) = report_problem().await;
    assert!(status.is_client_error(), "{status} {early}");
    world.earlier(&sale, Duration::hours(6)).await;

    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 120))
        .await;
    world
        .later(&sale, Duration::hours(24 + 72) + Duration::minutes(1))
        .await;
    assert_eq!(world.run(pool::TRANSFER_JOB, &sale.capture_ref).await, 1);
    world.dispatch_money(&sale.capture_ref).await;
    assert_eq!(world.balance(&format!("seller:{}", shop.handle)).await, 0);
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-05", 180))
        .await;

    let (status, body) = report_problem().await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let frozen = world.usage(&sale, &buyer).await;
    assert_eq!(frozen["status"], "frozen");
    assert_eq!(frozen["can_report"], false, "one answer is asked for once");
    world.decided(&sale, true).await.expect("a refund");
    world.dispatch_money(&sale.capture_ref).await;

    assert_eq!(
        world.stands(&sale).await,
        (120, 5_800, 290, "refunded".to_owned())
    );
    world.adds_up(&sale).await;
    assert_eq!(world.balance(&format!("seller:{}", shop.handle)).await, 0);
    let back = PRICE - 5_800 + BUYER_FEE - 290;
    let told = world.refunds_told(&shop).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["amount_minor"], back);
    assert_eq!(told[0]["reason"], "dispute_upheld");
    assert_eq!(told[0]["minutes_refunded"], 480);
    let topic = format!("seller/{}", shop.handle);
    let resolved = world.events(&topic, "escrow.resolved").await;
    assert_eq!(resolved.len(), 1, "{resolved:?}");
    valid("escrow.resolved", 2, &resolved[0]);
    assert_eq!(resolved[0]["refunded_minor"], back);
    assert_eq!(resolved[0]["charged_minor"], PRICE + BUYER_FEE);
    assert_eq!(resolved[0]["pool_minutes"], 600);
    let reported = world.events(&topic, engine::ESCROW_DISPUTED).await;
    assert_eq!(reported.len(), 1, "{reported:?}");
    valid(engine::ESCROW_DISPUTED, 2, &reported[0]);
    assert_eq!(reported[0]["pool_minutes"], 600);

    // Once every hour was used and sent there is nothing left to return, and it says so.
    let (spent, _) = world.bought(&shop.handle, &buyer).await;
    world
        .accepted(&shop, &day(&shop, &spent, "2027-01-06", 600))
        .await;
    world
        .later(&spent, Duration::hours(24 + 72) + Duration::minutes(1))
        .await;
    assert_eq!(world.run(pool::TRANSFER_JOB, &spent.capture_ref).await, 1);
    world.disputed(&spent).await;
    let refused = world.decided(&spent, true).await.expect_err("a refusal");
    assert!(refused.contains("sent to the seller already"), "{refused}");
    world.adds_up(&spent).await;
}

// ── the money-back ───────────────────────────────────────────────────────────

/// A5 and SC-004: a buyer's first purchase is twenty hours, eleven were used, and they ask for the rest.
/// An hour later nine hours and their share of the fee go back, to the cent, and the purchase ends. The
/// control is their second purchase, which the money-back does not cover.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a5_the_unused_hours_of_a_first_purchase_go_back() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought_hours(&shop.handle, &buyer, 20).await;
    world.earlier(&sale, Duration::hours(2)).await;
    for (date, minutes) in [("2027-01-04", 360), ("2027-01-05", 300)] {
        world
            .accepted(&shop, &day(&shop, &sale, date, minutes))
            .await;
    }
    let before = world.usage(&sale, &buyer).await;
    assert_eq!(before["money_back"]["state"], "available", "{before}");
    assert_eq!(before["remaining_minutes"], 540);
    assert_eq!(before["seller"], shop.handle.as_str());
    assert_eq!(before["can_report"], true, "while the hours are used");

    let (status, asked) = world.ask(&sale, &buyer).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{asked}");
    assert_eq!(asked["unused_minutes"], 540);
    assert_eq!(world.ask(&sale, &buyer).await.1, asked, "asked once");
    // The seller's last report has an hour to arrive.
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &sale.id).await, 0);
    let waiting = world.usage(&sale, &buyer).await;
    assert_eq!(waiting["money_back"]["state"], "asked", "{waiting}");
    assert_eq!(waiting["money_back"]["decided_by"], asked["decided_by"]);
    world.waited(&sale, Duration::hours(1)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &sale.id).await, 1);
    world.dispatch_money(&sale.capture_ref).await;

    assert_eq!(
        world.stands(&sale).await,
        (660, 31_900, 1_595, "refunded".to_owned())
    );
    world.adds_up(&sale).await;
    let told = world.refunds_told(&shop).await;
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["amount_minor"], 26_100 + 1_305);
    assert_eq!(told[0]["reason"], "money_back");
    assert_eq!(told[0]["minutes_refunded"], 540);
    let after = world.usage(&sale, &buyer).await;
    assert_eq!(after["remaining_minutes"], 0, "{after}");
    assert_eq!(after["refunded_minutes"], 540);
    assert_eq!(after["refunded_minor"], 26_100 + 1_305);
    assert_eq!(after["money_back"]["state"], "returned");
    assert_eq!(after["can_report"], false, "the purchase has ended");
    assert_eq!(after["days"][0]["billing_day"], "2027-01-05");
    assert_eq!(after["days"][0]["minutes"], 300);
    assert_eq!(
        after["days"][1]["work_summary"],
        "Moved the billing worker to the new queue."
    );

    // The sale is over: its end is announced, nothing more is drawn from it or given back, and its last
    // day finds nothing to pay.
    assert_eq!(world.run(engine::ENDED_JOB, &sale.capture_ref).await, 1);
    let topic = format!("seller/{}", shop.handle);
    assert_eq!(world.events(&topic, engine::SLOT_ENDED).await.len(), 1);
    let (status, late) = world
        .report(&shop, &day(&shop, &sale, "2027-01-06", 60))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{late}");
    assert_eq!(code(&late), "pool_refunded");
    assert_eq!(code(&world.ask(&sale, &buyer).await.1), "pool_refunded");
    world.past_its_last_day(&sale).await;
    assert_eq!(world.run(pool::EXPIRE_JOB, &sale.id).await, 1);
    world.adds_up(&sale).await;

    let (second, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&second, Duration::hours(2)).await;
    let (status, refused) = world.ask(&second, &buyer).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "not_covered");
    assert!(refused.to_string().contains(pool::MONEY_BACK_RULE));
}

/// A report that names the purchase answers the request at once: it is what the hour was waited for. The
/// hours it reports are used, and the rest goes back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a5_the_next_report_answers_a_request_at_once() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&sale, Duration::hours(2)).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 120))
        .await;
    assert_eq!(world.ask(&sale, &buyer).await.0, StatusCode::ACCEPTED);
    assert_eq!(world.answers_due(&sale).await, 0);
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-05", 60))
        .await;
    assert_eq!(world.answers_due(&sale).await, 1);
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &sale.id).await, 1);
    world.dispatch_money(&sale.capture_ref).await;
    assert_eq!(
        world.stands(&sale).await,
        (180, 8_700, 435, "refunded".to_owned())
    );
    assert_eq!(world.refunds_told(&shop).await[0]["minutes_refunded"], 420);
    world.adds_up(&sale).await;
}

/// Minutes of a day the seller has not closed are neither used nor unused: they stay when the rest goes
/// back. The day's final report takes what it used, and what it leaves goes back too; a day that is never
/// closed goes back whole two days later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a5_a_day_that_is_not_closed_keeps_its_minutes_for_two_days() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let open_day = |sale: &Sale| {
        let mut report = day(&shop, sale, "2027-01-05", 120);
        report["status"] = json!("provisional");
        report
    };

    let (_, ana) = world.person("ana").await;
    let (closed, _) = world.bought(&shop.handle, &ana).await;
    world.earlier(&closed, Duration::hours(2)).await;
    world
        .accepted(&shop, &day(&shop, &closed, "2027-01-04", 120))
        .await;
    world.accepted(&shop, &open_day(&closed)).await;
    assert_eq!(world.ask(&closed, &ana).await.0, StatusCode::ACCEPTED);
    world.waited(&closed, Duration::hours(1)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &closed.id).await, 1);
    let partly = world.usage(&closed, &ana).await;
    assert_eq!(partly["refunded_minutes"], 360, "{partly}");
    assert_eq!(partly["remaining_minutes"], 120);
    assert_eq!(partly["status"], "active");
    assert!(partly["money_back"]["kept_until"].is_string(), "{partly}");
    // Its last day waits for the answer too.
    world.past_its_last_day(&closed).await;
    assert_eq!(world.run(pool::EXPIRE_JOB, &closed.id).await, 0);
    world.earlier(&closed, Duration::days(-91)).await;
    world
        .accepted(&shop, &day(&shop, &closed, "2027-01-05", 90))
        .await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &closed.id).await, 1);
    world.dispatch_money(&closed.capture_ref).await;
    assert_eq!(
        world.stands(&closed).await,
        (210, 10_150, 507, "refunded".to_owned())
    );
    world.adds_up(&closed).await;
    let told = world.refunds_told(&shop).await;
    let minutes: Vec<i64> = told
        .iter()
        .map(|body| body["minutes_refunded"].as_i64().unwrap())
        .collect();
    assert_eq!(minutes, [360, 30], "{told:?}");

    let (_, ben) = world.person("ben").await;
    let (open, _) = world.bought(&shop.handle, &ben).await;
    world.earlier(&open, Duration::hours(2)).await;
    let mut report = open_day(&open);
    report["engagement_ref"] = json!(unique("engagement"));
    world.accepted(&shop, &report).await;
    assert_eq!(world.ask(&open, &ben).await.0, StatusCode::ACCEPTED);
    world.waited(&open, Duration::hours(1)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &open.id).await, 1);
    assert_eq!(world.usage(&open, &ben).await["refunded_minutes"], 480);
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &open.id).await, 0);
    world.waited(&open, Duration::days(2)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &open.id).await, 1);
    world.dispatch_money(&open.capture_ref).await;
    assert_eq!(world.stands(&open).await, (0, 0, 0, "refunded".to_owned()));
    world.adds_up(&open).await;
}

/// The minutes kept for a day that is never closed go back with no payment when they are worth less than
/// a cent: the rail sends no zero.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a5_minutes_worth_less_than_a_cent_go_back_without_a_payment() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let five_cents_an_hour = Pricing {
        mode: ListingMode::FixedPrice,
        list_price: Some(Money::from_minor(5, Currency::Usd)),
        offers: vec![HourOffer {
            hours: 100,
            discount_bps: 0,
        }],
        billing_mode: None,
    };
    let mut conn = world.pool.acquire().await.expect("a connection");
    listings::set_pricing(&mut conn, &shop.handle, &five_cents_an_hour)
        .await
        .expect("a price");
    drop(conn);
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought_hours(&shop.handle, &buyer, 100).await;
    world.earlier(&sale, Duration::hours(2)).await;
    let mut report = day(&shop, &sale, "2027-01-05", 6);
    report["status"] = json!("provisional");
    world.accepted(&shop, &report).await;
    assert_eq!(world.ask(&sale, &buyer).await.0, StatusCode::ACCEPTED);
    world.waited(&sale, Duration::hours(1)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &sale.id).await, 1);
    world.waited(&sale, Duration::days(2)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &sale.id).await, 1);
    world.dispatch_money(&sale.capture_ref).await;

    assert_eq!(world.stands(&sale).await, (0, 0, 0, "refunded".to_owned()));
    assert_eq!(world.usage(&sale, &buyer).await["refunded_minutes"], 6_000);
    let told = world.refunds_told(&shop).await;
    let minutes: Vec<_> = told.iter().map(|body| &body["minutes_refunded"]).collect();
    assert_eq!(minutes, [5_994], "{told:?}");
    world.adds_up(&sale).await;
}

/// Minutes that went back are not left to use: a day that takes the rest of a purchase goes on with the
/// next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a5_minutes_that_went_back_are_not_drawn_first() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (first, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&first, Duration::hours(2)).await;
    let mut early = day(&shop, &first, "2027-01-05", 120);
    early["status"] = json!("provisional");
    world.accepted(&shop, &early).await;
    assert_eq!(world.ask(&first, &buyer).await.0, StatusCode::ACCEPTED);
    world.waited(&first, Duration::hours(1)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &first.id).await, 1);

    let (second, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&second, Duration::hours(1)).await;
    let mut report = day(&shop, &first, "2027-01-05", 180);
    report["drawn_from"] = json!([
        { "slot_id": first.id, "minutes": 120 },
        { "slot_id": second.id, "minutes": 60 },
    ]);
    world.accepted(&shop, &report).await;
    assert_eq!(world.stands(&first).await.0, 120);
    assert_eq!(world.stands(&second).await.0, 60);
}

/// What the money-back does not cover, each refused in words with nothing changed, and a purchase nobody
/// has used yet, which is cancelled whole instead (FR-021).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a5_what_the_money_back_does_not_cover() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, ana) = world.person("ana").await;
    let (_, ben) = world.person("ben").await;
    let (sale, _) = world.bought(&shop.handle, &ana).await;

    // Somebody else's purchase answers as one that does not exist does.
    let (status, theirs) = world.ask(&sale, &ben).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{theirs}");
    let nowhere = Sale {
        id: "01K0NOSUCHSALE".to_owned(),
        ..sale.clone()
    };
    assert_eq!(world.ask(&nowhere, &ben).await, (status, theirs));

    let refused = async |sale: &Sale, buyer: &str| -> String {
        let (status, body) = world.ask(sale, buyer).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        code(&body).to_owned()
    };
    world.earlier(&sale, Duration::hours(-5)).await;
    assert_eq!(refused(&sale, &ana).await, "cancel_instead");
    let (status, body) = world
        .send(
            "POST",
            &format!("/v1/slots/{}/cancel", sale.id),
            Some(("x-ever-now-session", ana.clone())),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    world.dispatch_money(&sale.capture_ref).await;
    world.adds_up(&sale).await;
    let told = world.refunds_told(&shop).await;
    assert_eq!(told[0]["reason"], "cancellation");
    assert_eq!(told[0]["minutes_refunded"], 600);
    assert_eq!(told[0]["amount_minor"], PRICE + BUYER_FEE);
    assert_eq!(refused(&sale, &ana).await, "pool_refunded");

    // FR-006: a refunded purchase was the first one all the same.
    let (second, _) = world.bought(&shop.handle, &ana).await;
    world.earlier(&second, Duration::hours(2)).await;
    assert_eq!(refused(&second, &ana).await, "not_covered");

    // Somebody else's first purchase is covered until its thirtieth day.
    let (next, _) = world.bought(&shop.handle, &ben).await;
    world.earlier(&next, Duration::hours(2)).await;
    world.disputed(&next).await;
    assert_eq!(refused(&next, &ben).await, "pool_frozen");
    world.decided(&next, false).await.expect("a dismissal");
    let usage = world.usage(&next, &ben).await;
    assert_eq!(usage["money_back"]["state"], "available", "{usage}");
    sqlx::query(
        "UPDATE p_auction.pool SET created_at = created_at - INTERVAL '31 days' WHERE slot_id = $1",
    )
    .bind(&next.id)
    .execute(&world.pool)
    .await
    .expect("a month passes");
    assert_eq!(refused(&next, &ben).await, "not_covered");
    world
        .accepted(&shop, &day(&shop, &next, "2027-01-04", 600))
        .await;
    assert_eq!(refused(&next, &ben).await, "nothing_unused");

    world.list(&shop.handle, pool::Settlement::Block).await;
    let (block, _) = world.bought(&shop.handle, &ana).await;
    assert_eq!(refused(&block, &ana).await, "not_a_pool");
    assert_eq!(world.refunds_told(&shop).await.len(), 1);
}

/// A request decided while reports arrive counts every minute once: whatever order they land in, what was
/// used and what went back are the purchase.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a5_a_report_and_the_answer_at_the_same_moment_share_no_minute() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&sale, Duration::hours(2)).await;
    assert_eq!(world.ask(&sale, &buyer).await.0, StatusCode::ACCEPTED);
    world.waited(&sale, Duration::hours(1)).await;
    let reports: Vec<Value> = ["2027-01-04", "2027-01-05", "2027-01-06"]
        .map(|date| day(&shop, &sale, date, 120))
        .to_vec();
    let (first, second, third, _) = tokio::join!(
        world.report(&shop, &reports[0]),
        world.report(&shop, &reports[1]),
        world.report(&shop, &reports[2]),
        world.run(pool::MONEY_BACK_JOB, &sale.id),
    );
    let used: i32 = [first, second, third]
        .iter()
        .map(|(status, body)| {
            if *status == StatusCode::ACCEPTED {
                120
            } else {
                assert_eq!(code(body), "pool_refunded", "{body}");
                0
            }
        })
        .sum();
    let (drawn, _, _, status) = world.stands(&sale).await;
    assert_eq!((drawn, status.as_str()), (used, "refunded"));
    world.dispatch_money(&sale.capture_ref).await;
    world.adds_up(&sale).await;
}

/// FR-024: the workspace reads a sale's whole story, and every version it sent in the order it was taken,
/// a page at a time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_workspace_reads_back_its_pool_and_its_reports() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&sale, Duration::hours(2)).await;
    let first = day(&shop, &sale, "2027-01-04", 120);
    world.accepted(&shop, &first).await;
    world.accepted(&shop, &corrected(&first, 90)).await;
    let mut early = day(&shop, &sale, "2027-01-05", 30);
    early["status"] = json!("provisional");
    world.accepted(&shop, &early).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-05", 60))
        .await;
    assert_eq!(world.ask(&sale, &buyer).await.0, StatusCode::ACCEPTED);
    world.waited(&sale, Duration::hours(1)).await;
    world.run(pool::MONEY_BACK_JOB, &sale.id).await;

    let read = async |path: String| -> Value {
        let (status, body) = world
            .send(
                "GET",
                &path,
                Some(("authorization", format!("Bearer {}", shop.token))),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    };
    let body = read(format!("/v1/seller-workspace/slots/{}", sale.id)).await;
    let pool = &body["slot"]["pool"];
    let pool = if pool.is_null() { &body["pool"] } else { pool };
    assert_eq!(pool["used_minutes"], 150, "{body}");
    assert_eq!(pool["refunded_minutes"], 450);
    let rows = |name: &str| pool[name].as_array().expect(name).len();
    assert_eq!(rows("reports"), 3);
    assert_eq!(rows("slices"), 2);
    assert_eq!(rows("reversals"), 1);
    assert_eq!(pool["reversals"][0]["minutes"], 30);
    assert_eq!(pool["refunds"][0]["reason"], "money_back");

    let mut since = String::new();
    let mut seen = Vec::new();
    loop {
        let page = read(format!(
            "/v1/seller-workspace/usage-reports?limit=2&since={since}"
        ))
        .await;
        let reports = page["usage_reports"].as_array().expect("a page").clone();
        seen.extend(reports.iter().map(|report| {
            (
                report["billing_day"].as_str().unwrap().to_owned(),
                report["version"].as_i64().unwrap(),
                report["drawn_from"][0]["minutes"].as_i64().unwrap(),
            )
        }));
        let Some(next) = page["next_since"].as_str() else {
            break;
        };
        next.clone_into(&mut since);
    }
    let expected = [
        ("2027-01-04", 1, 120),
        ("2027-01-04", 2, 90),
        ("2027-01-05", 1, 60),
    ];
    assert_eq!(
        seen,
        expected.map(|(date, version, minutes)| (date.to_owned(), version, minutes))
    );
}

/// A7 and FR-026: the seller's hours are the hours used, never the ninety days they can be used in.
/// The control is a block: its hour counts when it is sold.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a7_the_boards_count_the_hours_used() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    let sellers = [shop.handle.clone()];
    let mut conn = world.pool.acquire().await.expect("a connection");
    let sold = async |conn: &mut sqlx::PgConnection| -> i64 {
        listings::seller_hours_by_buyer(conn, &sellers)
            .await
            .expect("hours")
            .get(&shop.handle)
            .map_or(0, |buyers| buyers.iter().map(|(_, seconds)| seconds).sum())
    };
    assert_eq!(sold(&mut conn).await, 0, "nothing was used yet");
    let first = day(&shop, &sale, "2027-01-04", 120);
    world.accepted(&shop, &first).await;
    assert_eq!(sold(&mut conn).await, 120 * 60);
    world.accepted(&shop, &corrected(&first, 90)).await;
    assert_eq!(sold(&mut conn).await, 90 * 60);

    world.list(&shop.handle, pool::Settlement::Block).await;
    world.bought(&shop.handle, &buyer).await;
    assert_eq!(
        sold(&mut conn).await,
        90 * 60 + 600 * 60,
        "a block counts whole"
    );
}

// ── a trial ──────────────────────────────────────────────────────────────────

/// Spec 040 A7, SC-005: a trial from an account that sells hours is four hours to use within thirty
/// days. Reports draw them and the minute after the last is refused, the seller is paid the fee and
/// nothing else, and the buyer's first purchase afterwards still is their first. The control is that
/// purchase: its minutes are paid out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trial_is_hours_that_pay_nobody_a_second_time() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let id = world.approved_trial(&shop, &buyer).await;
    let sale = world.paid_trial(&shop, &buyer, &id).await;
    let seller = format!("seller:{}", shop.handle);
    let topic = format!("seller/{}", shop.handle);

    assert_eq!(sale.end_at - sale.start_at, Duration::days(30));
    assert_eq!(world.stands(&sale).await, (0, 0, 0, "active".to_owned()));
    assert_eq!(world.balance(&seller).await, -TRIAL_FEE);
    let won = world.events(&topic, engine::SLOT_WON).await;
    valid(engine::SLOT_WON, 2, &won[0]);
    assert_eq!(won[0]["sale_type"], "trial");
    assert_eq!(won[0]["settlement"], "pool");
    assert_eq!(won[0]["pool_minutes"], 240);
    assert_eq!(won[0]["block_hours"], 4);
    assert_eq!(won[0]["trial_application_id"], id.as_str());

    world.earlier(&sale, Duration::hours(1)).await;
    let first = day(&shop, &sale, "2027-01-04", 120);
    let answer = world.accepted(&shop, &first).await;
    assert_eq!(answer["pools"][0]["drawn_minutes"], 120, "{answer}");
    assert_eq!(answer["slices"], json!([]), "{answer}");
    let held = world.usage(&sale, &buyer).await;
    assert_eq!(held["trial"], true, "{held}");
    assert_eq!(held["remaining_minutes"], 120, "{held}");
    assert_eq!(held["can_report"], false, "{held}");
    assert_eq!(held["money_back"]["state"], "unavailable", "{held}");
    let (_, kept) = world.ask(&sale, &buyer).await;
    assert_eq!(code(&kept), "not_covered", "{kept}");

    let (_, sent) = world
        .send(
            "GET",
            "/v1/my/trial-applications",
            Some(("x-ever-now-session", buyer.clone())),
            None,
        )
        .await;
    let mine = &sent["applications"][0];
    assert_eq!(mine["valid_days"], 30, "{sent}");
    assert_eq!(mine["pool"]["used_minutes"], 120, "{sent}");
    assert_eq!(mine["pool"]["slot_id"], sale.id.as_str(), "{sent}");
    let received = world.trials_received(&shop).await;
    assert_eq!(received["pool"]["remaining_minutes"], 120, "{received}");
    assert!(
        received["pool"].get("money_back").is_none(),
        "the seller is told what the applicant can ask for: {received}"
    );

    let too_many = day(&shop, &sale, "2027-01-05", 126);
    let (status, refused) = world.report(&shop, &too_many).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(code(&refused), "pool_exhausted");
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-05", 120))
        .await;
    assert_eq!(world.stands(&sale).await, (240, 0, 0, "closed".to_owned()));
    assert_eq!(world.balance(&seller).await, -TRIAL_FEE);

    // Its hours are on the boards once, whichever way they are read.
    let mut conn = world.pool.acquire().await.expect("a connection");
    let sellers = [shop.handle.clone()];
    let lifetime = listings::seller_hours_by_buyer(&mut conn, &sellers)
        .await
        .expect("hours");
    assert_eq!(lifetime[&shop.handle][0].1, 240 * 60);
    let by_day = listings::hours_by_buyer_settled_in(&mut conn, None, None)
        .await
        .expect("hours");
    assert_eq!(by_day[&shop.handle][0].1, 240 * 60);

    // The last minute ends it, weeks before its last day.
    world.run(engine::ENDED_JOB, &sale.capture_ref).await;
    assert_eq!(world.application(&id).await, "ended");
    let ended = world.events(&topic, engine::SLOT_ENDED).await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    valid("time.slot_ended", 2, &ended[0]);

    // The fee is sent like any trial's, once its guard has passed.
    world.earlier(&sale, Duration::days(4)).await;
    world.run(engine::TRANSFER_JOB, &sale.capture_ref).await;
    let sent: Option<String> =
        sqlx::query_scalar("SELECT transfer_key FROM p_auction.slot WHERE id = $1")
            .bind(&sale.id)
            .fetch_one(&world.pool)
            .await
            .expect("the sale");
    assert!(sent.is_some(), "the fee was not sent");

    let (bought, _) = world.bought(&shop.handle, &buyer).await;
    let hours = world.usage(&bought, &buyer).await;
    assert_eq!(hours["trial"], false, "{hours}");
    assert_eq!(hours["money_back"]["state"], "available", "{hours}");
    let paid = world
        .accepted(&shop, &day(&shop, &bought, "2027-01-06", 120))
        .await;
    assert_eq!(paid["slices"][0]["amount_minor"], 5_800, "{paid}");
}

/// Spec 040 SC-005: what is left of a trial on its last day expires, and nobody is paid for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_is_left_of_a_trial_expires_without_a_payment() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let id = world.approved_trial(&shop, &buyer).await;
    let sale = world.paid_trial(&shop, &buyer, &id).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 60))
        .await;
    world.earlier(&sale, Duration::days(31)).await;
    let (_, late) = world
        .report(&shop, &day(&shop, &sale, "2027-01-05", 60))
        .await;
    assert_eq!(code(&late), "pool_expired", "{late}");
    world.run(pool::EXPIRE_JOB, &sale.id).await;
    assert_eq!(world.stands(&sale).await, (60, 0, 0, "expired".to_owned()));
    let seller = format!("seller:{}", shop.handle);
    assert_eq!(world.balance(&seller).await, -TRIAL_FEE);
}

/// Spec 040 FR-016: the seller can call a trial off until it starts or its first minute is used, and
/// the whole fee goes back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trial_of_hours_is_cancelled_only_while_none_is_used() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let (_, buyer) = world.person("ana").await;
    let id = world.approved_trial(&shop, &buyer).await;
    let sale = world.paid_trial(&shop, &buyer, &id).await;
    world.earlier(&sale, -Duration::days(2)).await;
    // Until it starts, the fee is the seller's and is not theirs to take out yet.
    let mut conn = world.pool.acquire().await.expect("a connection");
    let now = OffsetDateTime::now_utc();
    let waiting = listings::trials_starting_after(&mut conn, &shop.handle, now)
        .await
        .expect("trials");
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].fee.minor(), TRIAL_FEE);

    let first = day(&shop, &sale, "2027-01-04", 60);
    world.accepted(&shop, &first).await;
    let (status, refused) = world.decide_trial(&shop, &id, "cancel", json!({})).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(code(&refused), "not_cancellable");

    world.accepted(&shop, &corrected(&first, 0)).await;
    let (status, body) = world.decide_trial(&shop, &id, "cancel", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(world.stands(&sale).await, (0, 0, 0, "refunded".to_owned()));
    let read = world.usage(&sale, &buyer).await;
    assert_eq!(read["remaining_minutes"], 0, "{read}");
    let seller = format!("seller:{}", shop.handle);
    assert_eq!(world.balance(&seller).await, 0);
    let (_, late) = world.report(&shop, &corrected(&first, 60)).await;
    assert_ne!(late["status"], "accepted", "{late}");
}

/// An applicant gets what the seller approved, whatever the seller sells by the time it is paid for:
/// hours stay hours, and one block stays one block.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trial_keeps_the_shape_it_was_approved_in() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let hours = pool::Settlement::Pool { validity_days: 90 };
    let (_, ana) = world.person("ana").await;
    let id = world.approved_trial(&shop, &ana).await;
    world.list(&shop.handle, pool::Settlement::Block).await;
    let sale = world.paid_trial(&shop, &ana, &id).await;
    assert_eq!(sale.end_at - sale.start_at, Duration::days(30));

    let (_, lee) = world.person("lee").await;
    let id = world.approved_trial(&shop, &lee).await;
    world.list(&shop.handle, hours).await;
    let sale = world.paid_trial(&shop, &lee, &id).await;
    assert_eq!(sale.end_at - sale.start_at, Duration::hours(4));
    let received = world.trials_received(&shop).await;
    assert_eq!(received["status"], "paid", "{received}");
    assert_eq!(received["pool"], Value::Null, "{received}");
}

// ── the seller's own time tracking ───────────────────────────────────────────

const EMPLOYEE: &str = "00000000-0000-4000-8000-0000000000e9";

/// The seller's Gauzy, a fake one on this machine, connected to their workspace with the instance
/// that [`day`] reports matched to one employee.
struct Books {
    gauzy: FakeGauzy,
    connection: Connection,
    writer: Context,
}

impl World {
    async fn books(&self, shop: &Shop) -> Books {
        let gauzy = FakeGauzy::start(FakeConfig::with_employees(&[EMPLOYEE]))
            .await
            .expect("a fake Gauzy");
        // base64 of 32 bytes of 0x2a.
        let key = || {
            CredentialKey::from_base64("KioqKioqKioqKioqKioqKioqKioqKioqKioqKioqKio=")
                .expect("a key")
        };
        let settings = Settings::new(Some(Keys::single(key())), Reach::WITH_LOOPBACK)
            .expect("the connector's settings");
        let mut conn = self.pool.acquire().await.expect("a connection");
        let connection = gauzy_connect(
            &mut conn,
            Some(&key()),
            &settings.transport,
            &Owner::Workspace(shop.workspace.clone()),
            &ConnectRequest {
                api_url: gauzy.url().to_owned(),
                tenant_id: gauzy.tenant_id(),
                organization_id: gauzy.organization_id(),
                default_project_id: None,
                refresh_token: Secret::new(gauzy.refresh_token().expect("a token")),
            },
            &shop.handle,
        )
        .await
        .expect("the fake Gauzy answers")
        .connection;
        put_mapping(
            &mut conn,
            &connection.id,
            &Mapping {
                worker_kind: WorkerKind::Instance,
                worker_ref: "instance-1".to_owned(),
                employee_id: EMPLOYEE.to_owned(),
                project_id: None,
            },
        )
        .await
        .expect("a mapping");
        let writer = Context::new(settings.keys.expect("a key"), settings.transport);
        Books {
            gauzy,
            connection,
            writer,
        }
    }

    /// One tick of the connector, months after the last sale here ended: nothing is held any more.
    async fn written(&self, books: &Books) -> WriteReport {
        let now = OffsetDateTime::now_utc() + Duration::days(200);
        let mut conn = self.pool.acquire().await.expect("a connection");
        intake_pass(&mut conn, &AuctionSlots, 100_000)
            .await
            .expect("the intake");
        hold_pass(
            &mut conn,
            &AuctionSlots,
            now,
            Some(&books.connection.id),
            1_000,
        )
        .await
        .expect("the holds");
        drop(conn);
        write_pass(
            &self.pool,
            &books.writer,
            now,
            Some(&[books.connection.id.as_str()]),
        )
        .await
        .expect("the writes")
    }
}

impl Books {
    /// The day and the minutes of every log that stands, by day.
    fn minutes(&self) -> Vec<(String, i64)> {
        let mut logs: Vec<(String, i64)> = self
            .gauzy
            .live_logs()
            .iter()
            .map(|log| (log.started_at.date().to_string(), log.minutes()))
            .collect();
        logs.sort();
        logs
    }
}

/// Spec 041 FR-005 and FR-006 on a real sale: each reported day is one log of the worker who gave it,
/// a correction changes that log, and a day corrected to nothing leaves none. The weeks the hours can
/// be used in are never a log, and the hours that go back to the buyer take none of the used ones with
/// them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reported_hours_reach_the_sellers_gauzy_as_they_were_used() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let books = world.books(&shop).await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&sale, Duration::hours(2)).await;

    let monday = day(&shop, &sale, "2027-01-04", 120);
    let tuesday = day(&shop, &sale, "2027-01-05", 90);
    world.accepted(&shop, &monday).await;
    world.accepted(&shop, &tuesday).await;
    assert_eq!(world.written(&books).await.created, 2);
    let on = |day: &str, minutes: i64| (day.to_owned(), minutes);
    assert_eq!(
        books.minutes(),
        [on("2027-01-04", 120), on("2027-01-05", 90)]
    );
    for log in books.gauzy.live_logs() {
        assert_eq!(log.employee_id, EMPLOYEE);
        assert_eq!(log.reason, "Moved the billing worker to the new queue.");
        assert!(!log.description.contains("ana"), "{}", log.description);
    }

    world.accepted(&shop, &corrected(&monday, 60)).await;
    world.accepted(&shop, &corrected(&tuesday, 0)).await;
    let changed = world.written(&books).await;
    assert_eq!((changed.created, changed.deleted), (0, 1), "{changed:?}");
    assert_eq!(books.minutes(), [on("2027-01-04", 60)]);

    // The buyer takes the nine hours they did not use back, and the sale ends.
    assert_eq!(world.ask(&sale, &buyer).await.0, StatusCode::ACCEPTED);
    world.waited(&sale, Duration::hours(1)).await;
    assert_eq!(world.run(pool::MONEY_BACK_JOB, &sale.id).await, 1);
    world.dispatch_money(&sale.capture_ref).await;
    assert_eq!(world.run(engine::ENDED_JOB, &sale.capture_ref).await, 1);
    assert!(world.written(&books).await.is_idle());
    assert_eq!(books.minutes(), [on("2027-01-04", 60)]);
}

/// A problem decided for the buyer returns the money and not the work: spec 041 keeps the log of minutes
/// that were drawn from a pool refunded later.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hours_used_before_a_refund_stay_in_the_sellers_gauzy() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let books = world.books(&shop).await;
    let (_, buyer) = world.person("ana").await;
    let (sale, _) = world.bought(&shop.handle, &buyer).await;
    world.earlier(&sale, Duration::hours(2)).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 120))
        .await;
    assert_eq!(world.written(&books).await.created, 1);

    world.disputed(&sale).await;
    world.decided(&sale, true).await.expect("a refund");
    let topic = format!("seller/{}", shop.handle);
    let resolved = world.events(&topic, "escrow.resolved").await;
    assert_eq!(resolved.len(), 1, "{resolved:?}");
    assert_eq!(resolved[0]["outcome"], "refunded");
    assert!(world.written(&books).await.is_idle());
    assert_eq!(books.minutes(), [("2027-01-04".to_owned(), 120)]);
}

/// A trial's hours are worked like any other, so they are in the seller's time tracking too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trials_hours_reach_the_sellers_gauzy_too() {
    let Some(world) = world().await else { return };
    let shop = world.shop().await;
    let books = world.books(&shop).await;
    let (_, buyer) = world.person("ana").await;
    let id = world.approved_trial(&shop, &buyer).await;
    let sale = world.paid_trial(&shop, &buyer, &id).await;
    world
        .accepted(&shop, &day(&shop, &sale, "2027-01-04", 90))
        .await;
    assert_eq!(world.written(&books).await.created, 1);
    world.earlier(&sale, Duration::days(31)).await;
    world.run(pool::EXPIRE_JOB, &sale.id).await;
    world.run(engine::ENDED_JOB, &sale.capture_ref).await;
    assert!(world.written(&books).await.is_idle());
    assert_eq!(books.minutes(), [("2027-01-04".to_owned(), 90)]);
}
