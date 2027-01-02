// SPDX-License-Identifier: Apache-2.0
//! The Ever Pay rail against a scripted Ever Pay, in CI.
//!
//! `crates/plugins/payments-ever-pay/tests/live.rs` drives a REAL Ever Pay and is `#[ignore]`d, so
//! the rail-level fixes it proves never ran in CI. These run against a fake Ever Pay served from
//! this process — every answer scripted, every request recorded — and a real Postgres for the
//! rail's own schema and the checkout's inbox, so each one runs wherever `DATABASE_URL` is set and
//! fails without the fix it names:
//!
//! - a decline read after Ever Pay closed the flow is still a decline;
//! - a closed flow whose final capture is still pending is `Processing`;
//! - a flow this rail refunded is never a decline;
//! - an amount the rail cannot read is a retry, never a guess;
//! - adoption by reference needs this movement;
//! - a retry takes a new key only once nothing sent under the current one can be running,
//!   measured from the LAST send, and a live-flow refusal adopts the flow;
//! - a flow's refunds never run at Ever Pay at the same time;
//! - a declined capture whose flow cannot be closed fails the delivery so Ever Pay sends it again,
//!   and one whose final capture is pending is answered "later".
//! - a refund refused for good after one of its legs moved money parks for an operator and
//!   reverses nothing, through the real dispatcher and ledger.
//! - once money moved under a refund's key nothing it meets later — a planning refusal, a refused
//!   read, a leg answered `failed` — reverses the entry; a pending leg is never resent past Ever Now
//!   Pay's 24 h replay window, nor its mark dropped on a resend's 4xx.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::too_many_lines,
    reason = "assertions in tests are the point; the skip notice must reach the operator"
)]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use ever_now_checkout::CheckoutDeps;
use ever_now_checkout::ever_pay::EverPayBackend;
use ever_now_checkout::notifications;
use ever_now_checkout::store::{self as checkout_store, Kind, Lane, NewCheckout};
use ever_now_core::{Currency, Money, PlatformEntity, Rail};
use ever_now_db::{PgPool, apply as apply_migrations, connect, core_migration_set};
use ever_now_payments_api::{
    CaptureRequest, CheckoutRail, IdempotencyKey, InspectedStatus, NotificationAudience, PayerRef,
    PaymentRail, RailError, RailOutcomes, RailRef, RefundRequest,
};
use ever_now_plugin_auction::{MANIFEST as AUCTION, engine, service, store as auction};
use ever_now_plugin_host::MoneyScope;
use ever_now_plugin_payments_ever_pay::store::{self, MovementRow, Role};
use ever_now_plugin_payments_ever_pay::{
    EverPayConfig, EverPayRail, RAIL, Sale, SaleDirectory, mapping, notify,
};
use ever_now_plugin_payments_fake::FakeRail;
use ever_now_worker::{RailContext, run_one};
use serde_json::{Value, json};
use sqlx::Acquire as _;
use time::{Duration, OffsetDateTime};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique(label: &str) -> String {
    format!(
        "{label}{}x{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

const WEBHOOK_SECRET: &str = "whsec_fake_ever_pay_secret_for_ci";

// ── The fake Ever Pay ─────────────────────────────────────────────────────────────────────────

/// One request the fake received.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    idempotency_key: Option<String>,
    body: Value,
}

/// A scripted Ever Pay: answers by `"METHOD /path"` (the query is ignored), in order — the last
/// answer of a script repeats — and records every request.
#[derive(Default)]
struct FakePay {
    answers: Mutex<HashMap<String, VecDeque<(u16, Value)>>>,
    seen: Mutex<Vec<Seen>>,
    slow: Mutex<HashMap<String, StdDuration>>,
    running: AtomicUsize,
    most_at_once: AtomicUsize,
}

impl FakePay {
    fn answer(&self, route: &str, status: u16, body: Value) {
        self.answers
            .lock()
            .unwrap()
            .insert(route.to_owned(), VecDeque::from([(status, body)]));
    }

    fn script(&self, route: &str, answers: Vec<(u16, Value)>) {
        self.answers
            .lock()
            .unwrap()
            .insert(route.to_owned(), answers.into());
    }

    /// Answers `route` `delay` late, and counts how many of its requests run at once.
    fn slow(&self, route: &str, delay: StdDuration) {
        self.slow.lock().unwrap().insert(route.to_owned(), delay);
    }

    fn seen(&self, method: &str, path: &str) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == method && s.path == path)
            .cloned()
            .collect()
    }

    fn next(&self, route: &str) -> Option<(u16, Value)> {
        let mut answers = self.answers.lock().unwrap();
        let script = answers.get_mut(route)?;
        if script.len() > 1 {
            script.pop_front()
        } else {
            script.front().cloned()
        }
    }
}

async fn handle(
    State(fake): State<Arc<FakePay>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().to_owned();
    let route = format!("{method} {path}");
    fake.seen.lock().unwrap().push(Seen {
        method: method.to_string(),
        path: path.clone(),
        idempotency_key: headers
            .get("idempotency-key")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
        body: serde_json::from_slice(&body).unwrap_or(Value::Null),
    });
    let delay = fake.slow.lock().unwrap().get(&route).copied();
    if let Some(delay) = delay {
        let now = fake.running.fetch_add(1, Ordering::SeqCst) + 1;
        fake.most_at_once.fetch_max(now, Ordering::SeqCst);
        tokio::time::sleep(delay).await;
        fake.running.fetch_sub(1, Ordering::SeqCst);
    }
    let (status, body) = fake.next(&route).unwrap_or_else(|| {
        (
            404,
            json!({ "slug": "not_found", "detail": format!("the fake has no answer for {route}") }),
        )
    });
    (StatusCode::from_u16(status).unwrap(), axum::Json(body)).into_response()
}

/// Serves a fake Ever Pay on a free loopback port; returns its base URL.
async fn serve(fake: Arc<FakePay>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().fallback(handle).with_state(fake);
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    url
}

// ── The rail under test ───────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Sales(Mutex<HashMap<String, Sale>>);

#[async_trait]
impl SaleDirectory for Sales {
    async fn sale_for_capture(&self, key: &str) -> Result<Option<Sale>, String> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
}

struct World {
    pool: PgPool,
    fake: Arc<FakePay>,
    rail: Arc<EverPayRail>,
    sales: Arc<Sales>,
    entity: PlatformEntity,
    scope: MoneyScope,
}

async fn pool() -> Option<PgPool> {
    let Ok(url) = std::env::var("DATABASE_URL") else {
        eprintln!("SKIP ever_pay_rail: DATABASE_URL is unset");
        return None;
    };
    let pool = connect(&url, 8)
        .await
        .expect("DATABASE_URL is set but unreachable");
    apply_migrations(&pool, &core_migration_set())
        .await
        .expect("core migrations apply");
    for set in ever_now_api::plugins::migration_sets() {
        apply_migrations(&pool, &set)
            .await
            .unwrap_or_else(|error| panic!("plugin migrations `{}` apply: {error}", set.schema));
    }
    Some(pool)
}

async fn world() -> Option<World> {
    let pool = pool().await?;
    let fake = Arc::new(FakePay::default());
    let url = serve(Arc::clone(&fake)).await;
    let config = EverPayConfig::from_parts(
        Some(&url),
        Some("sk_test_fake_ever_pay_key_for_ci"),
        Some(WEBHOOK_SECRET),
        None,
    )
    .expect("a test-mode configuration");
    let sales = Arc::new(Sales::default());
    let rail = Arc::new(
        EverPayRail::new(
            config,
            pool.clone(),
            Arc::clone(&sales) as Arc<dyn SaleDirectory>,
        )
        .expect("the rail"),
    );
    let scope = MoneyScope::from_parts(None, Some(RAIL)).expect("a scope");
    Some(World {
        pool,
        fake,
        rail,
        sales,
        entity: scope.platform_entity.clone(),
        scope,
    })
}

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, Currency::Usd)
}

fn rail_key() -> Rail {
    Rail::new(RAIL).unwrap()
}

fn money(amount: &str) -> Value {
    json!({ "amount": amount, "currency": "USD" })
}

/// A flow as Ever Pay answers it.
fn flow(id: &str, status: &str, charged: &str, extra: &Value) -> Value {
    let mut flow = json!({
        "id": id,
        "status": status,
        "accrued": { "amount": charged },
        "charged": { "amount": charged },
        "payer": "pyr_ci",
    });
    if let (Some(flow), Some(extra)) = (flow.as_object_mut(), extra.as_object()) {
        for (k, v) in extra {
            flow.insert(k.clone(), v.clone());
        }
    }
    flow
}

fn charge(id: &str, kind: &str, status: &str, amount: &str, minor: i64) -> Value {
    let mut charge = json!({
        "id": id,
        "kind": kind,
        "status": status,
        "amount": { "amount": amount, "currency": "USD", "minor": minor },
        "application_fee": { "amount": "0.00", "currency": "USD", "minor": 0 },
    });
    if status == "failed" {
        charge["failure"] = json!({ "code": "card_declined" });
    }
    charge
}

/// The rail's record of a flow a sale opened: what `inspect`, `refund` and `transfer` start from.
async fn a_flow_movement(w: &World, amount_minor: i64) -> String {
    let id = format!("flow_{}", unique("m"));
    let mut conn = w.pool.acquire().await.unwrap();
    store::insert_movement(
        &mut conn,
        &MovementRow {
            id: id.clone(),
            kind: "flow".to_owned(),
            entity: w.entity.as_str().to_owned(),
            idempotency_key: unique("cap"),
            payer_account: "acct".to_owned(),
            payer_party: "pyr_ci".to_owned(),
            payee_party: Some("pye_ci".to_owned()),
            amount_minor,
            currency: "USD".to_owned(),
            reservation: None,
            slot_id: None,
            hold_id: None,
            status: "open".to_owned(),
        },
    )
    .await
    .unwrap();
    id
}

/// A closed flow that charged nothing and whose block's authorization was refused.
fn script_closed_declined(w: &World, flow_id: &str) {
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(flow_id, "closed", "0.00", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        json!({ "data": [charge("chg_auth", "authorize", "failed", "2.10", 210)] }),
    );
}

async fn inspect(w: &World, flow_id: &str) -> Result<ever_now_payments_api::Inspected, RailError> {
    w.rail
        .inspect(&w.entity, &RailRef::new(rail_key(), flow_id))
        .await
}

// ── flow_state, through `inspect` ─────────────────────────────────────────────────────────────

