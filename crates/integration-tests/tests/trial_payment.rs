// SPDX-License-Identifier: Apache-2.0
//! **Paying for an approved trial** (spec 040 phase B, FR-011–FR-018), over HTTP, on the fake rail,
//! with the worker's own jobs.
//!
//! The applicant pays the fee the approval froze; the seller is credited the whole of it, no fee
//! account moves, and it is no part of anybody's volume, earnings or price. A seller who calls the
//! trial off before it starts undoes exactly that. A payment that comes too late, or twice, is given
//! back, and one the card's bank declines after the sale leaves neither a slot nor a paid application.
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
use ever_now_auth::{Account, claim_handle, create_session, issue_login, verify_login};
use ever_now_checkout::backend::FakeBackend;
use ever_now_checkout::{CheckoutDeps, LEGAL_VERSIONS, notifications};
use ever_now_core::{Currency, Money};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{NotificationAudience, PaymentRail, RailOutcomes};
use ever_now_plugin_auction::{
    engine, fixed, operator::StartRule, pool, service, store as listings,
};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_fake::{
    FAKE_SIGNATURE_HEADER, FAKE_SIGNATURE_VALID, FakeRail, FakeSettlement,
};
use ever_now_test_utils::event_schema;
use ever_now_worker::{RailContext, run_one};
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime, format_description::well_known::Rfc3339};
use tower::ServiceExt as _;

/// The fee every approval freezes here: the plugin's default.
const FEE: i64 = 900;

fn unique(label: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.subsec_nanos())
        .unwrap_or_default();
    format!("{label}{nanos}x{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Everything one test pays, books and dispatches with: a rail nobody else uses.
struct World {
    pool: PgPool,
    state: AppState,
    name: ever_now_core::Rail,
    rail: Arc<FakeRail>,
    scope: MoneyScope,
    worker: RailContext,
}

async fn world() -> Option<World> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP trial_payment: DATABASE_URL is unset");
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
        .with_trial_policy(ever_now_plugin_trials::TrialPolicy::defaults())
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
        name,
        rail,
        scope,
        worker,
    })
}

struct Person {
    account: Account,
    session: String,
}

