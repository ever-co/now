// SPDX-License-Identifier: Apache-2.0
//! A slot, end to end, against a running Ever Pay (its fake rail) — Ever Pay spec 008 US1/US2.
//!
//! `#[ignore]`d unless asked for: it needs an Ever Pay server and a key. Run it with
//!
//! ```text
//! EVER_PAY_IT_URL=http://127.0.0.1:8890 EVER_PAY_IT_KEY=sk_test_… \
//! DATABASE_URL=postgres://…/ever_now_pay_it \
//! cargo test -p ever-now-plugin-payments-ever-pay --test live -- --ignored --nocapture
//! ```
//!
//! What it proves, each through the rail's own contract methods (the calls Ever Now's worker and
//! checkout make) and Ever Pay's own answers:
//!
//! 1. the seller connects their own account through Ever Pay (`onboard_payee` → connect session);
//! 2. the buyer saves a card once (`prepare_hosted` → save-card session), and the checkout's
//!    `inspect` reads it as held — never as captured;
//! 3. a bid's hold is a commitment, and the sale's capture opens a flow scheduled at the slot;
//! 4. **the slot starts → Ever Pay authorizes the block on the seller's account; the slot ends →
//!    Ever Pay closes the flow and captures exactly what accrued**, the seller fee and the buyer
//!    fee riding as application fees — with nothing called by Ever Now at either instant;
//! 5. a partial refund lands, and replaying it moves nothing twice;
//! 6. a slot cancelled before it starts closes at zero and its refund is settled with nothing taken;
//!    two refunds racing under different keys never return more than the sale charged; a retried
//!    opening that left no flow is priced again, under a key that cannot open a second flow;
//! 7. a declined card surfaces as Ever Now's decline outcome (`RailError::Declined`), and a decline
//!    still reads as one after the flow is closed;
//! 8. Ever Pay's signed deliveries verify through the rail, and a tampered one does not.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::too_many_lines,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "an end-to-end test: a failed expect IS the test failing, and the run narrates itself"
)]

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use ever_now_core::{Currency, Money, PlatformEntity, Rail};
use ever_now_payments_api::{
    AuthorizeRequest, CaptureMode, CaptureRequest, CheckoutRail, IdempotencyKey, InspectedStatus,
    NotificationAudience, NotificationKind, OnboardPayee, PayeeRef, PayerRef, PaymentRail,
    PayoutRequest, PrepareHosted, RailError, RailEventKind, RefundRequest, RefundStatus, ReturnTo,
    TransferRequest, VoidOutcome,
};
use ever_now_plugin_api::MigrationSet;
use ever_now_plugin_payments_ever_pay::store::{self, Role};
use ever_now_plugin_payments_ever_pay::{
    EverPayClient, EverPayConfig, EverPayRail, MIGRATIONS, SCHEMA, Sale, SaleDirectory,
};
use serde_json::{Value, json};
use time::{Duration, OffsetDateTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use ulid::Ulid;

const ENTITY: &str = "ever-technologies-ltd";

/// The sales the auction would have decided, keyed by the capture's idempotency key.
#[derive(Default)]
struct Sales(Mutex<HashMap<String, Sale>>);

impl Sales {
    fn put(&self, key: &IdempotencyKey, sale: Sale) {
        self.0.lock().unwrap().insert(key.as_str().to_owned(), sale);
    }
}

#[async_trait]
impl SaleDirectory for Sales {
    async fn sale_for_capture(&self, key: &str) -> Result<Option<Sale>, String> {
        Ok(self.0.lock().unwrap().get(key).cloned())
    }
}

fn usd(minor: i64) -> Money {
    Money::from_minor(minor, Currency::Usd)
}

fn key(rail: &Rail, purpose: &str) -> IdempotencyKey {
    IdempotencyKey::scoped(rail, &format!("{purpose}:{}", Ulid::new()))
}

fn minor(value: &Value) -> i64 {
    value["minor"].as_i64().expect("money has minor units")
}

/// A one-connection-at-a-time HTTP sink: Ever Pay's webhook deliveries land here, raw.
async fn webhook_sink() -> (String, mpsc::Receiver<(Vec<(String, String)>, Vec<u8>)>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/v1/webhooks/ever-pay",
        listener.local_addr().unwrap()
    );
    let (tx, rx) = mpsc::channel(256);
    tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                return;
            };
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0_u8; 8192];
                let (head_end, length) = loop {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                        let length = head
                            .lines()
                            .find_map(|l| {
                                let (name, value) = l.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        break (pos + 4, length);
                    }
                };
                while buf.len() < head_end + length {
                    let n = socket.read(&mut chunk).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let headers = head
                    .lines()
                    .skip(1)
                    .filter_map(|l| {
                        let (name, value) = l.split_once(':')?;
                        Some((name.trim().to_ascii_lowercase(), value.trim().to_owned()))
                    })
                    .collect();
                let body = buf[head_end..(head_end + length).min(buf.len())].to_vec();
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
                    )
                    .await;
                let _ = tx.send((headers, body)).await;
            });
        }
    });
    (url, rx)
}