/// Ever Pay may close the flow (at `ends_at`, or after a final capture that failed) before
/// the delivery about the refusal is handled; read then, it is still a decline with nothing taken.
#[tokio::test]
async fn a_decline_read_after_the_flow_closed_is_still_a_decline() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_declined(&w, &flow_id);
    let read = inspect(&w, &flow_id).await.expect("inspect");
    assert_eq!(
        read.status,
        InspectedStatus::Failed {
            reason: "card_declined".to_owned()
        },
        "{read:?}"
    );
    assert!(
        read.capture_reference.is_none(),
        "nothing was taken: {read:?}"
    );
}

/// Closed at zero but its authorization not yet captured or released — not decided yet.
#[tokio::test]
async fn a_closed_flow_whose_final_capture_is_pending_is_processing() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_declined(&w, &flow_id);
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [{
            "id": "rsv_ci", "payer": "pyr_ci", "payee": "pye_ci", "flow": flow_id,
            "amount": money("2.10"), "status": "authorized"
        }] }),
    );
    let read = inspect(&w, &flow_id).await.expect("inspect");
    assert_eq!(read.status, InspectedStatus::Processing, "{read:?}");
}

/// The card was refused at the slot's start, and the slot was refunded in full (which closed
/// the paused flow at zero) before the delivery about the refusal was handled. Read then, the flow
/// is NOT a decline — a decline would reverse the sale on top of the refund.
#[tokio::test]
async fn a_flow_this_rail_refunded_is_not_a_decline() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_declined(&w, &flow_id);
    let mut conn = w.pool.acquire().await.unwrap();
    store::record_refund(&mut conn, &unique("rf"), "", &flow_id, None, 210)
        .await
        .unwrap();
    drop(conn);
    let read = inspect(&w, &flow_id).await.expect("inspect");
    assert_eq!(read.status, InspectedStatus::Cancelled, "{read:?}");
    assert!(read.capture_reference.is_none(), "{read:?}");
}

/// An amount the rail cannot read is neither "charged" nor "nothing" — it is asked again.
#[tokio::test]
async fn an_amount_the_rail_cannot_read_is_a_retry_never_a_guess() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "closed", "two dollars", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    let read = inspect(&w, &flow_id).await;
    assert!(
        matches!(read, Err(RailError::Retryable { .. })),
        "inspect must not read an unreadable amount as captured: {read:?}"
    );
    let transfer = w
        .rail
        .transfer(ever_now_payments_api::TransferRequest {
            entity: w.entity.clone(),
            payee: ever_now_payments_api::PayeeRef {
                account: ulid::Ulid::new(),
                position: None,
            },
            amount: usd(190),
            source_capture: RailRef::new(rail_key(), &flow_id),
            idempotency_key: IdempotencyKey::scoped(&rail_key(), &unique("xfer")),
        })
        .await;
    assert!(
        matches!(transfer, Err(RailError::Retryable { .. })),
        "a transfer must not report money it cannot read: {transfer:?}"
    );
}

// ── The opening: adoption and the key a retry goes under ──────────────────────────────────────

/// A sale ready to capture: the parties mapped, the sale known to the directory, its opening
/// body as the rail decides it. Returns the capture request and the stored opening's body.
async fn a_sale(w: &World) -> (CaptureRequest, Value) {
    let buyer = ulid::Ulid::new();
    let seller = ulid::Ulid::new().to_string();
    // Party ids are unique per entity and role: every sale gets its own pair.
    let (buyer_party, seller_party) = (
        format!("pyr_{}", unique("p")),
        format!("pye_{}", unique("p")),
    );
    let mut conn = w.pool.acquire().await.unwrap();
    store::remember_party(
        &mut conn,
        w.entity.as_str(),
        Role::Payer,
        &buyer.to_string(),
        &buyer_party,
    )
    .await
    .unwrap();
    store::remember_party(
        &mut conn,
        w.entity.as_str(),
        Role::Payee,
        &seller,
        &seller_party,
    )
    .await
    .unwrap();
    drop(conn);
    let key = IdempotencyKey::scoped(&rail_key(), &unique("capture"));
    // A slot well in the future: its body is the same whenever it is decided.
    let starts_at = OffsetDateTime::now_utc() + Duration::days(2);
    let sale = Sale {
        slot_id: format!("slot_{}", unique("s")),
        seller_account: seller,
        starts_at,
        ends_at: starts_at + Duration::hours(1),
        price: usd(12_000),
        buyer_fee: usd(600),
        seller_fee: usd(1_200),
    };
    let body = mapping::flow_request(
        &sale,
        &buyer_party,
        &seller_party,
        OffsetDateTime::now_utc(),
        None,
        key.as_str(),
    )
    .unwrap();
    w.sales
        .0
        .lock()
        .unwrap()
        .insert(key.as_str().to_owned(), sale);
    let request = CaptureRequest {
        entity: w.entity.clone(),
        hold: None,
        payer: PayerRef {
            account: buyer,
            instrument: None,
        },
        amount: usd(12_600),
        idempotency_key: key,
        existing: None,
    };
    (request, body)
}

/// A flow Ever Pay holds for `body`'s reference and payer, carrying `movement`.
fn flow_for(id: &str, body: &Value, movement: &str) -> Value {
    flow(
        id,
        "scheduled",
        "0.00",
        &json!({
            "reference": body["reference"],
            "payer": body["payer"],
            "metadata": { "ever_now_slot": body["metadata"]["ever_now_slot"], "ever_now_movement": movement },
        }),
    )
}

/// A stored opening that left no flow, last sent `last_sent` ago (`None`: never sent), its key
/// first used `key_age` ago.
async fn a_retried_opening(
    w: &World,
    request: &CaptureRequest,
    body: &Value,
    last_sent: Option<Duration>,
    key_age: Duration,
) {
    let key = request.idempotency_key.as_str();
    let mut conn = w.pool.acquire().await.unwrap();
    let slot = body["metadata"]["ever_now_slot"].as_str().unwrap();
    store::decide_opening(&mut conn, key, slot, body)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE p_payments_ever_pay.opening SET created_at = now() - make_interval(secs => $2)
          WHERE idempotency_key = $1",
    )
    .bind(key)
    .bind(key_age.as_seconds_f64())
    .execute(&mut *conn)
    .await
    .unwrap();
    store::set_last_sent(
        &mut conn,
        key,
        last_sent.map(|ago| OffsetDateTime::now_utc() - ago),
    )
    .await
    .unwrap();
}

/// A flow carrying this sale's reference and payer but ANOTHER movement is not this
/// capture's flow — it is not adopted, and the capture opens its own.
#[tokio::test]
async fn adoption_by_reference_needs_this_movement() {
    let Some(w) = world().await else { return };
    let (request, body) = a_sale(&w).await;
    a_retried_opening(&w, &request, &body, None, Duration::seconds(5)).await;
    w.fake.answer(
        "GET /v1/flows",
        200,
        json!({ "data": [flow_for(&format!("flow_{}", unique("other")), &body, "ever-pay:another-movement")] }),
    );
    let own = format!("flow_{}", unique("own"));
    w.fake.answer(
        "POST /v1/flows",
        200,
        flow_for(&own, &body, request.idempotency_key.as_str()),
    );
    let captured = w.rail.capture(request).await.expect("the capture");
    assert_eq!(
        captured.reference.id, own,
        "another movement's flow was adopted"
    );
    assert_eq!(w.fake.seen("POST", "/v1/flows").len(), 1);
}

/// The window for a new key counts from the LAST send that may have run, not from when the
/// key was first used. Key first used an hour ago, last sent 30 s ago: the same key.
#[tokio::test]
async fn a_retry_keeps_its_key_while_the_last_send_may_still_be_running() {
    let Some(w) = world().await else { return };
    let (request, body) = a_sale(&w).await;
    let key = request.idempotency_key.as_str().to_owned();
    a_retried_opening(
        &w,
        &request,
        &body,
        Some(Duration::seconds(30)),
        Duration::hours(1),
    )
    .await;
    w.fake.answer("GET /v1/flows", 200, json!({ "data": [] }));
    w.fake.answer(
        "POST /v1/flows",
        200,
        flow_for(&format!("flow_{}", unique("same")), &body, &key),
    );
    w.rail.capture(request).await.expect("the capture");
    let sent = w.fake.seen("POST", "/v1/flows");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].idempotency_key.as_deref(),
        Some(key.as_str()),
        "a send 30 s ago may still be running: a new key could open a second flow"
    );
}

/// Last sent ten minutes ago and no flow: nothing under the key can still run — a new
/// attempt under its own key, with the body priced now.
#[tokio::test]
async fn a_retry_takes_a_new_key_once_the_last_send_cannot_be_running() {
    let Some(w) = world().await else { return };
    let (request, body) = a_sale(&w).await;
    let key = request.idempotency_key.as_str().to_owned();
    a_retried_opening(
        &w,
        &request,
        &body,
        Some(Duration::minutes(10)),
        Duration::minutes(10),
    )
    .await;
    w.fake.answer("GET /v1/flows", 200, json!({ "data": [] }));
    w.fake.answer(
        "POST /v1/flows",
        200,
        flow_for(&format!("flow_{}", unique("new")), &body, &key),
    );
    w.rail.capture(request).await.expect("the capture");
    let sent = w.fake.seen("POST", "/v1/flows");
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0].idempotency_key.as_deref(),
        Some(format!("{key}#1").as_str())
    );
    assert_eq!(
        sent[0].body["reference"], body["reference"],
        "the new attempt opens the same sale's flow"
    );
}

/// A send Ever Pay refused as `idempotency_key_reused` never ran, so it does not restart the
/// window — the opening keeps the time of the send before it.
#[tokio::test]
async fn a_send_refused_for_its_key_does_not_restart_the_window() {
    let Some(w) = world().await else { return };
    let (request, body) = a_sale(&w).await;
    let key = request.idempotency_key.as_str().to_owned();
    a_retried_opening(
        &w,
        &request,
        &body,
        Some(Duration::seconds(90)),
        Duration::minutes(5),
    )
    .await;
    let before = {
        let mut conn = w.pool.acquire().await.unwrap();
        store::opening(&mut conn, &key)
            .await
            .unwrap()
            .unwrap()
            .last_sent_at
    };
    w.fake.answer("GET /v1/flows", 200, json!({ "data": [] }));
    w.fake.answer(
        "POST /v1/flows",
        409,
        json!({ "slug": "idempotency_key_reused", "detail": "different parameters" }),
    );
    let answer = w.rail.capture(request).await;
    assert!(
        matches!(answer, Err(RailError::Retryable { .. })),
        "{answer:?}"
    );
    let after = {
        let mut conn = w.pool.acquire().await.unwrap();
        store::opening(&mut conn, &key)
            .await
            .unwrap()
            .unwrap()
            .last_sent_at
    };
    assert_eq!(after, before, "a refused send moved the window");
}