impl World {
    async fn send(
        &self,
        method: &str,
        path: &str,
        who: Option<&Person>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(path);
        if let Some(person) = who {
            builder = builder.header("x-ever-now-session", &person.session);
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

    /// Somebody signed in from the mailbox of a company nobody else here has.
    async fn person(&self, name: &str) -> Person {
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
        Person {
            account,
            session: session.raw,
        }
    }

    /// A seller of one-hour blocks at $60, who offers a four-hour trial.
    async fn seller(&self, rule: StartRule) -> (Person, String) {
        let seller = self.person("seller").await;
        let handle = unique("trialpay");
        let mut conn = self.pool.acquire().await.expect("a connection");
        claim_handle(&mut conn, &seller.account.id, &handle)
            .await
            .expect("a handle");
        listings::upsert_listing(
            &mut conn,
            &handle,
            Duration::hours(1),
            Money::from_minor(6_000, Currency::Usd),
            Duration::ZERO,
            false,
        )
        .await
        .expect("a listing");
        listings::set_start_rule(&mut conn, &handle, rule)
            .await
            .expect("a start rule");
        listings::set_trial(&mut conn, &handle, Some(4))
            .await
            .expect("a trial");
        (seller, handle)
    }

    /// An application, sent and still undecided.
    async fn applied(&self, who: &Person, handle: &str) -> String {
        let (status, body) = self
            .send(
                "POST",
                &format!("/v1/sellers/{handle}/trial-applications"),
                Some(who),
                Some(json!({
                    "company": "Acme",
                    "repo_urls": [],
                    "tools": ["rust"],
                    "what_they_want_to_do": "Port our worker.",
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["id"].as_str().expect("an id").to_owned()
    }

    async fn decide(&self, seller: &Person, handle: &str, id: &str, decision: &str) -> Value {
        let (status, body) = self
            .send(
                "POST",
                &format!("/v1/sellers/{handle}/trial-applications/{id}/decision"),
                Some(seller),
                Some(json!({ "decision": decision })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn checkout(&self, who: Option<&Person>, mut body: Value) -> (StatusCode, Value) {
        body["idempotency_key"] = json!(unique("pay"));
        body["accept"] = json!({ "tos": LEGAL_VERSIONS.tos, "privacy": LEGAL_VERSIONS.privacy });
        self.send("POST", "/v1/checkout/intents", who, Some(body))
            .await
    }

    /// A checkout for the fee, prepared: its id and the payment the applicant would confirm.
    async fn prepared(&self, who: &Person, application: &str) -> (String, String) {
        let (status, body) = self
            .checkout(
                Some(who),
                json!({ "kind": "trial", "trial_application_id": application }),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["checkout_id"].as_str().expect("an id").to_owned();
        let payment: String =
            sqlx::query_scalar("SELECT rail_ref FROM checkout_intent WHERE id = $1")
                .bind(&id)
                .fetch_one(&self.pool)
                .await
                .expect("the checkout");
        (id, payment)
    }

    /// The rail's word that the card held the fee.
    async fn held(&self, payment: &str) -> String {
        self.rail
            .settle_intent(payment, FakeSettlement::Held)
            .expect("the payment exists");
        self.told_held(payment).await
    }

    async fn told_held(&self, payment: &str) -> String {
        let body = json!({ "id": unique("evt"), "type": "hold_placed", "object": payment })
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
        answer.body["outcome"].as_str().unwrap_or("").to_owned()
    }

    /// A trial applied for, approved and paid.
    async fn paid(&self, rule: StartRule) -> Paid {
        let (seller, handle) = self.seller(rule).await;
        self.paid_to(seller, handle).await
    }

    async fn paid_to(&self, seller: Person, handle: String) -> Paid {
        let buyer = self.person("ana").await;
        let id = self.applied(&buyer, &handle).await;
        self.decide(&seller, &handle, &id, "approve").await;
        let (_, payment) = self.prepared(&buyer, &id).await;
        let outcome = self.held(&payment).await;
        assert!(outcome.starts_with("booked"), "{outcome}");
        let slot = self.slot(&id).await.expect("the trial's slot");
        Paid {
            seller,
            handle,
            buyer,
            id,
            payment,
            slot,
        }
    }

    async fn status(&self, id: &str) -> String {
        sqlx::query_scalar("SELECT status FROM p_trials.application WHERE id = $1")
            .bind(id)
            .fetch_one(&self.pool)
            .await
            .expect("the application")
    }

    /// The standing slot of an application.
    async fn slot(&self, application: &str) -> Option<Slot> {
        sqlx::query_as(
            "SELECT id, capture_ref, start_at, end_at, amount_minor, charged_minor
               FROM p_auction.slot
              WHERE trial_application_id = $1 AND release_state <> 'refunded'",
        )
        .bind(application)
        .fetch_optional(&self.pool)
        .await
        .expect("slots")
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

    /// The bodies of one kind of event on the seller's topic, oldest first.
    async fn events(&self, handle: &str, kind: &str) -> Vec<Value> {
        sqlx::query_scalar(
            "SELECT data FROM ever_now_outbox WHERE topic = $1 AND event_type = $2 ORDER BY id",
        )
        .bind(format!("seller/{handle}"))
        .bind(kind)
        .fetch_all(&self.pool)
        .await
        .expect("the outbox")
    }

    /// Makes the newest unfinished job of `kind` that names `capture_ref` due, and runs it.
    async fn run(&self, kind: &str, capture_ref: &str) {
        let job: i64 = sqlx::query_scalar(
            "UPDATE ever_now_job SET run_at = now() WHERE id = (
                 SELECT id FROM ever_now_job
                  WHERE kind = $1 AND completed_at IS NULL
                    AND payload::text LIKE '%' || $2 || '%'
                  ORDER BY id DESC LIMIT 1)
             RETURNING id",
        )
        .bind(kind)
        .bind(capture_ref)
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|error| panic!("no `{kind}` job for {capture_ref}: {error}"));
        let report = run_one(&self.pool, &self.scope, &self.worker, job)
            .await
            .expect("the worker runs");
        assert_eq!(report.completed, 1, "{kind}: {report:?}");
    }

    /// Moves a trial's slot so that it started `ago`, as if the time had passed.
    async fn started_ago(&self, slot: &Slot, ago: Duration) {
        let start = OffsetDateTime::now_utc() - ago;
        sqlx::query(
            "UPDATE p_auction.slot SET start_at = $2, end_at = $2 + (end_at - start_at)
              WHERE id = $1",
        )
        .bind(&slot.id)
        .bind(start)
        .execute(&self.pool)
        .await
        .expect("the slot moves");
    }
}

#[derive(Debug, sqlx::FromRow)]
struct Slot {
    id: String,
    capture_ref: String,
    start_at: OffsetDateTime,
    end_at: OffsetDateTime,
    amount_minor: i64,
    charged_minor: i64,
}

struct Paid {
    seller: Person,
    handle: String,
    buyer: Person,
    id: String,
    payment: String,
    slot: Slot,
}

fn code(body: &Value) -> &str {
    body["code"].as_str().unwrap_or("")
}

fn valid(kind: &str, version: u32, body: &Value) {
    let schema = event_schema::load(kind, version).expect("the schema");
    let problems = event_schema::validate(&schema, body, true);
    assert!(problems.is_empty(), "{problems:?}\n{body}");
}

// ── paying ───────────────────────────────────────────────────────────────────

/// A1 and A6: the seller gets the whole fee, nobody else gets any of it, and it counts as the price of
/// nothing. The control is an ordinary $9 sale, which pays fees and does count.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a1_a6_the_whole_fee_is_the_sellers_and_counts_toward_nothing() {
    let Some(world) = world().await else { return };
    let trial = world.paid(StartRule::Queue).await;
    let (handle, slot) = (&trial.handle, &trial.slot);

    assert_eq!((slot.amount_minor, slot.charged_minor), (FEE, FEE));
    assert_eq!(slot.end_at - slot.start_at, Duration::hours(4));
    assert_eq!(world.status(&trial.id).await, "paid");
    assert_eq!(world.balance(&format!("seller:{handle}")).await, -FEE);
    let booked = world.booked(&slot.capture_ref).await;
    assert!(
        booked
            .iter()
            .all(|(account, sum)| !account.contains(":ever_now") || *sum == 0),
        "no account of the platform's moved: {booked:?}"
    );

    // The sale is announced as a trial, with what the rail said about the card.
    let won = world.events(handle, engine::SLOT_WON).await;
    assert_eq!(won.len(), 1, "{won:?}");
    valid(engine::SLOT_WON, 2, &won[0]);
    assert_eq!(won[0]["sale_type"], "trial");
    assert_eq!(won[0]["trial_application_id"], trial.id.as_str());
    assert_eq!(won[0]["price"]["net_minor"], FEE);
    assert_eq!(won[0]["risk"]["radar_outcome"], "normal");
    assert_eq!(won[0]["risk"]["card_country"], "US");

    // The seller's wallet: theirs, apart from what they earned, and waiting for the start.
    let (status, wallet) = world
        .send("GET", "/v1/my/wallet", Some(&trial.seller), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{wallet}");
    assert_eq!(wallet["trial_fees_minor"], FEE);
    assert_eq!(wallet["earned_minor"], 0);
    assert_eq!(wallet["balance_minor"], FEE);
    assert_eq!(wallet["available_minor"], 0);

    // On both dashboards it is named as a trial and offers no refusal, where any other booking
    // does: its fee is not refunded.
    for (who, rows) in [(&trial.buyer, "purchases"), (&trial.seller, "sales")] {
        let (status, overview) = world.send("GET", "/v1/my/overview", Some(who), None).await;
        assert_eq!(status, StatusCode::OK, "{overview}");
        let row = &overview[rows][0];
        assert_eq!(row["trial_application_id"], trial.id.as_str(), "{rows}");
        assert_eq!(row["refusal_closes_at"], Value::Null, "{rows}: {row}");
        assert_eq!(row.get("release_question"), None, "{rows}: {row}");
    }

    // No part of the seller's month, nor of a price anybody is shown.
    let month = ever_now_core::month_start(OffsetDateTime::now_utc());
    let mut conn = world.pool.acquire().await.expect("a connection");
    let volume = ever_now_plugin_host::seller_month_volume(&mut conn, None, handle, month)
        .await
        .expect("a volume");
    assert_eq!(
        volume, 0,
        "a trial is no part of the month a fee is priced on"
    );
    let (status, kit) = world
        .send(
            "GET",
            &format!("/v1/profiles/{handle}/share-kit"),
            None,
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{kit}");
    assert_eq!(
        kit["moment_card"],
        Value::Null,
        "a trial is no sale a card shows: {kit}"
    );

    // The rail repeats itself: the sale is booked once.
    world.told_held(&trial.payment).await;
    assert_eq!(world.balance(&format!("seller:{handle}")).await, -FEE);
    assert_eq!(world.events(handle, engine::SLOT_WON).await.len(), 1);

    // The control: the same $9 as the price of time.
    let other = unique("ordinary");
    let mut tx = conn.begin().await.expect("begin");
    listings::upsert_listing(
        &mut tx,
        &other,
        Duration::hours(1),
        Money::from_minor(FEE, Currency::Usd),
        Duration::ZERO,
        false,
    )
    .await
    .expect("a listing");
    let placed = service::place_bid(
        &mut tx,
        &other,
        &engine::BidRequest {
            bidder: trial.buyer.account.id.clone(),
            amount: Money::from_minor(FEE, Currency::Usd),
            idempotency_key: unique("bid"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("a sale");
    ever_now_plugin_host::apply(
        &mut tx,
        ever_now_plugin_auction::MANIFEST.id,
        ever_now_plugin_auction::MANIFEST.capabilities,
        &world.scope,
        &placed.effects,
    )
    .await
    .expect("the sale is booked");
    tx.commit().await.expect("commit");
    assert!(
        world.balance(&format!("seller:{other}")).await > -FEE,
        "an ordinary sale pays a seller fee"
    );
    let counted = ever_now_plugin_host::seller_month_volume(&mut conn, None, &other, month)
        .await
        .expect("a volume");
    assert_eq!(counted, FEE, "and counts toward the month");
}

/// A2: only the applicant pays, for an application that was approved, once; and a trial's checkout
/// takes no price from the caller.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a2_only_an_approved_application_can_be_paid_and_only_by_its_applicant() {
    let Some(world) = world().await else { return };
    let (seller, handle) = world.seller(StartRule::Queue).await;
    let buyer = world.person("ana").await;
    let id = world.applied(&buyer, &handle).await;
    let trial = || json!({ "kind": "trial", "trial_application_id": id });

    let (status, body) = world.checkout(Some(&buyer), trial()).await;
    assert_eq!(status, StatusCode::CONFLICT, "undecided: {body}");
    assert_eq!(code(&body), "trial_not_approved", "{body}");
    world.decide(&seller, &handle, &id, "approve").await;

    let (status, body) = world.checkout(None, trial()).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    let stranger = world.person("max").await;
    let (status, body) = world.checkout(Some(&stranger), trial()).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(code(&body), "application_not_found", "{body}");
    for (broken, why) in [
        (json!({ "kind": "trial" }), "a trial names its application"),
        (
            json!({ "kind": "bid", "seller": handle, "amount_minor": 6_000,
                    "trial_application_id": id }),
            "and nothing else does",
        ),
        (
            json!({ "kind": "trial", "trial_application_id": id, "amount_minor": 100 }),
            "the fee is the approval's",
        ),
    ] {
        let (status, body) = world.checkout(Some(&buyer), broken).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{why}: {body}");
    }

    // The applicant is told what it costs and that it does not come back.
    let (status, body) = world.checkout(Some(&buyer), trial()).await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["charged_minor"], FEE, "{body}");
    assert_eq!(body["fee_minor"], 0, "no buyer fee: {body}");
    assert!(
        body["disclosures"]["refundability"]
            .as_str()
            .is_some_and(|line| line.contains("non-refundable")),
        "{body}"
    );
    assert_eq!(body["disclosures"]["refusal_window"], Value::Null, "{body}");

    // A declined one charges nothing, whatever was prepared before the answer.
    let other = world.person("ben").await;
    let declined = world.applied(&other, &handle).await;
    world.decide(&seller, &handle, &declined, "decline").await;
    let (status, body) = world
        .checkout(
            Some(&other),
            json!({ "kind": "trial", "trial_application_id": declined }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "trial_not_approved", "{body}");
    assert!(world.slot(&declined).await.is_none());
}

/// One application, two checkouts, both with a hold: the first is the trial and the second is given
/// back, with no second slot and no second credit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_second_payment_of_one_application_is_released() {
    let Some(world) = world().await else { return };
    let (seller, handle) = world.seller(StartRule::Queue).await;
    let buyer = world.person("ana").await;
    let id = world.applied(&buyer, &handle).await;
    world.decide(&seller, &handle, &id, "approve").await;
    let (_, first) = world.prepared(&buyer, &id).await;
    let (second_checkout, second) = world.prepared(&buyer, &id).await;
    assert_ne!(first, second, "two tabs, two payments");

    let outcome = world.held(&first).await;
    assert!(outcome.starts_with("booked"), "{outcome}");
    let outcome = world.held(&second).await;
    assert!(!outcome.starts_with("booked"), "{outcome}");
    assert_eq!(world.balance(&format!("seller:{handle}")).await, -FEE);
    world
        .run(ever_now_checkout::VOID_JOB, &second_checkout)
        .await;
}

/// A3: an approval nobody paid frees its window, and a payment that lands after the deadline is given
/// back. The control: a paid trial keeps its window when the same deadline passes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a3_a_late_payment_is_released_and_a_paid_trial_keeps_its_window() {
    let Some(world) = world().await else { return };
    let (seller, handle) = world.seller(StartRule::OperatorSlots).await;
    let start = OffsetDateTime::now_utc()
        .replace_nanosecond(0)
        .and_then(|now| now.replace_second(0))
        .expect("a whole minute")
        + Duration::hours(3);
    sqlx::query(
        "INSERT INTO p_auction.operator_slot
             (seller, start_at, end_at, capacity, pushed_capacity, source)
         VALUES ($1, $2, $2 + interval '4 hours', 1, 1, 'console')",
    )
    .bind(&handle)
    .bind(start)
    .execute(&world.pool)
    .await
    .expect("one window");

    let late = world.person("late").await;
    let id = world.applied(&late, &handle).await;
    let approved = world.decide(&seller, &handle, &id, "approve").await;
    assert_eq!(
        approved["scheduled_start"],
        start.format(&Rfc3339).expect("a time"),
        "{approved}"
    );
    let (checkout, payment) = world.prepared(&late, &id).await;
    sqlx::query(
        "UPDATE p_trials.application SET pay_by = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(&id)
    .execute(&world.pool)
    .await
    .expect("the deadline passes");
    let outcome = world.held(&payment).await;
    assert!(!outcome.starts_with("booked"), "{outcome}");
    assert!(world.slot(&id).await.is_none(), "nothing was sold");
    let (status, body) = world
        .checkout(
            Some(&late),
            json!({ "kind": "trial", "trial_application_id": id }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "trial_payment_late", "{body}");
    assert_eq!(world.balance(&format!("seller:{handle}")).await, 0);
    world.run(ever_now_checkout::VOID_JOB, &checkout).await;
    world.run(ever_now_plugin_trials::EXPIRE_JOB, &id).await;
    assert_eq!(world.status(&id).await, "expired");

    // The window is free again, so the next applicant gets the same start, pays, and keeps it.
    let trial = world.paid_to(seller, handle.clone()).await;
    assert_eq!(trial.slot.start_at, start);
    let won = world.events(&handle, engine::SLOT_WON).await;
    assert_eq!(won.len(), 1);
    assert_eq!(won[0]["starts_kind"], "operator_slot");
    sqlx::query(
        "UPDATE p_trials.application SET pay_by = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(&trial.id)
    .execute(&world.pool)
    .await
    .expect("the deadline passes");
    world
        .run(ever_now_plugin_trials::EXPIRE_JOB, &trial.id)
        .await;
    assert_eq!(world.status(&trial.id).await, "paid");
    let (booked, held): (i32, i32) =
        sqlx::query_as("SELECT booked, held FROM p_auction.operator_slot WHERE seller = $1")
            .bind(&handle)
            .fetch_one(&world.pool)
            .await
            .expect("the window");
    assert_eq!((booked, held), (1, 0), "the window is the trial's");
}

/// The bidders of an open round were shown a start, and a trial sold meanwhile does not move it: the
/// trial goes after the round's own slot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trial_joins_the_queue_behind_an_open_round() {
    let Some(world) = world().await else { return };
    let (seller, handle) = world.seller(StartRule::Queue).await;
    // The first bid at the floor takes the idle seller's hour; the next one opens a round for the
    // hour after it.
    for outcome in ["won", "leading"] {
        let bidder = world.person("bidder").await;
        let mut conn = world.pool.acquire().await.expect("a connection");
        let mut tx = conn.begin().await.expect("begin");
        let placed = service::place_bid(
            &mut tx,
            &handle,
            &engine::BidRequest {
                bidder: bidder.account.id.clone(),
                amount: Money::from_minor(6_000, Currency::Usd),
                idempotency_key: unique("bid"),
                rail_hold: None,
                buyer_fee: None,
            },
            OffsetDateTime::now_utc(),
            &engine::AuctionPolicy::defaults(),
        )
        .await
        .expect("a bid");
        assert_eq!(placed.response["outcome"], outcome, "{}", placed.response);
        tx.commit().await.expect("commit");
    }
    let promised = open_round_start(&world, &handle).await;

    let trial = world.paid_to(seller, handle.clone()).await;

    assert_eq!(
        open_round_start(&world, &handle).await,
        promised,
        "the bidders keep the start they were shown"
    );
    assert!(
        trial.slot.start_at >= promised + Duration::hours(1),
        "the trial starts after the round's block: {:?} against {promised}",
        trial.slot
    );
}

/// The start the open round promises, from the round itself: the same commitment a close makes.
async fn open_round_start(world: &World, handle: &str) -> OffsetDateTime {
    let mut conn = world.pool.acquire().await.expect("a connection");
    let listing = listings::lock_listing(&mut conn, handle)
        .await
        .expect("a listing")
        .expect("a listing");
    let round = listings::open_round(&mut conn, &listing)
        .await
        .expect("a round")
        .expect("an open round");
    engine::slot_commitment(
        round.hard_cap,
        round.queue_until,
        round.lead_offset,
        round.block,
    )
    .start
}

// ── calling it off ───────────────────────────────────────────────────────────

/// A8: the seller cancels before the start, and the applicant gets exactly the fee back, the seller's
/// credit is undone, and the time is free. Twice is once. The buyer has no such button, and a trial
/// that started cannot be called off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a8_a_seller_who_cancels_gives_back_exactly_the_fee() {
    let Some(world) = world().await else { return };
    // A seller who needs an hour's notice, so that there is a time before the start.
    let (seller, handle) = world.seller(StartRule::Queue).await;
    sqlx::query("UPDATE p_auction.listing SET lead_offset_nanos = $2 WHERE seller = $1")
        .bind(&handle)
        .bind(i64::try_from(Duration::hours(1).whole_nanoseconds()).expect("an hour"))
        .execute(&world.pool)
        .await
        .expect("a lead");
    let trial = world.paid_to(seller, handle).await;
    let cancel = format!(
        "/v1/sellers/{}/trial-applications/{}/cancel",
        trial.handle, trial.id
    );

    // Not the buyer's to call off or to refuse.
    for action in ["cancel", "dispute"] {
        let (status, body) = world
            .send(
                "POST",
                &format!("/v1/slots/{}/{action}", trial.slot.id),
                Some(&trial.buyer),
                Some(json!({ "buyer": trial.buyer.account.id })),
            )
            .await;
        assert!(status.is_client_error(), "{action}: {status} {body}");
    }
    let (status, body) = world.send("POST", &cancel, Some(&trial.buyer), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, body) = world.send("POST", &cancel, Some(&trial.seller), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "cancelled", "{body}");
    assert_eq!(world.balance(&format!("seller:{}", trial.handle)).await, 0);
    let booked = world.booked(&trial.slot.capture_ref).await;
    assert!(
        booked
            .iter()
            .filter(|(account, _)| account.starts_with("seller:") || account.contains(":ever_now"))
            .all(|(_, sum)| *sum == 0),
        "the credit is undone exactly: {booked:?}"
    );
    let refunds: Vec<Value> = sqlx::query_scalar(
        "SELECT payload->'command'->'Refund' FROM ever_now_job
          WHERE kind = 'money.rail' AND payload->'command'->'Refund'->>'capture_id' = $1",
    )
    .bind(&trial.slot.capture_ref)
    .fetch_all(&world.pool)
    .await
    .expect("the refund's job");
    assert_eq!(refunds.len(), 1, "{refunds:?}");
    assert!(
        refunds[0].to_string().contains(&FEE.to_string()),
        "{refunds:?}"
    );

    let cancelled = world.events(&trial.handle, engine::SLOT_CANCELLED).await;
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    valid(engine::SLOT_CANCELLED, 2, &cancelled[0]);
    assert_eq!(cancelled[0]["why"], "seller_cancelled");
    assert_eq!(cancelled[0]["trial_application_id"], trial.id.as_str());
    // The mails to both sides name the hour by this, and say nothing without it.
    assert!(cancelled[0]["slot_window"]["start"].is_string());
    assert!(world.slot(&trial.id).await.is_none(), "the time is free");

    // Asked again, it answers what stands and moves nothing.
    let (status, body) = world.send("POST", &cancel, Some(&trial.seller), None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(world.balance(&format!("seller:{}", trial.handle)).await, 0);
    assert_eq!(
        world
            .events(&trial.handle, engine::SLOT_CANCELLED)
            .await
            .len(),
        1
    );

    // The control: one that has started stays sold.
    let running = world.paid(StartRule::Queue).await;
    world.started_ago(&running.slot, Duration::minutes(5)).await;
    let (status, body) = world
        .send(
            "POST",
            &format!(
                "/v1/sellers/{}/trial-applications/{}/cancel",
                running.handle, running.id
            ),
            Some(&running.seller),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "not_cancellable", "{body}");
    assert_eq!(
        world.balance(&format!("seller:{}", running.handle)).await,
        -FEE
    );
}

/// Hours that are used over time need somebody to report them. A seller no workspace owns any more has
/// nobody, and is told so before the applicant is asked to pay.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trial_of_hours_nobody_would_report_is_not_approved() {
    let Some(world) = world().await else { return };
    let (seller, handle) = world.seller(StartRule::Queue).await;
    let mut conn = world.pool.acquire().await.expect("a connection");
    let hours = pool::Settlement::Pool { validity_days: 90 };
    listings::set_settlement(&mut conn, &handle, hours)
        .await
        .expect("a settlement");
    let buyer = world.person("ana").await;
    let id = world.applied(&buyer, &handle).await;
    let path = format!("/v1/sellers/{handle}/trial-applications/{id}/decision");
    let approve = Some(json!({ "decision": "approve" }));
    let (status, body) = world.send("POST", &path, Some(&seller), approve).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(code(&body), "hours_not_reported", "{body}");

    // Blocks need no reports: the same application goes through.
    listings::set_settlement(&mut conn, &handle, pool::Settlement::Block)
        .await
        .expect("a settlement");
    world.decide(&seller, &handle, &id, "approve").await;
    assert_eq!(world.status(&id).await, "approved");
}

// ── the time itself ──────────────────────────────────────────────────────────

/// The application follows its slot: started, then ended, each said once with the application's id.
/// The fee is paid out counting from the start, on a line of its own kind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trial_starts_ends_and_is_paid_out_as_a_trial_fee() {
    let Some(world) = world().await else { return };
    let trial = world.paid(StartRule::Queue).await;
    let capture = &trial.slot.capture_ref;

    // Looked at when the trial starts, and due only once the guard has passed since then.
    world.run(engine::TRANSFER_JOB, capture).await;
    let due: OffsetDateTime = sqlx::query_scalar(
        "SELECT run_at FROM ever_now_job
          WHERE kind = $1 AND completed_at IS NULL AND payload::text LIKE '%' || $2 || '%'",
    )
    .bind(engine::TRANSFER_JOB)
    .bind(capture)
    .fetch_one(&world.pool)
    .await
    .expect("the transfer's job");
    assert!(
        (due - (trial.slot.start_at + Duration::hours(72))).abs() < Duration::minutes(1),
        "a new seller's guard counts from the start: {due}"
    );

    world
        .run("money.rail", &engine::capture_movement_key(capture))
        .await;
    world.started_ago(&trial.slot, Duration::hours(1)).await;
    world.run(engine::STARTED_JOB, capture).await;
    assert_eq!(world.status(&trial.id).await, "started");
    let started = world.events(&trial.handle, "time.slot_started").await;
    assert_eq!(started.len(), 1, "{started:?}");
    valid("time.slot_started", 1, &started[0]);
    assert_eq!(started[0]["trial_application_id"], trial.id.as_str());

    world.started_ago(&trial.slot, Duration::hours(5)).await;
    world.run(engine::ENDED_JOB, capture).await;
    assert_eq!(world.status(&trial.id).await, "ended");
    let ended = world.events(&trial.handle, "time.slot_ended").await;
    assert_eq!(ended.len(), 1, "{ended:?}");
    valid("time.slot_ended", 2, &ended[0]);
    assert_eq!(ended[0]["trial_application_id"], trial.id.as_str());

    // The payout's line names what it paid for.
    let mut conn = world.pool.acquire().await.expect("a connection");
    let payout = ever_now_worker::payout_events::transferred(
        &mut conn,
        ever_now_plugin_auction::MANIFEST.id.as_str(),
        1,
        &world.scope.platform_entity,
        &ever_now_core::MoneyCommand::Transfer {
            payee: trial.handle.clone(),
            amount: Money::from_minor(FEE, Currency::Usd),
            source_capture: capture.clone(),
            idempotency_key: unique("transfer"),
        },
    )
    .await
    .expect("a payout")
    .expect("a transfer");
    assert_eq!(payout.lines.len(), 1);
    assert_eq!(payout.lines[0].kind, "trial_fee");
    assert_eq!(
        payout.lines[0].slot_id.as_deref(),
        Some(trial.slot.id.as_str())
    );
}

/// The bank declines the card after the sale was booked: no slot, no credit, and the application is
/// over, with the event that says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declined_capture_undoes_the_trial() {
    let Some(world) = world().await else { return };
    let trial = world.paid(StartRule::Queue).await;
    let capture = &trial.slot.capture_ref;
    world
        .run("money.rail", &engine::capture_movement_key(capture))
        .await;
    let reference: String =
        sqlx::query_scalar("SELECT rail_ref FROM ever_now_rail_call WHERE movement_key = $1")
            .bind(engine::capture_movement_key(capture))
            .fetch_one(&world.pool)
            .await
            .expect("the capture's call");
    let name = &world.name;
    let fact = ever_now_payments_api::RailEvent {
        reference: ever_now_payments_api::RailRef::new(name.clone(), reference),
        kind: ever_now_payments_api::RailEventKind::CaptureFailed {
            reason: "card_declined".to_owned(),
        },
        occurred_at: OffsetDateTime::now_utc(),
        raw: json!({}),
    };
    let resolved =
        ever_now_worker::rail::resolve_event_batch(&world.pool, &world.scope, name, vec![fact])
            .await;
    assert_eq!(resolved.len(), 1, "the fact was resolved");
    assert_eq!(world.balance(&format!("seller:{}", trial.handle)).await, 0);

    world.run(engine::ENDED_JOB, capture).await;
    let cancelled = world.events(&trial.handle, engine::SLOT_CANCELLED).await;
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert_eq!(cancelled[0]["why"], "capture_declined");
    assert_eq!(cancelled[0]["trial_application_id"], trial.id.as_str());
    assert_eq!(world.status(&trial.id).await, "expired");
    let expired = world
        .events(&trial.handle, ever_now_plugin_trials::TRIAL_EXPIRED)
        .await;
    assert_eq!(expired.len(), 1, "{expired:?}");
    valid(ever_now_plugin_trials::TRIAL_EXPIRED, 1, &expired[0]);
}

/// A seller with a fixed price gives trials at the trial's fee, not at the price.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fixed_price_listing_sells_a_trial_at_the_fee() {
    let Some(world) = world().await else { return };
    let (seller, handle) = world.seller(StartRule::Queue).await;
    let mut conn = world.pool.acquire().await.expect("a connection");
    listings::set_pricing(
        &mut conn,
        &handle,
        &fixed::Pricing {
            mode: fixed::ListingMode::FixedPrice,
            list_price: Some(Money::from_minor(6_000, Currency::Usd)),
            offers: Vec::new(),
            billing_mode: None,
        },
    )
    .await
    .expect("a price");
    drop(conn);
    let trial = world.paid_to(seller, handle).await;
    assert_eq!(trial.slot.charged_minor, FEE);
    assert_eq!(trial.slot.end_at - trial.slot.start_at, Duration::hours(4));
}