async fn flow_until(client: &EverPayClient, id: &str, status: &str, within: StdDuration) -> Value {
    let started = std::time::Instant::now();
    loop {
        let flow: Value = raw_get(client, &format!("/v1/flows/{id}")).await;
        if flow["status"] == status {
            return flow;
        }
        assert!(
            started.elapsed() < within,
            "flow {id} never reached `{status}`; last: {flow}"
        );
        tokio::time::sleep(StdDuration::from_millis(500)).await;
    }
}

/// The flow's succeeded capture, once Ever Pay has made it.
async fn capture_of(client: &EverPayClient, flow: &str, within: StdDuration) -> Value {
    let started = std::time::Instant::now();
    loop {
        let charges: Value = raw_get(client, &format!("/v1/flows/{flow}/charges")).await;
        if let Some(capture) = charges["data"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["kind"] == "capture" && c["status"] == "succeeded")
        {
            return capture.clone();
        }
        assert!(
            started.elapsed() < within,
            "flow {flow} closed but never captured; charges: {charges}"
        );
        tokio::time::sleep(StdDuration::from_millis(500)).await;
    }
}

/// The test reads Ever Pay's own objects whole, so it asserts against what Ever Pay says rather
/// than against what the rail under test chose to parse.
async fn raw_get(client: &EverPayClient, path: &str) -> Value {
    let url = format!("{}{path}", client.base_url());
    let key = std::env::var("EVER_PAY_IT_KEY").unwrap();
    reqwest_get(&url, &key).await
}

async fn reqwest_get(url: &str, key: &str) -> Value {
    // A second, independent HTTP read: the rail's own client is what is under test.
    let response = reqwest::Client::new()
        .get(url)
        .bearer_auth(key)
        .send()
        .await
        .expect("ever pay reachable");
    assert!(
        response.status().is_success(),
        "GET {url}: {}",
        response.status()
    );
    response.json().await.expect("json")
}