/// The backstop: Ever Pay refuses a second open flow for one account and reference
/// with `409 flow_reference_in_use`, naming the open flow; when it is THIS movement's it is adopted
/// — never a permanent failure and never a second flow.
#[tokio::test]
async fn a_reference_in_use_refusal_adopts_the_flow_it_names() {
    let Some(w) = world().await else { return };
    let (request, body) = a_sale(&w).await;
    let key = request.idempotency_key.as_str().to_owned();
    let live = format!("flow_{}", unique("live"));
    w.fake.answer(
        "POST /v1/flows",
        409,
        json!({ "slug": "flow_reference_in_use", "detail": "an open flow already has this reference", "flow": live }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{live}"),
        200,
        flow_for(&live, &body, &key),
    );
    let captured = w.rail.capture(request).await.expect("adopted");
    assert_eq!(captured.reference.id, live);
    assert_eq!(w.fake.seen("POST", "/v1/flows").len(), 1, "no second open");
    assert_eq!(
        w.fake.seen("POST", "/v1/flows")[0].body["unique_reference"],
        true,
        "every slot open asks Ever Pay to keep its reference unique"
    );
}

/// The flow a `flow_reference_in_use` names belongs to ANOTHER movement of the same slot: not
/// adopted (a slot is one flow, paid once), and nothing more is opened.
#[tokio::test]
async fn a_reference_in_use_by_another_movement_is_refused_not_adopted() {
    let Some(w) = world().await else { return };
    let (request, body) = a_sale(&w).await;
    let other = format!("flow_{}", unique("other"));
    w.fake.answer(
        "POST /v1/flows",
        409,
        json!({ "slug": "flow_reference_in_use", "detail": "in use", "flow": other }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{other}"),
        200,
        flow_for(&other, &body, "ever-pay:another-movement"),
    );
    let answer = w.rail.capture(request).await;
    assert!(
        matches!(&answer, Err(RailError::Permanent { message }) if message.contains("a slot is one flow")),
        "{answer:?}"
    );
    assert_eq!(w.fake.seen("POST", "/v1/flows").len(), 1);
}

/// Ever Pay runs one refund per charge at a time. `409 refund_in_progress` is not stored under the
/// key, so it is a retry — the claim is kept and nothing is booked — never a permanent refusal.
#[tokio::test]
async fn a_refund_in_progress_answer_is_a_retry_and_keeps_the_claim() {
    a_retry_later_refund_answer_keeps_the_claim_and_the_key("refund_in_progress").await;
}

/// A refund whose outcome Ever Pay does not know yet answers
/// `409 refund_pending`, not stored under the key — the same key resumes Ever Pay's saved plan.
/// Exactly like `refund_in_progress`: a retry, the same key, never a new one.
#[tokio::test]
async fn a_refund_pending_answer_is_a_retry_under_the_same_key() {
    a_retry_later_refund_answer_keeps_the_claim_and_the_key("refund_pending").await;
}

async fn a_retry_later_refund_answer_keeps_the_claim_and_the_key(slug: &str) {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "closed", "2.10", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        json!({ "data": [charge(&capture, "capture", "succeeded", "2.10", 210)] }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{capture}/refund"),
        409,
        json!({ "slug": slug, "detail": "come back with the same key" }),
    );
    let key = unique("rf");
    let answer = w
        .rail
        .refund(RefundRequest {
            entity: w.entity.clone(),
            capture: RailRef::new(rail_key(), &flow_id),
            amount: usd(100),
            idempotency_key: IdempotencyKey::scoped(&rail_key(), &key),
        })
        .await;
    assert!(
        matches!(answer, Err(RailError::Retryable { .. })),
        "{answer:?}"
    );
    let held: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund_claim
          WHERE flow_id = $1",
    )
    .bind(&flow_id)
    .fetch_one(&w.pool)
    .await
    .unwrap();
    assert_eq!(held, 100, "the retry keeps its claim");
    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(
        store::refunded_minor(&mut conn, &capture).await.unwrap(),
        0,
        "nothing booked"
    );
    drop(conn);

    // The retry: the SAME request under the SAME key (Ever Pay's idempotency claim: that key gets the
    // refund it started back, never a second one).
    w.fake.answer(
        &format!("POST /v1/charges/{capture}/refund"),
        200,
        json!({ "id": "rf_retry", "amount": money("1.00"), "status": "succeeded" }),
    );
    w.rail
        .refund(RefundRequest {
            entity: w.entity.clone(),
            capture: RailRef::new(rail_key(), &flow_id),
            amount: usd(100),
            idempotency_key: IdempotencyKey::scoped(&rail_key(), &key),
        })
        .await
        .expect("the retried refund");
    let sent = w
        .fake
        .seen("POST", &format!("/v1/charges/{capture}/refund"));
    assert_eq!(sent.len(), 2);
    assert_eq!(
        sent[0].idempotency_key, sent[1].idempotency_key,
        "a refund retry never switches keys"
    );
}

// ── Refunds ───────────────────────────────────────────────────────────────────────────────────

/// Two refunds of one flow under different keys, each within what the sale charged, run one
/// after the other at Ever Pay — the second plans from what the first actually refunded.
#[tokio::test]
async fn refunds_of_one_flow_never_run_at_ever_pay_at_the_same_time() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "closed", "2.10", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        json!({ "data": [charge(&capture, "capture", "succeeded", "2.10", 210)] }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{capture}/refund"),
        200,
        json!({ "id": "rf_ci", "amount": money("1.00"), "status": "succeeded" }),
    );
    w.fake.slow(
        &format!("POST /v1/charges/{capture}/refund"),
        StdDuration::from_millis(400),
    );
    let refund = |key: String| {
        let rail = Arc::clone(&w.rail);
        let request = RefundRequest {
            entity: w.entity.clone(),
            capture: RailRef::new(rail_key(), &flow_id),
            amount: usd(100),
            idempotency_key: IdempotencyKey::scoped(&rail_key(), &key),
        };
        async move { rail.refund(request).await }
    };
    let (one, two) = tokio::join!(refund(unique("rf")), refund(unique("rf")));
    assert!(one.is_ok() && two.is_ok(), "both fit: {one:?} / {two:?}");
    assert_eq!(
        w.fake.most_at_once.load(Ordering::SeqCst),
        1,
        "two refunds of one flow ran at Ever Pay at once"
    );
    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(
        store::refunded_minor(&mut conn, &capture).await.unwrap(),
        200,
        "each refund booked exactly its own leg"
    );
}

// ── The capture fact, through the checkout's delivery handler ─────────────────────────────────

fn deps(w: &World) -> CheckoutDeps {
    CheckoutDeps {
        backend: Arc::new(EverPayBackend::new(Arc::clone(&w.rail))),
        scope: w.scope.clone(),
        web_url: "http://127.0.0.1:9".to_owned(),
    }
}

async fn deliver(w: &World, deps: &CheckoutDeps, event: &Value) -> notifications::Answer {
    let body = serde_json::to_vec(event).unwrap();
    let now = OffsetDateTime::now_utc();
    let headers = vec![(
        notify::SIGNATURE_HEADER.to_owned(),
        notify::sign(WEBHOOK_SECRET, now.unix_timestamp(), &body),
    )];
    notifications::receive(
        &w.pool,
        deps,
        notifications::Delivery {
            entity: &w.entity,
            audience: NotificationAudience::Platform,
            headers: &headers,
            body: &body,
        },
        now,
    )
    .await
}

// ── A saved card names the payer, not the page ────────────────────────────────────────────────

/// A pending checkout whose payment is a save-a-card page of `payer`, recorded the way
/// `prepare_intent` records one: the checkout's reference is the page, the page row names the
/// payer and the checkout. Returns the checkout id and the page.
async fn a_checkout_on_a_save_page(w: &World, payer: &str) -> (String, String) {
    let id = ulid::Ulid::new().to_string();
    let session = format!("cs_{}", unique("save"));
    let mut conn = w.pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let inserted = checkout_store::insert(
        &mut tx,
        &NewCheckout {
            id: id.clone(),
            public_token: format!("{:0>64}", unique("tok")),
            kind: Kind::Activation,
            account_id: None,
            buyer_email: format!("{}@buyer.test", unique("saved")),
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
            platform_entity: w.entity.to_string(),
            rail: w.scope.rail.to_string(),
            rail_mode: "test".to_owned(),
            rail_ref: session.clone(),
            rail_payer: Some(payer.to_owned()),
            browser_credential: format!("https://pay.test/p/save-method/{session}"),
            idempotency_key: unique("key"),
            request_fingerprint: unique("print"),
            tos_version: ever_now_checkout::LEGAL_VERSIONS.tos.to_owned(),
            privacy_version: ever_now_checkout::LEGAL_VERSIONS.privacy.to_owned(),
            disclosures_version: ever_now_checkout::LEGAL_VERSIONS.disclosures.to_owned(),
            client_ip: None,
            purchase_quote: None,
            engagement_ref: None,
            return_to: None,
            trial_application_id: None,
        },
    )
    .await
    .unwrap();
    assert!(inserted, "a fresh key");
    store::record_session(
        &mut tx,
        &session,
        w.entity.as_str(),
        "save_method",
        payer,
        Some(500),
        Some("USD"),
        Some(&id),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    (id, session)
}

/// Ever Pay's `payer.payment_method_saved`, as it sends it: the payer, never the page.
fn method_saved(payer: &str) -> Value {
    json!({
        "object": "event",
        "id": format!("evt_{}", unique("e")),
        "type": "payer.payment_method_saved",
        "created": "2026-12-12T13:37:26Z",
        "related_object": { "id": payer, "type": "payer", "url": format!("/v1/payers/{payer}") },
        "data": { "object": {
            "id": format!("pm_{}", unique("pm")), "object": "payment_method", "kind": "card",
            "payer": payer, "status": "active"
        } }
    })
}

fn session_answer(session: &str, status: &str) -> Value {
    json!({ "id": session, "object": "hosted_session", "kind": "save_method", "status": status })
}

/// The delivery used to answer `ignored:no-checkout` (no checkout carries a payer as its
/// reference), so a buyer who saved a card waited up to ten minutes for the sweep. It now reads
/// the payer's open checkout back at Ever Pay at once: here the page is not complete yet, so the
/// read-back books nothing and says so.
#[tokio::test]
async fn a_saved_card_reads_back_the_payers_open_checkout_at_once() {
    let Some(w) = world().await else { return };
    let payer = format!("pyr_{}", unique("p"));
    let (checkout, session) = a_checkout_on_a_save_page(&w, &payer).await;
    w.fake.answer(
        &format!("GET /v1/sessions/{session}"),
        200,
        session_answer(&session, "open"),
    );
    let deps = deps(&w);
    let answer = deliver(&w, &deps, &method_saved(&payer)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(
        answer.body["outcome"],
        format!("read-back:{checkout}:deferred"),
        "{answer:?}"
    );
    assert_eq!(
        w.fake.seen("GET", &format!("/v1/sessions/{session}")).len(),
        1,
        "the payer's checkout was read back at Ever Pay"
    );
}

/// The whole path, through the real preparation: a signed-out bid prepared on Ever Pay's rail
/// (payer and save-a-card page created at the fake Ever Pay), the page completed there, and the
/// "method saved" delivery books the bid at once — no sweep involved.
#[tokio::test]
async fn a_saved_card_books_the_bid_it_was_saved_for_at_once() {
    let Some(w) = world().await else { return };
    let seller = unique("saved");
    let mut conn = w.pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    auction::upsert_listing(
        &mut tx,
        &seller,
        Duration::hours(1),
        usd(1_000),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    tx.commit().await.unwrap();
    drop(conn);

    let payer = format!("pyr_{}", unique("p"));
    let session = format!("cs_{}", unique("save"));
    w.fake.answer(
        "POST /v1/payers",
        200,
        json!({ "id": payer, "object": "payer" }),
    );
    w.fake.answer(
        &format!("POST /v1/payers/{payer}/payment_methods/setup_session"),
        200,
        json!({
            "id": session, "object": "hosted_session", "kind": "save_method", "status": "open",
            "url": format!("https://pay.test/p/save-method/{session}")
        }),
    );
    let deps = deps(&w);
    let prepared = ever_now_checkout::prepare::prepare(
        &w.pool,
        &deps,
        &ever_now_checkout::prepare::PrepareRequest {
            kind: Kind::Bid,
            seller: Some(seller.clone()),
            tag: None,
            market: None,
            locale: String::new(),
            handle: None,
            amount: Some(usd(6_500)),
            email: Some(format!("{}@buyer.test", unique("b"))),
            session: None,
            idempotency_key: unique("k"),
            accept: ever_now_checkout::prepare::Accept {
                tos: ever_now_checkout::LEGAL_VERSIONS.tos.to_owned(),
                privacy: ever_now_checkout::LEGAL_VERSIONS.privacy.to_owned(),
            },
            client_ip: None,
            engagement_ref: None,
            return_to: None,
        },
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let checkout = prepared.checkout.id.clone();
    assert_eq!(
        prepared.checkout.rail_ref.as_deref(),
        Some(session.as_str())
    );

    w.fake.answer(
        &format!("GET /v1/sessions/{session}"),
        200,
        session_answer(&session, "complete"),
    );
    let answer = deliver(&w, &deps, &method_saved(&payer)).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    assert_eq!(
        answer.body["outcome"],
        format!("read-back:{checkout}:booked"),
        "{answer:?}"
    );
    let state: String = sqlx::query_scalar("SELECT state FROM checkout_intent WHERE id = $1")
        .bind(&checkout)
        .fetch_one(&w.pool)
        .await
        .unwrap();
    assert_eq!(state, "booked");
}

// ── A card saved before pays: no card page ────────────────────────────────────────────────────

fn active_card_answer() -> Value {
    json!({ "object": "list", "data": [{
        "id": "pm_saved", "object": "payment_method", "status": "active", "kind": "card",
        "brand": "visa", "last4": "4242"
    }] })
}

fn saved_intent(
    w: &World,
    payer: &str,
    payer_is_account: bool,
) -> ever_now_payments_api::PrepareIntent {
    ever_now_payments_api::PrepareIntent {
        entity: w.entity.clone(),
        amount: usd(6_825),
        capture: ever_now_payments_api::CaptureMode::Deferred,
        payer: Some(RailRef::new(rail_key(), payer)),
        payer_contact: format!("{}@buyer.test", unique("c")),
        payer_is_account,
        save_instrument: true,
        descriptor_suffix: None,
        metadata: std::collections::BTreeMap::from([(
            "checkout_id".to_owned(),
            ulid::Ulid::new().to_string(),
        )]),
        idempotency_key: IdempotencyKey::scoped(&rail_key(), &unique("prep")),
    }
}

/// A signed-in payer with an active card is prepared a checkout that card pays: no card page (no
/// second card saved — Ever Pay refuses a fourth a day, so a buyer could buy three times a day),
/// and nothing committed until the buyer presses Pay.
#[tokio::test]
async fn a_signed_in_payer_with_a_saved_card_gets_no_card_page() {
    let Some(w) = world().await else { return };
    let payer = format!("pyr_{}", unique("p"));
    w.fake.answer(
        &format!("GET /v1/payers/{payer}/payment_methods"),
        200,
        active_card_answer(),
    );
    let prepared = w
        .rail
        .prepare_intent(saved_intent(&w, &payer, true))
        .await
        .expect("prepared");
    assert!(
        prepared.reference.id.starts_with(store::SAVED_PREFIX),
        "{:?}",
        prepared.reference
    );
    assert_eq!(prepared.browser_credential.expose(), "saved:visa:4242");
    assert!(
        w.fake
            .seen(
                "POST",
                &format!("/v1/payers/{payer}/payment_methods/setup_session")
            )
            .is_empty(),
        "no card page was opened"
    );
    // Not a commitment until the buyer's Pay: the read-back awaits the payer.
    let inspected = w
        .rail
        .inspect(&w.entity, &prepared.reference)
        .await
        .expect("inspect");
    assert_eq!(inspected.status, InspectedStatus::AwaitingPayer);
    let mut conn = w.pool.acquire().await.unwrap();
    assert!(
        store::confirm_saved(&mut conn, &prepared.reference.id, OffsetDateTime::now_utc())
            .await
            .unwrap()
    );
    drop(conn);
    let inspected = w
        .rail
        .inspect(&w.entity, &prepared.reference)
        .await
        .expect("inspect");
    assert_eq!(inspected.status, InspectedStatus::Held);

    // The card the sheet named is what pays: removed since, and another card active instead, the
    // checkout no longer reads as paid.
    w.fake.answer(
        &format!("GET /v1/payers/{payer}/payment_methods"),
        200,
        json!({ "object": "list", "data": [{
            "id": "pm_other", "object": "payment_method", "status": "active", "kind": "card",
            "brand": "mastercard", "last4": "4444"
        }] }),
    );
    let inspected = w
        .rail
        .inspect(&w.entity, &prepared.reference)
        .await
        .expect("inspect");
    assert!(
        matches!(inspected.status, InspectedStatus::Failed { .. }),
        "{:?}",
        inspected.status
    );
}

/// An address typed at a signed-out checkout is no proof of who is paying: even when the rail
/// knows a payer for it, and that payer has a card, the card page is what pays.
#[tokio::test]
async fn a_signed_out_checkout_never_pays_with_a_saved_card() {
    let Some(w) = world().await else { return };
    let payer = format!("pyr_{}", unique("p"));
    let session = format!("cs_{}", unique("save"));
    w.fake.answer(
        &format!("GET /v1/payers/{payer}/payment_methods"),
        200,
        active_card_answer(),
    );
    w.fake.answer(
        &format!("POST /v1/payers/{payer}/payment_methods/setup_session"),
        200,
        json!({
            "id": session, "object": "hosted_session", "kind": "save_method", "status": "open",
            "url": format!("https://pay.test/p/save-method/{session}")
        }),
    );
    let prepared = w
        .rail
        .prepare_intent(saved_intent(&w, &payer, false))
        .await
        .expect("prepared");
    assert_eq!(prepared.reference.id, session);
    assert!(
        w.fake
            .seen("GET", &format!("/v1/payers/{payer}/payment_methods"))
            .is_empty(),
        "a signed-out checkout does not even look for a saved card"
    );
}

/// A signed-in buyer (with a stranger beside them) whose payer holds an active card, and the bid
/// checkout the real preparation made for them: a saved-card checkout awaiting their Pay.
struct SavedBid {
    deps: CheckoutDeps,
    checkout: ever_now_checkout::store::CheckoutRow,
    buyer: ever_now_auth::Account,
    stranger: ever_now_auth::Account,
    payer: String,
}

async fn a_saved_card_bid(w: &World) -> SavedBid {
    let seller = unique("svd");
    let mut conn = w.pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    auction::upsert_listing(
        &mut tx,
        &seller,
        Duration::hours(1),
        usd(1_000),
        Duration::ZERO,
        false,
    )
    .await
    .expect("listing");
    let (buyer, _) =
        ever_now_auth::find_or_create_account(&mut tx, &format!("{}@buyer.test", unique("b")))
            .await
            .expect("buyer");
    let (stranger, _) =
        ever_now_auth::find_or_create_account(&mut tx, &format!("{}@buyer.test", unique("s")))
            .await
            .expect("stranger");
    tx.commit().await.unwrap();
    let payer = format!("pyr_{}", unique("p"));
    store::remember_party(&mut conn, w.entity.as_str(), Role::Payer, &buyer.id, &payer)
        .await
        .unwrap();
    drop(conn);
    w.fake.answer(
        &format!("GET /v1/payers/{payer}/payment_methods"),
        200,
        active_card_answer(),
    );

    let deps = deps(w);
    let prepared = ever_now_checkout::prepare::prepare(
        &w.pool,
        &deps,
        &ever_now_checkout::prepare::PrepareRequest {
            kind: Kind::Bid,
            seller: Some(seller.clone()),
            tag: None,
            market: None,
            locale: String::new(),
            handle: None,
            amount: Some(usd(6_500)),
            email: None,
            session: Some(buyer.clone()),
            idempotency_key: unique("k"),
            accept: ever_now_checkout::prepare::Accept {
                tos: ever_now_checkout::LEGAL_VERSIONS.tos.to_owned(),
                privacy: ever_now_checkout::LEGAL_VERSIONS.privacy.to_owned(),
            },
            client_ip: None,
            engagement_ref: None,
            return_to: None,
        },
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("prepare")
    .expect("quoted");
    let checkout = prepared.checkout;
    assert!(
        checkout
            .rail_ref
            .as_deref()
            .is_some_and(|reference| reference.starts_with(store::SAVED_PREFIX)),
        "{:?}",
        checkout.rail_ref
    );

    SavedBid {
        deps,
        checkout,
        buyer,
        stranger,
        payer,
    }
}

/// The whole path through the real preparation and the buyer's Pay: the checkout awaits their
/// Pay, another account's confirm is refused, and the buyer's own confirm books the bid at once.
#[tokio::test]
async fn a_signed_in_buyers_pay_with_a_saved_card_books_the_bid() {
    let Some(w) = world().await else { return };
    let SavedBid {
        deps,
        checkout,
        buyer,
        stranger,
        ..
    } = a_saved_card_bid(&w).await;

    let refused = ever_now_checkout::saved::confirm(
        &w.pool,
        &deps,
        &checkout.id,
        &checkout.public_token,
        &stranger.id,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("confirm");
    assert_eq!(
        refused,
        Err(ever_now_checkout::saved::ConfirmRefusal::NotFound),
        "another account cannot spend the buyer's card"
    );

    let booked = ever_now_checkout::saved::confirm(
        &w.pool,
        &deps,
        &checkout.id,
        &checkout.public_token,
        &buyer.id,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("confirm")
    .expect("the buyer's own confirm");
    assert_eq!(booked.state, "booked");
}

/// A card removed between the sheet and the Pay cannot pay: the confirm voids the checkout and
/// says to use another card, so nothing confirmed lingers to be booked later beside the purchase
/// the buyer makes instead.
#[tokio::test]
async fn a_pay_with_a_saved_card_removed_since_is_refused_and_voids_the_checkout() {
    let Some(w) = world().await else { return };
    let SavedBid {
        deps,
        checkout,
        buyer,
        payer,
        ..
    } = a_saved_card_bid(&w).await;
    w.fake.answer(
        &format!("GET /v1/payers/{payer}/payment_methods"),
        200,
        json!({ "object": "list", "data": [] }),
    );

    let refused = ever_now_checkout::saved::confirm(
        &w.pool,
        &deps,
        &checkout.id,
        &checkout.public_token,
        &buyer.id,
        OffsetDateTime::now_utc(),
    )
    .await
    .expect("confirm");
    assert!(
        matches!(refused, Err(ever_now_checkout::saved::ConfirmRefusal::Conflict(ref why)) if why.contains("another card")),
        "{refused:?}"
    );
    let reference = RailRef::new(rail_key(), checkout.rail_ref.clone().expect("a payment"));
    let inspected = w
        .rail
        .inspect(&w.entity, &reference)
        .await
        .expect("inspect");
    assert_eq!(
        inspected.status,
        InspectedStatus::Cancelled,
        "voided at once"
    );
}

/// Only the payer's OWN open pages are read: another payer's saved card, and a page its checkout
/// abandoned, reach no checkout and are answered as before.
#[tokio::test]
async fn a_saved_card_reaches_no_other_payers_checkout_nor_an_abandoned_page() {
    let Some(w) = world().await else { return };
    let payer = format!("pyr_{}", unique("p"));
    let (_checkout, session) = a_checkout_on_a_save_page(&w, &payer).await;
    let deps = deps(&w);

    let stranger = deliver(&w, &deps, &method_saved(&format!("pyr_{}", unique("q")))).await;
    assert_eq!(
        stranger.body["outcome"], "ignored:no-checkout",
        "{stranger:?}"
    );

    let mut conn = w.pool.acquire().await.unwrap();
    store::void_session(&mut conn, &session).await.unwrap();
    drop(conn);
    let abandoned = deliver(&w, &deps, &method_saved(&payer)).await;
    assert_eq!(
        abandoned.body["outcome"], "ignored:no-checkout",
        "{abandoned:?}"
    );
    assert!(
        w.fake
            .seen("GET", &format!("/v1/sessions/{session}"))
            .is_empty(),
        "nothing was read back for either"
    );
}

fn charge_failed(flow_id: &str) -> Value {
    json!({
        "object": "event",
        "id": format!("evt_{}", unique("e")),
        "type": "charge.failed",
        "created": "2026-11-07T00:00:00Z",
        "data": { "object": {
            "id": "chg_auth", "kind": "authorize", "flow": flow_id,
            "failure": { "code": "card_declined" }
        } }
    })
}

/// When the refused flow cannot be closed, the delivery FAILS, so Ever Pay sends it again;
/// the redelivery records nothing twice (`inbox:duplicate`) and closes the flow.
#[tokio::test]
async fn a_decline_whose_flow_cannot_be_closed_is_delivered_again() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_declined(&w, &flow_id);
    w.fake.script(
        &format!("POST /v1/flows/{flow_id}/close"),
        vec![
            (
                503,
                json!({ "slug": "rail_unavailable", "detail": "try again" }),
            ),
            (200, flow(&flow_id, "closed", "0.00", &json!({}))),
        ],
    );
    let deps = deps(&w);
    let event = charge_failed(&flow_id);
    let first = deliver(&w, &deps, &event).await;
    assert_eq!(
        first.status, 500,
        "a failed close must fail the delivery: {first:?}"
    );
    let again = deliver(&w, &deps, &event).await;
    assert_eq!(again.status, 200, "{again:?}");
    assert_eq!(again.body["outcome"], "inbox:duplicate", "{again:?}");
    assert_eq!(
        w.fake
            .seen("POST", &format!("/v1/flows/{flow_id}/close"))
            .len(),
        2,
        "the close was tried again on the redelivery"
    );
}

/// A decline whose flow's final capture is still pending is not "not failed": it is
/// answered later, so Ever Pay asks again once the money is decided.
#[tokio::test]
async fn a_decline_whose_final_capture_is_pending_is_answered_later() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_declined(&w, &flow_id);
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [{
            "id": "rsv_ci", "payer": "pyr_ci", "payee": "pye_ci", "flow": flow_id,
            "amount": money("2.10"), "status": "authorized"
        }] }),
    );
    let answer = deliver(&w, &deps(&w), &charge_failed(&flow_id)).await;
    assert_eq!(answer.status, 409, "{answer:?}");
    assert_eq!(answer.body["why"], "capture-pending", "{answer:?}");
}

// ── Refunds in flight and closed flows ──────────────────────────────────────────────────────────────────────────────

/// Item 3: a PARTIAL refund recorded on a flow does not turn its decline into a cancellation —
/// only a refund of the whole sale does.
#[tokio::test]
async fn a_partial_refund_does_not_hide_a_decline() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_declined(&w, &flow_id);
    let mut conn = w.pool.acquire().await.unwrap();
    store::record_refund(&mut conn, &unique("rf"), "", &flow_id, None, 30)
        .await
        .unwrap();
    drop(conn);
    let read = inspect(&w, &flow_id).await.expect("inspect");
    assert!(
        matches!(read.status, InspectedStatus::Failed { .. }),
        "$0.30 of $2.10 refunded hid the decline: {read:?}"
    );
}

/// Item 3: a refund CLAIM is not a refund — one that will be refused must not drop the decline.
#[tokio::test]
async fn a_refund_claim_alone_does_not_hide_a_decline() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_declined(&w, &flow_id);
    let mut conn = w.pool.acquire().await.unwrap();
    store::claim_refund(&mut conn, &flow_id, &unique("rf"), 210, 210)
        .await
        .unwrap();
    drop(conn);
    let read = inspect(&w, &flow_id).await.expect("inspect");
    assert!(
        matches!(read.status, InspectedStatus::Failed { .. }),
        "an unrecorded claim hid the decline: {read:?}"
    );
}