fn session_id(url: &str) -> String {
    url.rsplit('/').next().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs a running Ever Pay: set EVER_PAY_IT_URL, EVER_PAY_IT_KEY and DATABASE_URL"]
async fn a_slot_streams_to_the_seller_end_to_end() {
    let (Ok(url), Ok(api_key), Ok(database)) = (
        std::env::var("EVER_PAY_IT_URL"),
        std::env::var("EVER_PAY_IT_KEY"),
        std::env::var("DATABASE_URL"),
    ) else {
        panic!("asked to run, but EVER_PAY_IT_URL, EVER_PAY_IT_KEY or DATABASE_URL is not set");
    };
    let pool = ever_now_db::connect(&database, 4).await.expect("database");
    ever_now_db::apply(&pool, &ever_now_db::core_migration_set())
        .await
        .expect("core migrations");
    ever_now_db::apply(
        &pool,
        &MigrationSet {
            schema: SCHEMA,
            migrations: MIGRATIONS,
        },
    )
    .await
    .expect("the rail's own schema");

    // ── Ever Pay's endpoint for this run, and the rail that verifies its deliveries ───────────
    let (sink_url, mut deliveries) = webhook_sink().await;
    let bootstrap = EverPayClient::new(&url, &api_key).unwrap();
    let endpoint = bootstrap
        .create_webhook_endpoint(&sink_url, &["*"], &format!("it-endpoint-{}", Ulid::new()))
        .await
        .expect("webhook endpoint");
    let secret = endpoint.secret.expect("the secret is shown once");
    let config =
        EverPayConfig::from_parts(Some(&url), Some(&api_key), Some(&secret), None).unwrap();
    let sales = Arc::new(Sales::default());
    let rail = Arc::new(
        EverPayRail::new(
            config,
            pool.clone(),
            Arc::clone(&sales) as Arc<dyn SaleDirectory>,
        )
        .unwrap(),
    );
    let rail_key = rail.rail_key().clone();
    let entity = PlatformEntity::new(ENTITY).unwrap();
    let client = rail.client().clone();
    let return_to = ReturnTo {
        success: "http://127.0.0.1:8991/dashboard".into(),
        cancel: "http://127.0.0.1:8991/dashboard".into(),
    };

    // ── 1. The seller connects their own account ─────────────────────────────────────────────
    let seller = Ulid::new();
    let onboarding = key(&rail_key, "onboard");
    let link = rail
        .onboard_payee(OnboardPayee {
            entity: entity.clone(),
            account: seller,
            contact: format!("seller-{seller}@it.test"),
            profile_url: "https://now.ever.co/it-seller".into(),
            country: "US".into(),
            position: None,
            return_to: return_to.clone(),
            idempotency_key: onboarding.clone(),
        })
        .await
        .expect("connect session");
    // Asked again with the same request, the seller gets a session of its own: the first may have
    // expired, and Ever Pay replays a key's first answer for 24 hours.
    let again = rail
        .onboard_payee(OnboardPayee {
            entity: entity.clone(),
            account: seller,
            contact: format!("seller-{seller}@it.test"),
            profile_url: "https://now.ever.co/it-seller".into(),
            country: "US".into(),
            position: None,
            return_to: return_to.clone(),
            idempotency_key: onboarding,
        })
        .await
        .expect("a second connect session");
    assert_eq!(again.position, link.position, "one payee, asked for twice");
    assert_ne!(
        session_id(&again.url),
        session_id(&link.url),
        "a second link is a new session, not a replay of the first"
    );
    client
        .complete_session(&session_id(&link.url), &json!({}))
        .await
        .expect("the seller completes the connect page (fake rail)");
    let standing = rail
        .payee_standing(&entity, &link.position)
        .await
        .expect("standing");
    assert!(
        standing.can_receive && standing.onboarding_complete,
        "{standing:?}"
    );
    {
        let mut conn = pool.acquire().await.unwrap();
        store::remember_party(
            &mut conn,
            ENTITY,
            Role::Payee,
            &seller.to_string(),
            &link.position.id,
        )
        .await
        .unwrap();
    }
    println!("1. seller connected: {}", link.position.id);

    // ── 2. The buyer saves a card once ─────────────────────────────────────────────────────────
    let buyer = Ulid::new();
    let save = |amount: i64, label: &str| PrepareHosted {
        entity: entity.clone(),
        amount: usd(amount),
        capture: CaptureMode::Deferred,
        label: label.into(),
        payer: None,
        payer_contact: format!("buyer-{}@it.test", Ulid::new()),
        return_to: return_to.clone(),
        expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
        metadata: BTreeMap::from([("checkout_id".to_owned(), format!("chk_{}", Ulid::new()))]),
        idempotency_key: key(&rail_key, "hosted"),
    };
    let hosted = rail
        .prepare_hosted(save(210, "20 s of it-seller"))
        .await
        .expect("save-card session");
    let before = rail.inspect(&entity, &hosted.reference).await.unwrap();
    assert_eq!(before.status, InspectedStatus::AwaitingPayer);
    client
        .complete_session(
            &hosted.reference.id,
            &json!({ "card": { "number": "4242424242424242", "exp_month": 12, "exp_year": 2034, "cvc": "123" } }),
        )
        .await
        .expect("the buyer saves a card (fake rail)");
    let saved = rail.inspect(&entity, &hosted.reference).await.unwrap();
    assert_eq!(
        saved.status,
        InspectedStatus::Held,
        "a saved card is a commitment, never a capture"
    );
    assert_eq!(saved.amount, usd(210));
    // The booking remembers the account ↔ payer mapping (the checkout backend's `remember_payer`).
    let payer_party = saved.payer.clone().expect("the session names its payer").id;
    {
        let mut conn = pool.acquire().await.unwrap();
        store::remember_party(
            &mut conn,
            ENTITY,
            Role::Payer,
            &buyer.to_string(),
            &payer_party,
        )
        .await
        .unwrap();
    }
    println!("2. buyer saved a card: {payer_party}");

    // ── 3. A bid's hold, then the sale's capture opens a flow scheduled at the slot ───────────
    // A twenty-second slot at $2.00 — $360/h — with the Starter fees: seller 10% ($0.20), buyer 5%
    // ($0.10). Sent as rates per the slot's length, never as percentages. Short, so the test waits
    // seconds; cheap per hour, because Ever Pay authorizes a whole hour's block (see the PR's gaps)
    // and a new payer–payee pair may authorize at most $2,000 a day.
    let price = 200;
    let hold = rail
        .authorize(AuthorizeRequest {
            entity: entity.clone(),
            payer: PayerRef {
                account: buyer,
                instrument: None,
            },
            amount: usd(210),
            hold_until: None,
            idempotency_key: key(&rail_key, "hold"),
            existing_hold: Some(hosted.reference.clone()),
        })
        .await
        .expect("the hold is a commitment on a saved card");
    assert!(hold.reference.id.starts_with("hold_"), "{hold:?}");

    let starts_at = OffsetDateTime::now_utc() + Duration::seconds(4);
    let capture_key = key(&rail_key, "capture");
    sales.put(
        &capture_key,
        Sale {
            slot_id: format!("slot_{}", Ulid::new()),
            seller_account: seller.to_string(),
            starts_at,
            ends_at: starts_at + Duration::seconds(20),
            price: usd(price),
            buyer_fee: usd(10),
            seller_fee: usd(20),
        },
    );
    let capture = rail
        .capture(CaptureRequest {
            entity: entity.clone(),
            hold: Some(hold.reference.clone()),
            payer: PayerRef {
                account: buyer,
                instrument: None,
            },
            amount: usd(210),
            idempotency_key: capture_key.clone(),
            existing: None,
        })
        .await
        .expect("the capture opens the flow");
    let flow_id = capture.reference.id.clone();
    let opened: Value = raw_get(&client, &format!("/v1/flows/{flow_id}")).await;
    assert_eq!(opened["status"], "scheduled", "{opened}");
    assert_eq!(opened["rate"]["amount"], "2.00");
    assert_eq!(opened["rate"]["per"], "PT20S");
    assert_eq!(
        opened["fees"]["application"]["per_hour"], "36.00",
        "10% as a rate: $36/h on $360/h"
    );
    assert_eq!(
        opened["fees"]["surcharge"]["per_hour"], "18.00",
        "5% as a rate: $18/h"
    );
    assert_eq!(
        opened["cap"]["amount"], "2.00",
        "the cap is the price (spec 008)"
    );
    assert!(
        opened["reference"]
            .as_str()
            .unwrap()
            .starts_with("ever-now:slot:")
    );
    // Replaying the capture (a worker retry) is the same flow, not a second one.
    let replay = rail
        .capture(CaptureRequest {
            entity: entity.clone(),
            hold: Some(hold.reference.clone()),
            payer: PayerRef {
                account: buyer,
                instrument: None,
            },
            amount: usd(210),
            idempotency_key: capture_key.clone(),
            existing: None,
        })
        .await
        .unwrap();
    assert_eq!(replay.reference, capture.reference);
    println!(
        "3. hold {} → flow {flow_id} scheduled at {starts_at}",
        hold.reference.id
    );

    // ── 4. The slot starts: authorized. The slot ends: closed, captured for what accrued ──────
    let running = flow_until(&client, &flow_id, "active", StdDuration::from_secs(30)).await;
    let charges: Value = raw_get(&client, &format!("/v1/flows/{flow_id}/charges")).await;
    let authorized = charges["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "authorize")
        .cloned()
        .expect("the block was authorized when the slot started");
    assert_eq!(authorized["status"], "succeeded", "{authorized}");
    assert_eq!(
        minor(&authorized["amount"]),
        210,
        "the block is what the cap leaves ($2.00) plus the buyer fee on it ($0.10)"
    );
    println!(
        "4a. slot started: flow active, block authorized for {} (sync state {})",
        authorized["amount"]["amount"], running["sync"]["state"]
    );
    let closed = flow_until(&client, &flow_id, "closed", StdDuration::from_secs(60)).await;
    // The close is booked first and the capture follows it (Ever Pay's worker makes the provider
    // call, retrying with the same key), so the capture is waited for, not assumed.
    let captured = capture_of(&client, &flow_id, StdDuration::from_secs(60)).await;
    let checkpoints: Value = raw_get(&client, &format!("/v1/flows/{flow_id}/checkpoints")).await;
    let gross: i64 = checkpoints["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| minor(&c["gross"]))
        .sum();
    let app: i64 = checkpoints["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| minor(&c["fees"]["application"]))
        .sum();
    let surcharge: i64 = checkpoints["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| minor(&c["fees"]["surcharge"]))
        .sum();
    let ever_now: i64 = checkpoints["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| minor(&c["fees"]["ever"]))
        .sum();
    let accrued = mapping_minor(closed["accrued"]["amount"].as_str().unwrap());
    println!(
        "4b. slot ended: accrued {} · captured {} · application fee {} (seller fee {app} + buyer fee {surcharge} + ever pay fee {ever_now}) · closed_at {} · sync {}",
        closed["accrued"]["amount"],
        captured["amount"]["amount"],
        captured["application_fee"]["amount"],
        closed["closed_at"],
        closed["sync"]["state"]
    );
    assert_eq!(gross, accrued, "the checkpoints book exactly what accrued");
    // A scheduled flow accrues from `starts_at` (Ever Pay e095142), so the whole slot accrues its
    // whole price — however late the server's worker ran its start job, which is printed below.
    assert_eq!(gross, price, "the slot accrued exactly its price");
    let segments: Value = raw_get(&client, &format!("/v1/flows/{flow_id}/segments")).await;
    if let Some(first) = segments["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|s| s["state"] == "accruing")
    {
        let began = OffsetDateTime::parse(
            first["from"].as_str().unwrap(),
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap();
        println!(
            "    accrual began {:.1} s after starts_at (Ever Pay's flow_start latency)",
            (began - starts_at).as_seconds_f64()
        );
    }
    assert_eq!(
        minor(&captured["amount"]),
        gross + surcharge,
        "captured = accrued + the buyer fee leg"
    );
    assert_eq!(
        minor(&captured["application_fee"]),
        app + surcharge + ever_now,
        "the application fee carries both of Ever Now's fee legs"
    );
    assert_eq!(app, 20, "the seller fee: $0.20 on the $2.00 slot");
    assert_eq!(surcharge, 10, "the buyer fee: $0.10 on top");
    assert_eq!(
        ever_now, 0,
        "Ever Pay's own fee is zero for Ever Now products (Q-05)"
    );
    assert_eq!(
        minor(&captured["amount"]),
        210,
        "the buyer's whole charge, captured"
    );

    // ── 5. Refunds: one total per flow, across every refund movement ──────────────
    let refund_key = key(&rail_key, "refund");
    let refund_with = |amount: i64, idempotency_key: &IdempotencyKey| RefundRequest {
        entity: entity.clone(),
        capture: capture.reference.clone(),
        amount: usd(amount),
        idempotency_key: idempotency_key.clone(),
    };
    let refunded = rail
        .refund(refund_with(100, &refund_key))
        .await
        .expect("refund");
    assert_eq!(refunded.status, RefundStatus::Settled);
    let again = rail
        .refund(refund_with(100, &refund_key))
        .await
        .expect("replayed refund");
    assert_eq!(again.reference, refunded.reference);
    let legs = {
        let mut conn = pool.acquire().await.unwrap();
        store::refunds_of(&mut conn, refund_key.as_str())
            .await
            .unwrap()
    };
    assert_eq!(
        legs.len(),
        1,
        "one refund at Ever Pay, however often the worker asks: {legs:?}"
    );
    assert_eq!(legs[0].2, 100);
    // A second FULL refund under another key would return more than the sale charged: refused.
    let over = rail
        .refund(refund_with(210, &key(&rail_key, "refund")))
        .await;
    assert!(
        matches!(&over, Err(RailError::Permanent { message }) if message.contains("would exceed")),
        "a second full refund must be refused: {over:?}"
    );
    // The rest of it, under a third key, is fine; a cent more after that is not.
    let rest = rail
        .refund(refund_with(110, &key(&rail_key, "refund")))
        .await
        .expect("the rest of the charge");
    assert_eq!(rest.status, RefundStatus::Settled);
    assert!(
        rail.refund(refund_with(1, &key(&rail_key, "refund")))
            .await
            .is_err(),
        "a cent past what the sale charged"
    );
    println!(
        "5. refunded $1.00 then $1.10 of {} under two keys; a second full refund and a cent more \
         were refused",
        captured["id"]
    );

    // Transfer is a recorded no-op on the direct pipe — answered only for a flow that captured;
    // payout names the seller's own schedule.
    let transfer = rail
        .transfer(TransferRequest {
            entity: entity.clone(),
            payee: PayeeRef {
                account: seller,
                position: Some(link.position.clone()),
            },
            amount: usd(gross - app),
            source_capture: capture.reference.clone(),
            idempotency_key: key(&rail_key, "transfer"),
        })
        .await
        .unwrap();
    assert_eq!(transfer.reference.id, format!("direct:{flow_id}"));
    rail.payout(PayoutRequest {
        entity: entity.clone(),
        payee: PayeeRef {
            account: seller,
            position: Some(link.position.clone()),
        },
        amount: usd(gross - app),
        idempotency_key: key(&rail_key, "payout"),
    })
    .await
    .unwrap();

    // ── 5b. A lost answer is recovered, never opened twice ──────────────────────────
    let forget = |flow: &str| {
        let pool = pool.clone();
        let key = capture_key.as_str().to_owned();
        let flow = flow.to_owned();
        async move {
            let mut conn = pool.acquire().await.unwrap();
            sqlx::query("DELETE FROM p_payments_ever_pay.movement WHERE id = $1")
                .bind(&flow)
                .execute(&mut *conn)
                .await
                .unwrap();
            sqlx::query(
                "UPDATE p_payments_ever_pay.opening SET flow_id = NULL WHERE idempotency_key = $1",
            )
            .bind(&key)
            .execute(&mut *conn)
            .await
            .unwrap();
        }
    };
    let recapture = || CaptureRequest {
        entity: entity.clone(),
        hold: Some(hold.reference.clone()),
        payer: PayerRef {
            account: buyer,
            instrument: None,
        },
        amount: usd(210),
        idempotency_key: capture_key.clone(),
        existing: None,
    };
    // The answer lost: the same stored body is resent and Ever Pay replays the same flow.
    forget(&flow_id).await;
    let replayed = rail
        .capture(recapture())
        .await
        .expect("the replayed opening");
    assert_eq!(replayed.reference, capture.reference);
    // A body that no longer matches the key (`idempotency_key_reused`): the flow is found by the
    // sale's own reference and adopted — never a second flow, never a dropped sale.
    forget(&flow_id).await;
    sqlx::query(
        "UPDATE p_payments_ever_pay.opening
            SET request = jsonb_set(request, '{metadata,drift}', '\"x\"')
          WHERE idempotency_key = $1",
    )
    .bind(capture_key.as_str())
    .execute(&pool)
    .await
    .unwrap();
    let adopted = rail
        .capture(recapture())
        .await
        .expect("the flow adopted by its reference");
    assert_eq!(adopted.reference, capture.reference);
    println!(
        "5b. a lost opening answer: replayed, then adopted by reference — one flow, {flow_id}"
    );

    // ── 6. A slot already running is charged its whole price ────────────────────────
    let running_key = key(&rail_key, "capture");
    let now = OffsetDateTime::now_utc();
    sales.put(
        &running_key,
        Sale {
            slot_id: format!("slot_{}", Ulid::new()),
            seller_account: seller.to_string(),
            starts_at: now - Duration::seconds(5),
            ends_at: now + Duration::seconds(15),
            price: usd(price),
            buyer_fee: usd(10),
            seller_fee: usd(20),
        },
    );
    let running = rail
        .capture(CaptureRequest {
            entity: entity.clone(),
            hold: None,
            payer: PayerRef {
                account: buyer,
                instrument: None,
            },
            amount: usd(210),
            idempotency_key: running_key,
            existing: None,
        })
        .await
        .expect("a buy-now whose block started at the sale");
    let ran = flow_until(
        &client,
        &running.reference.id,
        "closed",
        StdDuration::from_secs(60),
    )
    .await;
    let ran_capture = capture_of(&client, &running.reference.id, StdDuration::from_secs(60)).await;
    assert_eq!(
        mapping_minor(ran["accrued"]["amount"].as_str().unwrap()),
        price,
        "a slot five seconds old still accrues the whole price Ever Now booked: {ran}"
    );
    assert_eq!(minor(&ran_capture["amount"]), 210);
    // Two refunds of $1.50 under DIFFERENT keys, at once — each fits the $2.10
    // the sale charged, both together do not. Exactly one goes through.
    let race = |idempotency_key: IdempotencyKey| {
        let rail = Arc::clone(&rail);
        let request = RefundRequest {
            entity: entity.clone(),
            capture: running.reference.clone(),
            amount: usd(150),
            idempotency_key,
        };
        async move { rail.refund(request).await }
    };
    let (one, two) = tokio::join!(
        race(key(&rail_key, "refund")),
        race(key(&rail_key, "refund"))
    );
    let through = [&one, &two].iter().filter(|r| r.is_ok()).count();
    assert_eq!(through, 1, "racing refunds: {one:?} / {two:?}");
    assert!(
        [&one, &two].iter().any(
            |r| matches!(r, Err(RailError::Permanent { message }) if message.contains("would exceed"))
        ),
        "the loser is refused for the total: {one:?} / {two:?}"
    );
    println!(
        "6. two $1.50 refunds raced under two keys: one through, one refused \"would exceed\""
    );
    // The rest, the moment it is asked: the final capture is waited for, then returned.
    let full_key = key(&rail_key, "refund");
    let started = std::time::Instant::now();
    let full = loop {
        match rail
            .refund(RefundRequest {
                entity: entity.clone(),
                capture: running.reference.clone(),
                amount: usd(60),
                idempotency_key: full_key.clone(),
            })
            .await
        {
            Ok(refund) => break refund,
            Err(RailError::Retryable { message }) if started.elapsed().as_secs() < 60 => {
                println!("    refund waits: {message}");
                tokio::time::sleep(StdDuration::from_secs(1)).await;
            }
            Err(error) => panic!("the full refund: {error:?}"),
        }
    };
    assert_eq!(full.status, RefundStatus::Settled);
    let full_legs = {
        let mut conn = pool.acquire().await.unwrap();
        store::refunds_of(&mut conn, full_key.as_str())
            .await
            .unwrap()
    };
    assert_eq!(
        full_legs.iter().map(|(_, _, m)| m).sum::<i64>(),
        60,
        "{full_legs:?}"
    );
    assert!(
        full_legs.iter().all(|(charge, _, _)| !charge.is_empty()),
        "all of it was captured, so none of it is 'never taken': {full_legs:?}"
    );
    assert!(
        rail.refund(RefundRequest {
            entity: entity.clone(),
            capture: running.reference.clone(),
            amount: usd(1),
            idempotency_key: key(&rail_key, "refund"),
        })
        .await
        .is_err(),
        "a cent past what the sale charged, after the race"
    );
    println!(
        "6. a running slot accrued {} of {}, captured {}, refunded in full ($1.50 + $0.60) from its capture",
        ran["accrued"]["amount"], price, ran_capture["amount"]["amount"]
    );

    // ── 6c. A retried opening that left no flow is priced AGAIN ─────────────
    // Two running slots whose first opening never reached Ever Pay, decided 8 s ago (so priced
    // over 8 s more than is left now). One was never sent: the new body goes under the SAME key.
    // The other was last sent longer ago than the in-flight window: a new key, `#1`.
    let mut retried = Vec::new();
    for (label, aged) in [("young", false), ("aged", true)] {
        let retry_key = key(&rail_key, "capture");
        let now = OffsetDateTime::now_utc();
        let slot = Sale {
            slot_id: format!("slot_{}", Ulid::new()),
            seller_account: seller.to_string(),
            starts_at: now - Duration::seconds(10),
            ends_at: now + Duration::seconds(20),
            price: usd(price),
            buyer_fee: usd(10),
            seller_fee: usd(20),
        };
        sales.put(&retry_key, slot.clone());
        let stale = ever_now_plugin_payments_ever_pay::mapping::flow_request(
            &slot,
            &payer_party,
            &link.position.id,
            now - Duration::seconds(8),
            None,
            retry_key.as_str(),
        )
        .unwrap();
        {
            let mut conn = pool.acquire().await.unwrap();
            store::decide_opening(&mut conn, retry_key.as_str(), &slot.slot_id, &stale)
                .await
                .unwrap();
            if aged {
                sqlx::query(
                    "UPDATE p_payments_ever_pay.opening
                        SET created_at = now() - interval '10 minutes',
                            last_sent_at = now() - interval '10 minutes'
                      WHERE idempotency_key = $1",
                )
                .bind(retry_key.as_str())
                .execute(&mut *conn)
                .await
                .unwrap();
            }
        }
        let opened = rail
            .capture(CaptureRequest {
                entity: entity.clone(),
                hold: None,
                payer: PayerRef {
                    account: buyer,
                    instrument: None,
                },
                amount: usd(210),
                idempotency_key: retry_key.clone(),
                existing: None,
            })
            .await
            .expect("the retried opening");
        let row = {
            let mut conn = pool.acquire().await.unwrap();
            store::opening(&mut conn, retry_key.as_str())
                .await
                .unwrap()
                .unwrap()
        };
        assert_ne!(row.request, stale, "{label}: the body was decided again");
        assert_eq!(
            (row.attempt, row.pay_key()),
            if aged {
                (1, format!("{}#1", retry_key.as_str()))
            } else {
                (0, retry_key.as_str().to_owned())
            },
            "{label}: the key it went under"
        );
        let flow: Value = raw_get(&client, &format!("/v1/flows/{}", opened.reference.id)).await;
        assert_ne!(
            flow["rate"]["per"], stale["rate"]["per"],
            "{label}: not the rate decided 8 s ago"
        );
        println!(
            "6c. {label}: a stale opening (per {}) retried → per {} under `{}`",
            stale["rate"]["per"],
            flow["rate"]["per"],
            row.pay_key().rsplit(':').next().unwrap_or_default()
        );
        retried.push((label, opened.reference.id.clone()));
    }
    for (label, flow_id) in &retried {
        let done = flow_until(&client, flow_id, "closed", StdDuration::from_secs(60)).await;
        assert_eq!(
            mapping_minor(done["accrued"]["amount"].as_str().unwrap()),
            price,
            "{label}: the retried slot still accrues the whole price: {done}"
        );
        println!(
            "6c. {label}: closed at {} — the whole price",
            done["accrued"]["amount"]
        );
    }

    // ── 6b. A slot cancelled before it starts: closed at zero, nothing taken ──────────────────
    let later_key = key(&rail_key, "capture");
    let later_start = OffsetDateTime::now_utc() + Duration::hours(2);
    sales.put(
        &later_key,
        Sale {
            slot_id: format!("slot_{}", Ulid::new()),
            seller_account: seller.to_string(),
            starts_at: later_start,
            ends_at: later_start + Duration::minutes(15),
            price: usd(3_000),
            buyer_fee: usd(150),
            seller_fee: usd(300),
        },
    );
    let later = rail
        .capture(CaptureRequest {
            entity: entity.clone(),
            hold: None,
            payer: PayerRef {
                account: buyer,
                instrument: None,
            },
            amount: usd(3_150),
            idempotency_key: later_key,
            existing: None,
        })
        .await
        .expect("a buy-now for a later slot");
    let cancelled = rail
        .refund(RefundRequest {
            entity: entity.clone(),
            capture: later.reference.clone(),
            amount: usd(3_150),
            idempotency_key: key(&rail_key, "cancel"),
        })
        .await
        .expect("the cancellation's refund");
    assert_eq!(
        cancelled.status,
        RefundStatus::Settled,
        "nothing was ever taken"
    );
    let zero: Value = raw_get(&client, &format!("/v1/flows/{}", later.reference.id)).await;
    assert_eq!(zero["status"], "closed");
    assert_eq!(zero["charged"]["amount"], "0.00");
    println!(
        "6b. cancelled before start: {} closed at zero",
        later.reference.id
    );

    // ── 7. A declined card is Ever Now's decline outcome ───────────────────────────────────────
    let declining_buyer = Ulid::new();
    let hosted = rail
        .prepare_hosted(save(3_150, "15 min of it-seller"))
        .await
        .unwrap();
    client
        .complete_session(
            &hosted.reference.id,
            &json!({ "card": { "number": "4000000000000002" } }),
        )
        .await
        .expect("the card saves; it declines when charged");
    let party = rail
        .inspect(&entity, &hosted.reference)
        .await
        .unwrap()
        .payer
        .unwrap()
        .id;
    {
        let mut conn = pool.acquire().await.unwrap();
        store::remember_party(
            &mut conn,
            ENTITY,
            Role::Payer,
            &declining_buyer.to_string(),
            &party,
        )
        .await
        .unwrap();
    }
    // A completed save-card session is the commitment of ITS payer only.
    let not_mine = rail
        .authorize(AuthorizeRequest {
            entity: entity.clone(),
            payer: PayerRef {
                account: buyer,
                instrument: None,
            },
            amount: usd(3_150),
            hold_until: None,
            idempotency_key: key(&rail_key, "hold"),
            existing_hold: Some(hosted.reference.clone()),
        })
        .await;
    assert!(
        matches!(&not_mine, Err(RailError::Permanent { message }) if message.contains("another payer")),
        "another payer's session adopted: {not_mine:?}"
    );
    let declined_key = key(&rail_key, "capture");
    let now = OffsetDateTime::now_utc();
    sales.put(
        &declined_key,
        Sale {
            slot_id: format!("slot_{}", Ulid::new()),
            seller_account: seller.to_string(),
            // Already running: the block is authorized at once, so the answer is synchronous.
            starts_at: now - Duration::seconds(1),
            ends_at: now + Duration::minutes(15),
            price: usd(3_000),
            buyer_fee: usd(150),
            seller_fee: usd(300),
        },
    );
    let declined = rail
        .capture(CaptureRequest {
            entity: entity.clone(),
            hold: None,
            payer: PayerRef {
                account: declining_buyer,
                instrument: None,
            },
            amount: usd(3_150),
            idempotency_key: declined_key,
            existing: None,
        })
        .await;
    assert!(
        matches!(&declined, Err(RailError::Declined { reason }) if reason == "card_declined"),
        "got {declined:?}"
    );
    println!("7. declined card, slot running → {declined:?}");

    // ── 7b. Declined when a SCHEDULED slot starts: a late fact about a booked capture ─────
    let refused_at_start_key = key(&rail_key, "capture");
    let refused_start = OffsetDateTime::now_utc() + Duration::seconds(3);
    sales.put(
        &refused_at_start_key,
        Sale {
            slot_id: format!("slot_{}", Ulid::new()),
            seller_account: seller.to_string(),
            starts_at: refused_start,
            ends_at: refused_start + Duration::minutes(15),
            price: usd(3_000),
            buyer_fee: usd(150),
            seller_fee: usd(300),
        },
    );
    let late = rail
        .capture(CaptureRequest {
            entity: entity.clone(),
            hold: None,
            payer: PayerRef {
                account: declining_buyer,
                instrument: None,
            },
            amount: usd(3_150),
            idempotency_key: refused_at_start_key,
            existing: None,
        })
        .await
        .expect("a scheduled slot's capture is accepted: nothing is authorized yet");
    let late_flow = late.reference.id.clone();

    // ── 8. Ever Pay's deliveries verify through the rail; a tampered one does not ─────────────
    let mut kinds = Vec::new();
    let mut late_decline = None;
    // Generous: on a loaded host Ever Pay's worker has started a scheduled flow (and sent its
    // `charge.failed`) up to ~50 s after `starts_at`.
    let deadline = std::time::Instant::now() + StdDuration::from_secs(180);
    let mut verified = 0;
    while std::time::Instant::now() < deadline
        && !(late_decline.is_some() && kinds.contains(&NotificationKind::CaptureSucceeded))
    {
        let Ok(Some((headers, body))) =
            tokio::time::timeout(StdDuration::from_secs(5), deliveries.recv()).await
        else {
            continue;
        };
        let notification = rail
            .verify_notification(
                &entity,
                NotificationAudience::Platform,
                &headers,
                &body,
                OffsetDateTime::now_utc(),
            )
            .expect("a genuine delivery verifies");
        verified += 1;
        if verified == 1 {
            let mut tampered = body.clone();
            tampered.push(b' ');
            assert!(
                rail.verify_notification(
                    &entity,
                    NotificationAudience::Platform,
                    &headers,
                    &tampered,
                    OffsetDateTime::now_utc()
                )
                .is_err(),
                "one byte more and the signature no longer holds"
            );
        }
        if matches!(
            notification.kind,
            NotificationKind::Capture(RailEventKind::CaptureFailed { .. })
        ) && notification.reference.as_ref().map(|r| r.id.as_str()) == Some(late_flow.as_str())
        {
            late_decline = Some(notification.clone());
        }
        kinds.push(notification.kind);
    }
    assert!(
        kinds.contains(&NotificationKind::CaptureSucceeded),
        "charge.succeeded of the slot's capture: {kinds:?}"
    );
    let late_decline = late_decline.unwrap_or_else(|| {
        panic!("no charge.failed for the scheduled slot's flow {late_flow}: {kinds:?}")
    });
    // What the handler reads back before it believes the fact: failed, and nothing taken.
    let read_back = rail
        .inspect(&entity, &late.reference)
        .await
        .expect("the flow read back");
    assert!(
        matches!(read_back.status, InspectedStatus::Failed { .. })
            && read_back.capture_reference.is_none(),
        "{read_back:?}"
    );
    assert_eq!(
        rail.void(&entity, &late.reference).await.expect("void"),
        VoidOutcome::Voided,
        "a declined flow that took nothing is closed at zero"
    );
    let voided: Value = raw_get(&client, &format!("/v1/flows/{late_flow}")).await;
    assert_eq!(voided["status"], "closed");
    // The decline processed AFTER the flow closed — a redelivery, or a fact
    // that reached the handler late — still reads as a decline with nothing taken, never as a
    // flow cancelled with nothing owed.
    let after_close = rail
        .inspect(&entity, &late.reference)
        .await
        .expect("the closed flow read back");
    assert!(
        matches!(after_close.status, InspectedStatus::Failed { .. })
            && after_close.capture_reference.is_none(),
        "a closed declined flow: {after_close:?}"
    );
    println!(
        "7b. the scheduled slot's card refused at its start: {:?} for {late_flow}; read back failed \
         with nothing taken; voided",
        late_decline.kind
    );
    println!("8. {verified} signed deliveries verified; kinds seen: {kinds:?}");
    // Retire this run's endpoint: a sink that is gone would otherwise be retried by Ever Pay's
    // worker for every event of the account, and on Windows each refused localhost connect costs
    // seconds — enough to delay the next run's `flow_start` past its slot (seen once: 24 s).
    bootstrap
        .delete_webhook_endpoint(&endpoint.id)
        .await
        .unwrap();
}

fn mapping_minor(amount: &str) -> i64 {
    ever_now_plugin_payments_ever_pay::mapping::minor_of(amount, 2).unwrap()
}