/// A flow closed at zero that captured nothing: a PARTIAL refund is refused (and its claim given
/// back) until a ledger adjustment for the remainder exists; the whole sale is returned as never
/// taken.
#[tokio::test]
async fn a_partial_refund_of_a_flow_that_took_nothing_is_refused() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "closed", "0.00", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        json!({ "data": [] }),
    );
    let refund = |amount: i64| RefundRequest {
        entity: w.entity.clone(),
        capture: RailRef::new(rail_key(), &flow_id),
        amount: usd(amount),
        idempotency_key: IdempotencyKey::scoped(&rail_key(), &unique("rf")),
    };
    let partial = w.rail.refund(refund(100)).await;
    assert!(
        matches!(&partial, Err(RailError::Permanent { message }) if message.contains("partial refund")),
        "{partial:?}"
    );
    let held: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund_claim
          WHERE flow_id = $1",
    )
    .bind(&flow_id)
    .fetch_one(&w.pool)
    .await
    .unwrap();
    assert_eq!(held, 0, "the refused partial refund gave its claim back");
    let whole = w
        .rail
        .refund(refund(210))
        .await
        .expect("the whole sale, never taken");
    assert_eq!(whole.status, ever_now_payments_api::RefundStatus::Settled);
}

/// Item 2: a refund outlives the client's ordinary 20 s limit — Ever Pay bounds its own rail call
/// at 60 s — so the per-flow refund lock is held until Ever Pay has actually answered.
#[tokio::test]
async fn a_refund_waits_for_ever_pay_past_the_ordinary_timeout() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "closed", "2.10", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        json!({ "data": [charge(&capture, "capture", "succeeded", "2.10", 210)] }),
    );
    let route = format!("POST /v1/charges/{capture}/refund");
    w.fake.answer(
        &route,
        200,
        json!({ "id": "rf_slow", "amount": money("1.00"), "status": "succeeded" }),
    );
    w.fake.slow(&route, StdDuration::from_secs(23));
    let refunded = w
        .rail
        .refund(RefundRequest {
            entity: w.entity.clone(),
            capture: RailRef::new(rail_key(), &flow_id),
            amount: usd(100),
            idempotency_key: IdempotencyKey::scoped(&rail_key(), &unique("rf")),
        })
        .await;
    assert!(
        refunded.is_ok(),
        "a refund Ever Pay answered after 23 s was given up: {refunded:?}"
    );
}

/// Item 5: on a retry, a sale that can no longer be priced is NOT final while an earlier send may
/// still be opening its flow at Ever Pay — only once that send cannot be running.
#[tokio::test]
async fn an_unpriceable_retry_waits_while_an_earlier_send_may_run() {
    let Some(w) = world().await else { return };
    for (last_sent, is_final) in [
        (Duration::seconds(30), false),
        (Duration::minutes(10), true),
    ] {
        let (request, body) = a_sale(&w).await;
        a_retried_opening(&w, &request, &body, Some(last_sent), last_sent).await;
        // The sale cannot be priced any more (it is gone from the directory).
        w.sales
            .0
            .lock()
            .unwrap()
            .remove(request.idempotency_key.as_str());
        w.fake.answer("GET /v1/flows", 200, json!({ "data": [] }));
        let answer = w.rail.capture(request).await;
        if is_final {
            assert!(
                matches!(answer, Err(RailError::Permanent { .. })),
                "last sent {last_sent} ago: {answer:?}"
            );
        } else {
            assert!(
                matches!(answer, Err(RailError::Retryable { .. })),
                "last sent {last_sent} ago, it may still be running: {answer:?}"
            );
        }
    }
}

/// Item 5: a 2xx open this client cannot read may have opened the flow — a retry, never final.
#[tokio::test]
async fn an_unreadable_open_answer_is_a_retry() {
    let Some(w) = world().await else { return };
    let (request, _) = a_sale(&w).await;
    w.fake.answer(
        "POST /v1/flows",
        200,
        json!({ "something": "else entirely" }),
    );
    let answer = w.rail.capture(request).await;
    assert!(
        matches!(answer, Err(RailError::Retryable { .. })),
        "{answer:?}"
    );
}

/// Item 7: only `flow_reference_in_use` is a reference conflict. Any other `409` is what it says:
/// not adopted, and no flow is looked up for it.
#[tokio::test]
async fn a_conflict_other_than_reference_in_use_is_not_adopted() {
    let Some(w) = world().await else { return };
    let (request, body) = a_sale(&w).await;
    let key = request.idempotency_key.as_str().to_owned();
    w.fake.answer(
        "POST /v1/flows",
        409,
        json!({ "slug": "payee_not_ready", "detail": "the payee cannot receive yet" }),
    );
    w.fake.answer(
        "GET /v1/flows",
        200,
        json!({ "data": [flow_for(&format!("flow_{}", unique("bystander")), &body, &key)] }),
    );
    let answer = w.rail.capture(request).await;
    assert!(
        matches!(answer, Err(RailError::Permanent { .. })),
        "{answer:?}"
    );
    assert!(
        w.fake.seen("GET", "/v1/flows").is_empty(),
        "a flow was looked up for it"
    );
}

// ── Refund legs whose outcome is unknown ─────────────────────────────────────────────────────────────────────────────

/// A flow closed at $2.10 whose capture `capture` holds it all, with the payer's reservations
/// empty: what a refund reads before it plans.
fn script_closed_captured(w: &World, flow_id: &str, charges: &Value) {
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(flow_id, "closed", "2.10", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        charges.clone(),
    );
}

fn refund_of(w: &World, flow_id: &str, amount: i64, key: &str) -> RefundRequest {
    RefundRequest {
        entity: w.entity.clone(),
        capture: RailRef::new(rail_key(), flow_id),
        amount: usd(amount),
        idempotency_key: IdempotencyKey::scoped(&rail_key(), key),
    }
}

/// Blocker: a leg whose outcome is unknown (`refund_pending`) is sent again EXACTLY as it went —
/// same charge, amount and key — even after the flow captured again. Re-planning newest-first
/// would put the retry on the NEW charge: a second refund under a new key.
#[tokio::test]
async fn a_pending_refund_leg_is_sent_again_exactly_never_replanned() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let (first, newer) = (
        format!("chg_{}", unique("a")),
        format!("chg_{}", unique("b")),
    );
    script_closed_captured(
        &w,
        &flow_id,
        &json!({ "data": [charge(&first, "capture", "succeeded", "2.10", 210)] }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{first}/refund"),
        409,
        json!({ "slug": "refund_pending", "detail": "the outcome is not known yet" }),
    );
    let key = unique("rf");
    let answer = w.rail.refund(refund_of(&w, &flow_id, 100, &key)).await;
    assert!(
        matches!(answer, Err(RailError::Retryable { .. })),
        "{answer:?}"
    );

    // Meanwhile the flow captured again: a newer charge, listed LAST, as Ever Pay lists a flow's
    // charges (oldest first). A re-plan takes the newest first — that newer charge.
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        json!({ "data": [
            charge(&first, "capture", "succeeded", "2.10", 210),
            charge(&newer, "capture", "succeeded", "0.50", 50),
        ] }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{first}/refund"),
        200,
        json!({ "id": "rf_first", "amount": money("1.00"), "status": "succeeded" }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{newer}/refund"),
        200,
        json!({ "id": "rf_newer", "amount": money("0.50"), "status": "succeeded" }),
    );
    w.rail
        .refund(refund_of(&w, &flow_id, 100, &key))
        .await
        .expect("the retry");
    let sent = w.fake.seen("POST", &format!("/v1/charges/{first}/refund"));
    assert_eq!(sent.len(), 2, "the pending leg was not sent again");
    assert_eq!(sent[0].idempotency_key, sent[1].idempotency_key);
    assert_eq!(sent[0].body, sent[1].body, "the same amount");
    assert!(
        w.fake
            .seen("POST", &format!("/v1/charges/{newer}/refund"))
            .is_empty(),
        "the retry was re-planned onto the newer charge"
    );
    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(store::refunded_minor(&mut conn, &first).await.unwrap(), 100);
}

/// Blocker: while one refund of a flow has a leg out with its outcome unknown, every OTHER refund
/// of that flow waits — planning now would count the pending money as still refundable.
#[tokio::test]
async fn another_refund_of_the_flow_waits_while_a_leg_is_pending() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    script_closed_captured(
        &w,
        &flow_id,
        &json!({ "data": [charge(&capture, "capture", "succeeded", "2.10", 210)] }),
    );
    let route = format!("POST /v1/charges/{capture}/refund");
    w.fake.answer(
        &route,
        409,
        json!({ "slug": "refund_pending", "detail": "the outcome is not known yet" }),
    );
    let blocking = unique("rf");
    let pending = w.rail.refund(refund_of(&w, &flow_id, 100, &blocking)).await;
    assert!(
        matches!(pending, Err(RailError::Retryable { .. })),
        "{pending:?}"
    );
    let other = w
        .rail
        .refund(refund_of(&w, &flow_id, 50, &unique("rf")))
        .await;
    // The wait names the refund it waits for, its charge and the mark's age.
    assert!(
        matches!(&other, Err(RailError::Retryable { message })
            if message.contains(&scoped_key(&blocking))
                && message.contains(&capture)
                && message.contains("undecided at Ever Pay for ")),
        "{other:?}"
    );
    assert_eq!(
        w.fake
            .seen("POST", &format!("/v1/charges/{capture}/refund"))
            .len(),
        1,
        "another refund was planned while a leg of the flow was undecided"
    );
}

/// Item 2: a 2xx refund answer this client cannot read may be a refund that was made — it keeps
/// its claim and its mark, and the same key is asked again.
#[tokio::test]
async fn an_unreadable_refund_answer_is_a_retry_that_keeps_the_claim() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    script_closed_captured(
        &w,
        &flow_id,
        &json!({ "data": [charge(&capture, "capture", "succeeded", "2.10", 210)] }),
    );
    let route = format!("POST /v1/charges/{capture}/refund");
    w.fake.answer(&route, 200, json!({ "not": "a refund" }));
    let key = unique("rf");
    let answer = w.rail.refund(refund_of(&w, &flow_id, 100, &key)).await;
    assert!(
        matches!(answer, Err(RailError::Retryable { .. })),
        "{answer:?}"
    );
    let held: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund_claim
          WHERE flow_id = $1",
    )
    .bind(&flow_id)
    .fetch_one(&w.pool)
    .await
    .unwrap();
    assert_eq!(
        held, 100,
        "the claim of a refund that may have happened was given back"
    );
    w.fake.answer(
        &route,
        200,
        json!({ "id": "rf_read", "amount": money("1.00"), "status": "succeeded" }),
    );
    w.rail
        .refund(refund_of(&w, &flow_id, 100, &key))
        .await
        .expect("the retry");
    let sent = w
        .fake
        .seen("POST", &format!("/v1/charges/{capture}/refund"));
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].idempotency_key, sent[1].idempotency_key);
}

/// Item 3: another refund's CLAIM is not money returned, so it does not make a partial refund the
/// last one. On a flow that captured nothing, $1.80 of $2.10 with $0.30 merely claimed elsewhere
/// is a partial refund — refused — not a cancellation that books $1.80 as never taken.
#[tokio::test]
async fn another_refunds_claim_does_not_make_a_partial_refund_the_last() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    script_closed_captured(&w, &flow_id, &json!({ "data": [] }));
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "closed", "0.00", &json!({})),
    );
    let mut conn = w.pool.acquire().await.unwrap();
    store::claim_refund(&mut conn, &flow_id, &unique("parked"), 30, 210)
        .await
        .unwrap();
    drop(conn);
    let answer = w
        .rail
        .refund(refund_of(&w, &flow_id, 180, &unique("rf")))
        .await;
    assert!(
        matches!(&answer, Err(RailError::Permanent { message }) if message.contains("partial refund")),
        "{answer:?}"
    );
    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(
        store::refunded_total(&mut conn, &flow_id).await.unwrap(),
        0,
        "nothing may be booked as never taken"
    );
}

/// `409 refund_stuck`: another refund on the charge needs an operator, NO refund was
/// made for this request, and the answer is kept under its key. It is permanent for the leg: the
/// mark is removed (nothing is pending, so the flow's other refunds are not held up), and the
/// claim is given back because nothing moved under this key. A retry would only get the same
/// answer, so it is never a retry.
#[tokio::test]
async fn a_stuck_refund_is_permanent_and_holds_nothing_back() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    script_closed_captured(
        &w,
        &flow_id,
        &json!({ "data": [charge(&capture, "capture", "succeeded", "2.10", 210)] }),
    );
    let route = format!("POST /v1/charges/{capture}/refund");
    w.fake.answer(
        &route,
        409,
        json!({ "slug": "refund_stuck", "detail": "another refund on the charge needs an operator" }),
    );
    let answer = w
        .rail
        .refund(refund_of(&w, &flow_id, 100, &unique("rf")))
        .await;
    assert!(
        matches!(&answer, Err(RailError::Permanent { message }) if message.contains("refund_stuck")),
        "{answer:?}"
    );
    let (held, pending): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund_claim
                  WHERE flow_id = $1),
                (SELECT COUNT(*) FROM p_payments_ever_pay.refund_pending WHERE flow_id = $1)",
    )
    .bind(&flow_id)
    .fetch_one(&w.pool)
    .await
    .unwrap();
    assert_eq!(held, 0, "a claim under which nothing moved was kept");
    assert_eq!(pending, 0, "a refund that was not made was left pending");

    // The flow's next refund is not held up by it.
    w.fake.answer(
        &route,
        200,
        json!({ "id": "rf_after", "amount": money("0.50"), "status": "succeeded" }),
    );
    w.rail
        .refund(refund_of(&w, &flow_id, 50, &unique("rf")))
        .await
        .expect("the next refund of the flow goes through");
}

// ── A refund refused part way ───────────────────────────────────────────────────

fn decimal(minor: i64) -> String {
    format!("{}.{:02}", minor / 100, minor % 100)
}

async fn rail_job(pool: &PgPool, movement_key: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT id FROM ever_now_job WHERE kind = 'money.rail' AND payload->>'movement_key' = $1",
    )
    .bind(movement_key)
    .fetch_one(pool)
    .await
    .unwrap_or_else(|error| panic!("no rail job for `{movement_key}`: {error}"))
}

/// A sale on this rail whose buyer cancelled before its start, with the refund job queued.
struct Cancelled {
    buyer: String,
    seller: String,
    flow_id: String,
    refund: String,
    job: i64,
    amount: i64,
}

/// The sale is booked through the real auction plugin and ledger. Its capture is taken by a
/// stand-in rail under THIS rail's name (opening a flow is not what is under test), and the
/// capture's handle is then the flow this rail records — what Ever Pay's capture answers.
async fn a_cancelled_sale(w: &World, label: &str) -> Cancelled {
    let stand_in = Arc::new(FakeRail::named(rail_key()));
    let capturing = RailContext {
        rail: Arc::clone(&stand_in) as Arc<dyn PaymentRail>,
        outcomes: vec![Arc::clone(&stand_in) as Arc<dyn RailOutcomes>],
        checkout: None,
    };
    let seller = unique(&format!("w{label}"));
    let buyer = ulid::Ulid::new().to_string();
    let mut conn = w.pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    auction::upsert_listing(
        &mut tx,
        &seller,
        Duration::hours(4),
        usd(6_000),
        Duration::hours(3),
        true,
    )
    .await
    .expect("listing");
    tx.commit().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let placed = service::place_bid(
        &mut tx,
        &seller,
        &engine::BidRequest {
            bidder: buyer.clone(),
            amount: usd(6_000),
            idempotency_key: unique("k"),
            rail_hold: None,
            buyer_fee: None,
        },
        OffsetDateTime::now_utc(),
        &engine::AuctionPolicy::defaults(),
    )
    .await
    .expect("bid");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        &w.scope,
        &placed.effects,
    )
    .await
    .expect("apply");
    tx.commit().await.unwrap();
    let slot_id = placed.response["slot_id"].as_str().unwrap().to_owned();
    let capture_ref: String =
        sqlx::query_scalar("SELECT capture_ref FROM p_auction.slot WHERE id = $1")
            .bind(&slot_id)
            .fetch_one(&mut *conn)
            .await
            .unwrap();
    drop(conn);
    let capture = engine::capture_movement_key(&capture_ref);
    let job = rail_job(&w.pool, &capture).await;
    let report = run_one(&w.pool, &w.scope, &capturing, job)
        .await
        .expect("the dispatcher runs");
    assert_eq!(report.completed, 1, "the capture: {report:?}");

    let mut conn = w.pool.acquire().await.unwrap();
    let mut tx = conn.begin().await.unwrap();
    let cancelled = service::cancel_before_start(&mut tx, &slot_id, &buyer)
        .await
        .expect("cancelled before its start");
    ever_now_plugin_host::apply(
        &mut tx,
        AUCTION.id,
        AUCTION.capabilities,
        &w.scope,
        &cancelled.effects,
    )
    .await
    .expect("apply");
    let pending = auction::lock_slot(&mut tx, &slot_id)
        .await
        .unwrap()
        .expect("the slot");
    let refund = engine::cancellation_refund_money(&pending.pending).movement_key();
    tx.commit().await.unwrap();
    drop(conn);
    let job = rail_job(&w.pool, &refund).await;
    let amount: i64 = sqlx::query_scalar(
        "SELECT (payload->'command'->'Refund'->'amount'->>'minor')::BIGINT FROM ever_now_job
          WHERE id = $1",
    )
    .bind(job)
    .fetch_one(&w.pool)
    .await
    .expect("the refund's amount");
    let flow_id = a_flow_movement(w, amount).await;
    sqlx::query("UPDATE ever_now_rail_call SET rail_ref = $2 WHERE movement_key = $1")
        .bind(&capture)
        .bind(&flow_id)
        .execute(&w.pool)
        .await
        .unwrap();
    Cancelled {
        buyer,
        seller,
        flow_id,
        refund,
        job,
        amount,
    }
}

/// This sale's postings: the buyer's and the seller's accounts only.
async fn postings(w: &World, sale: &Cancelled) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM ledger_posting p JOIN ledger_account a ON a.id = p.account_id
          WHERE strpos(a.key, $1) > 0 OR strpos(a.key, $2) > 0",
    )
    .bind(&sale.buyer)
    .bind(&sale.seller)
    .fetch_one(&w.pool)
    .await
    .unwrap()
}

async fn refund_call(w: &World, sale: &Cancelled) -> (String, Option<String>) {
    sqlx::query_as("SELECT state, last_error FROM ever_now_rail_call WHERE movement_key = $1")
        .bind(&sale.refund)
        .fetch_one(&w.pool)
        .await
        .expect("the refund's rail call")
}

/// Two captures; the first leg is refunded, the second is refused for
/// good with `answer`. The refund is a retry, the job parks at the cap, and the optimistic refund
/// entry is never reversed — the buyer did get the first leg's money back. The first leg stays
/// recorded, the claim stays held, and the parked job says why.
async fn a_refund_refused_part_way_parks_and_reverses_nothing(answer: u16, slug: &str) {
    let Some(w) = world().await else { return };
    let sale = a_cancelled_sale(&w, slug).await;
    let (newer, older) = (
        format!("chg_{}", unique("new")),
        format!("chg_{}", unique("old")),
    );
    let first = sale.amount / 2;
    let second = sale.amount - first;
    script_closed_captured(
        &w,
        &sale.flow_id,
        // As Ever Pay lists them: oldest first. The plan takes the newest first.
        &json!({ "data": [
            charge(&older, "capture", "succeeded", &decimal(second), second),
            charge(&newer, "capture", "succeeded", &decimal(first), first),
        ] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{}", sale.flow_id),
        200,
        flow(&sale.flow_id, "closed", &decimal(sale.amount), &json!({})),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{newer}/refund"),
        200,
        json!({ "id": "rf_newer", "amount": money(&decimal(first)), "status": "succeeded" }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{older}/refund"),
        answer,
        json!({ "slug": slug, "detail": "refused for good" }),
    );
    let context = ever_pay_context(&w);
    let before = postings(&w, &sale).await;

    let report = run_one(&w.pool, &w.scope, &context, sale.job)
        .await
        .expect("a run");
    // What matters most first: nothing reversed, and the call not recorded as failed for good.
    assert_eq!(
        postings(&w, &sale).await,
        before,
        "the optimistic refund entry was reversed although money moved: {report:?}"
    );
    let (state, error) = refund_call(&w, &sale).await;
    assert_eq!(state, "in_flight", "{error:?}");
    assert_eq!(
        (report.released, report.completed, report.parked),
        (1, 0, 0),
        "a leg refused after money moved was not a retry: {report:?}"
    );
    let error = error.unwrap_or_default();
    assert!(
        error.contains(&older) && error.contains(&format!("moved {first} minor")),
        "{error}"
    );

    // The last attempt the cap allows: refused again, it parks.
    sqlx::query("UPDATE ever_now_rail_call SET attempts = $2 WHERE movement_key = $1")
        .bind(&sale.refund)
        .bind(ever_now_worker::rail::MAX_ATTEMPTS - 1)
        .execute(&w.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE ever_now_job SET run_at = now(), claimed_at = NULL WHERE id = $1")
        .bind(sale.job)
        .execute(&w.pool)
        .await
        .unwrap();
    let report = run_one(&w.pool, &w.scope, &context, sale.job)
        .await
        .expect("a run");
    assert_eq!(report.parked, 1, "{report:?}");
    assert_eq!(refund_call(&w, &sale).await.0, "parked");
    let parked: String = sqlx::query_scalar("SELECT last_error FROM ever_now_job WHERE id = $1")
        .bind(sale.job)
        .fetch_one(&w.pool)
        .await
        .unwrap();
    assert!(
        parked.contains(&older) && parked.contains("never reversed"),
        "{parked}"
    );

    assert_eq!(
        postings(&w, &sale).await,
        before,
        "the optimistic refund entry was reversed although money moved"
    );
    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(
        store::refunded_minor(&mut conn, &newer).await.unwrap(),
        first
    );
    assert_eq!(store::refunded_minor(&mut conn, &older).await.unwrap(), 0);
    drop(conn);
    let held: i64 = sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund_claim
          WHERE flow_id = $1",
    )
    .bind(&sale.flow_id)
    .fetch_one(&w.pool)
    .await
    .unwrap();
    assert_eq!(
        held, sale.amount,
        "the claim on money that moved was given back"
    );
    assert_eq!(
        w.fake
            .seen("POST", &format!("/v1/charges/{newer}/refund"))
            .len(),
        1,
        "the refunded leg was sent again"
    );
    let refused = w.fake.seen("POST", &format!("/v1/charges/{older}/refund"));
    assert_eq!(refused.len(), 2);
    assert_eq!(
        refused[0].idempotency_key, refused[1].idempotency_key,
        "the refused leg was asked again under another key"
    );
}

#[tokio::test]
async fn a_refund_stuck_after_a_leg_moved_parks_and_reverses_nothing() {
    a_refund_refused_part_way_parks_and_reverses_nothing(409, "refund_stuck").await;
}

#[tokio::test]
async fn a_refund_declined_after_a_leg_moved_parks_and_reverses_nothing() {
    a_refund_refused_part_way_parks_and_reverses_nothing(402, "card_declined").await;
}

// ── Parked refunds and the replay window ──────────────────────────────────────────────────────────────────────────────

fn scoped_key(key: &str) -> String {
    IdempotencyKey::scoped(&rail_key(), key).as_str().to_owned()
}

fn ever_pay_context(w: &World) -> RailContext {
    RailContext {
        rail: Arc::clone(&w.rail) as Arc<dyn PaymentRail>,
        outcomes: Vec::new(),
        checkout: None,
    }
}

/// As a worker that died right after a leg left it: refund `key` holds a claim of `claim` on the
/// flow and has `minor` recorded as returned from `charge`.
async fn already_moved(w: &World, flow_id: &str, key: &str, claim: i64, charge: &str, minor: i64) {
    let mut conn = w.pool.acquire().await.unwrap();
    let sale: i64 = store::movement(&mut conn, flow_id)
        .await
        .unwrap()
        .expect("the flow's movement")
        .amount_minor;
    assert!(matches!(
        store::claim_refund(&mut conn, flow_id, key, claim, sale)
            .await
            .unwrap(),
        store::RefundClaim::Held { .. }
    ));
    store::record_refund(
        &mut conn,
        key,
        charge,
        flow_id,
        Some(&format!("rf_{charge}")),
        minor,
    )
    .await
    .unwrap();
}

async fn claim_of(w: &World, key: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT COALESCE(SUM(amount_minor), 0)::BIGINT FROM p_payments_ever_pay.refund_claim
          WHERE idempotency_key = $1",
    )
    .bind(key)
    .fetch_one(&w.pool)
    .await
    .unwrap()
}

async fn marks_on(w: &World, flow_id: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM p_payments_ever_pay.refund_pending WHERE flow_id = $1")
        .bind(flow_id)
        .fetch_one(&w.pool)
        .await
        .unwrap()
}

fn parked_for_an_operator(
    answer: &Result<ever_now_payments_api::RailRefund, RailError>,
    moved: i64,
) -> bool {
    matches!(answer, Err(RailError::Retryable { message })
        if message.contains(&format!("moved {moved} minor")) && message.contains("never reversed"))
}

/// Item 1: once money moved under a key, a PLANNING refusal of the rest is a park, never
/// permanent. Captures of 30 and 30 on a sale of 100: K1 (50) returned the newer capture's 30, and
/// its worker died before the next leg's mark; K2 (30) then took the older one's. K1's retry finds
/// 20 no capture covers on a flow still running — permanent, before, and the worker reversed all
/// of K1's 50 although 30 went back.
#[tokio::test]
async fn a_rest_no_capture_covers_after_money_moved_parks() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 100).await;
    let (older, newer) = (
        format!("chg_{}", unique("c1")),
        format!("chg_{}", unique("c2")),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "running", "0.60", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        200,
        json!({ "data": [
            charge(&older, "capture", "succeeded", "0.30", 30),
            charge(&newer, "capture", "succeeded", "0.30", 30),
        ] }),
    );
    let k1 = unique("k1");
    already_moved(&w, &flow_id, &scoped_key(&k1), 50, &newer, 30).await;
    w.fake.answer(
        &format!("POST /v1/charges/{older}/refund"),
        200,
        json!({ "id": "rf_k2", "amount": money("0.30"), "status": "succeeded" }),
    );
    w.rail
        .refund(refund_of(&w, &flow_id, 30, &unique("k2")))
        .await
        .expect("K2 takes the older capture's 30");

    let answer = w.rail.refund(refund_of(&w, &flow_id, 50, &k1)).await;
    assert!(parked_for_an_operator(&answer, 30), "{answer:?}");
    assert_eq!(
        claim_of(&w, &scoped_key(&k1)).await,
        50,
        "K1's claim was given back"
    );
    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(store::refunded_minor(&mut conn, &newer).await.unwrap(), 30);
}

/// Item 1: once money moved under a key, a 4xx from READING the flow's charges on a retry — a
/// rolled key's `401`, say — parks, never reverses.
#[tokio::test]
async fn a_refused_read_on_a_retry_after_money_moved_parks() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    let key = unique("rf");
    already_moved(&w, &flow_id, &scoped_key(&key), 150, &capture, 100).await;
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}"),
        200,
        flow(&flow_id, "closed", "2.10", &json!({})),
    );
    w.fake.answer(
        "GET /v1/payers/pyr_ci/reservations",
        200,
        json!({ "data": [] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{flow_id}/charges"),
        401,
        json!({ "slug": "unauthenticated", "detail": "the key was rolled" }),
    );
    let answer = w.rail.refund(refund_of(&w, &flow_id, 150, &key)).await;
    assert!(parked_for_an_operator(&answer, 100), "{answer:?}");
    assert_eq!(claim_of(&w, &scoped_key(&key)).await, 150);
}

/// Item 2: a leg whose outcome is unknown is never sent again once it is older than Ever Pay's 24 h
/// replay window — the same key could then make the refund a second time, or be refused as
/// exceeding what is left (read as "nothing moved": the claim given back, the entry reversed). The
/// job waits, the mark kept, and parks at the cap naming the leg, through the real dispatcher.
#[tokio::test]
async fn a_pending_leg_past_the_replay_window_is_never_sent_again() {
    let Some(w) = world().await else { return };
    let sale = a_cancelled_sale(&w, "stale").await;
    let capture = format!("chg_{}", unique("cap"));
    script_closed_captured(
        &w,
        &sale.flow_id,
        &json!({ "data": [
            charge(&capture, "capture", "succeeded", &decimal(sale.amount), sale.amount),
        ] }),
    );
    w.fake.answer(
        &format!("GET /v1/flows/{}", sale.flow_id),
        200,
        flow(&sale.flow_id, "closed", &decimal(sale.amount), &json!({})),
    );
    let route = format!("POST /v1/charges/{capture}/refund");
    w.fake.script(
        &route,
        vec![
            (
                503,
                json!({ "slug": "rail_unavailable", "detail": "the rail timed out" }),
            ),
            (
                422,
                json!({ "slug": "refund_exceeds_charge", "detail": "at most 0.00" }),
            ),
        ],
    );
    let context = ever_pay_context(&w);
    let before = postings(&w, &sale).await;
    let report = run_one(&w.pool, &w.scope, &context, sale.job)
        .await
        .expect("a run");
    assert_eq!(report.released, 1, "{report:?}");

    // A day on, its outcome still unknown, on the last attempt the cap allows.
    sqlx::query(
        "UPDATE p_payments_ever_pay.refund_pending SET sent_at = now() - interval '25 hours'
          WHERE flow_id = $1",
    )
    .bind(&sale.flow_id)
    .execute(&w.pool)
    .await
    .unwrap();
    sqlx::query("UPDATE ever_now_rail_call SET attempts = $2 WHERE movement_key = $1")
        .bind(&sale.refund)
        .bind(ever_now_worker::rail::MAX_ATTEMPTS - 1)
        .execute(&w.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE ever_now_job SET run_at = now(), claimed_at = NULL WHERE id = $1")
        .bind(sale.job)
        .execute(&w.pool)
        .await
        .unwrap();
    let report = run_one(&w.pool, &w.scope, &context, sale.job)
        .await
        .expect("a run");
    assert_eq!(
        w.fake
            .seen("POST", &format!("/v1/charges/{capture}/refund"))
            .len(),
        1,
        "a leg past Ever Pay's replay window was sent again blind"
    );
    assert_eq!(report.parked, 1, "{report:?}");
    assert_eq!(refund_call(&w, &sale).await.0, "parked");
    let parked: String = sqlx::query_scalar("SELECT last_error FROM ever_now_job WHERE id = $1")
        .bind(sale.job)
        .fetch_one(&w.pool)
        .await
        .unwrap();
    assert!(
        parked.contains(&capture)
            && parked.contains(
                "older than Ever Pay's 24 h replay window; reconcile against the charge's refunds"
            ),
        "{parked}"
    );
    assert_eq!(marks_on(&w, &sale.flow_id).await, 1, "the mark was removed");
    assert_eq!(
        postings(&w, &sale).await,
        before,
        "the refund entry was reversed"
    );
}

/// Item 3: a RESENT leg's refusal by its credentials (`401`; Ever Pay checks them before it
/// replays, and a proxy can answer one without reaching Ever Pay) says nothing about what the
/// first send did: the mark and the claim stay, and it is a retry under the same key.
#[tokio::test]
async fn a_resend_refused_by_its_credentials_keeps_the_mark() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let capture = format!("chg_{}", unique("cap"));
    script_closed_captured(
        &w,
        &flow_id,
        &json!({ "data": [charge(&capture, "capture", "succeeded", "2.10", 210)] }),
    );
    let route = format!("POST /v1/charges/{capture}/refund");
    w.fake.script(
        &route,
        vec![
            (
                503,
                json!({ "slug": "rail_unavailable", "detail": "the rail timed out" }),
            ),
            (
                401,
                json!({ "slug": "unauthenticated", "detail": "the key was rolled" }),
            ),
        ],
    );
    let key = unique("rf");
    let first = w.rail.refund(refund_of(&w, &flow_id, 100, &key)).await;
    assert!(
        matches!(first, Err(RailError::Retryable { .. })),
        "{first:?}"
    );
    let resent = w.rail.refund(refund_of(&w, &flow_id, 100, &key)).await;
    assert!(
        matches!(resent, Err(RailError::Retryable { .. })),
        "a resend's 401 was taken as nothing moved: {resent:?}"
    );
    let sent = w
        .fake
        .seen("POST", &format!("/v1/charges/{capture}/refund"));
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].idempotency_key, sent[1].idempotency_key);
    assert_eq!(marks_on(&w, &flow_id).await, 1, "the mark was removed");
    assert_eq!(
        claim_of(&w, &scoped_key(&key)).await,
        100,
        "the claim was given back"
    );
}

/// Item 5: a later leg Ever Pay answers `failed`, after an earlier one returned money, parks the
/// refund for an operator — never a `RefundFailed` of the whole amount, which would restore the
/// buyer's whole balance on top of the money that went back. The failed leg is not recorded.
#[tokio::test]
async fn a_leg_answered_failed_after_money_moved_parks() {
    let Some(w) = world().await else { return };
    let flow_id = a_flow_movement(&w, 210).await;
    let (older, newer) = (
        format!("chg_{}", unique("old")),
        format!("chg_{}", unique("new")),
    );
    script_closed_captured(
        &w,
        &flow_id,
        &json!({ "data": [
            charge(&older, "capture", "succeeded", "1.10", 110),
            charge(&newer, "capture", "succeeded", "1.00", 100),
        ] }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{newer}/refund"),
        200,
        json!({ "id": "rf_newer", "amount": money("1.00"), "status": "succeeded" }),
    );
    w.fake.answer(
        &format!("POST /v1/charges/{older}/refund"),
        200,
        json!({ "id": "rf_older", "amount": money("1.10"), "status": "failed" }),
    );
    let answer = w
        .rail
        .refund(refund_of(&w, &flow_id, 210, &unique("rf")))
        .await;
    assert!(parked_for_an_operator(&answer, 100), "{answer:?}");
    let mut conn = w.pool.acquire().await.unwrap();
    assert_eq!(store::refunded_minor(&mut conn, &newer).await.unwrap(), 100);
    assert_eq!(
        store::refunded_minor(&mut conn, &older).await.unwrap(),
        0,
        "a failed refund was recorded as money returned"
    );
    drop(conn);
    assert_eq!(marks_on(&w, &flow_id).await, 0);
}
